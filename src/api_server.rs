//! 远程访问网关：在局域网（或经反向代理 / 内网穿透到公网）提供
//! - 带令牌认证的 OpenAI 兼容 API（`/v1/*`，转发给本机 llama-server 或当前选中的 API 来源）；
//! - 一个手机 / 浏览器可用的网页聊天界面（`/`）。
//!
//! 令牌通过 `Authorization: Bearer <token>` 或网页里输入；本机 llama-server 仍只监听 127.0.0.1。

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    pub host: String,
    pub port: u16,
    pub token: String,
    #[serde(default)]
    pub enabled: bool,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self { host: "0.0.0.0".into(), port: 8670, token: new_token(), enabled: false }
    }
}

pub fn new_token() -> String {
    let mut bytes = [0u8; 24];
    let _ = getrandom::getrandom(&mut bytes);
    format!("mod-{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

impl GatewayConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.token.len() < 16 || self.token.chars().any(|c| c.is_whitespace()) {
            return Err("访问令牌至少 16 个字符且不能有空格".to_string());
        }
        if self.port < 1024 { return Err("端口需要在 1024–65535 之间".to_string()); }
        self.host.parse::<std::net::IpAddr>().map_err(|_| "监听地址需要是 IP，例如 0.0.0.0 或 127.0.0.1".to_string())?;
        Ok(())
    }
}

/// 上游：返回 (base_url 例如 http://127.0.0.1:8666/v1, api_key)。None 表示模型没在运行。
pub type Upstream = Arc<dyn Fn() -> Option<(String, String)> + Send + Sync>;

pub struct Gateway {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    pub addr: std::net::SocketAddr,
    pub requests: Arc<AtomicU64>,
}

impl Gateway {
    pub fn start(config: &GatewayConfig, upstream: Upstream) -> Result<Self, String> {
        config.validate()?;
        let server = tiny_http::Server::http((config.host.as_str(), config.port)).map_err(|e| format!("无法监听 {}:{}：{e}", config.host, config.port))?;
        let addr = server.server_addr().to_ip().ok_or("监听地址无效")?;
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicU64::new(0));
        let (stop2, requests2, token) = (stop.clone(), requests.clone(), config.token.clone());
        let server = Arc::new(server);
        let handle = thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match server.recv_timeout(Duration::from_millis(300)) {
                    Ok(Some(request)) => {
                        requests2.fetch_add(1, Ordering::Relaxed);
                        let upstream = upstream.clone();
                        let token = token.clone();
                        thread::spawn(move || handle_request(request, &token, upstream));
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });
        Ok(Self { stop, handle: Some(handle), addr, requests })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() { let _ = h.join(); }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) { self.stop(); }
}

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn cors(mut response: tiny_http::Response<Box<dyn Read + Send>>) -> tiny_http::Response<Box<dyn Read + Send>> {
    response.add_header(header("Access-Control-Allow-Origin", "*"));
    response.add_header(header("Access-Control-Allow-Headers", "Authorization, Content-Type"));
    response.add_header(header("Access-Control-Allow-Methods", "GET, POST, OPTIONS"));
    response
}

fn text(status: u16, content_type: &str, body: String) -> tiny_http::Response<Box<dyn Read + Send>> {
    let len = body.len();
    let reader: Box<dyn Read + Send> = Box::new(std::io::Cursor::new(body.into_bytes()));
    let mut r = tiny_http::Response::new(tiny_http::StatusCode(status), vec![], reader, Some(len), None);
    r.add_header(header("Content-Type", content_type));
    cors(r)
}

fn json_error(status: u16, message: &str) -> tiny_http::Response<Box<dyn Read + Send>> {
    text(status, "application/json", serde_json::json!({"error": {"message": message, "type": "mod_gateway"}}).to_string())
}

/// 用常量时间比较令牌。
pub fn token_matches(expected: &str, given: &str) -> bool {
    let (a, b) = (expected.as_bytes(), given.as_bytes());
    if a.len() != b.len() { return false; }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn bearer(headers: &[tiny_http::Header]) -> Option<String> {
    headers.iter().find(|h| h.field.equiv("Authorization")).and_then(|h| h.value.as_str().strip_prefix("Bearer ").map(|s| s.trim().to_string()))
}

fn handle_request(mut request: tiny_http::Request, token: &str, upstream: Upstream) {
    let method = request.method().clone();
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    if method == tiny_http::Method::Options { let _ = request.respond(text(204, "text/plain", String::new())); return; }
    if method == tiny_http::Method::Get && (path == "/" || path == "/index.html") {
        let _ = request.respond(text(200, "text/html; charset=utf-8", WEB_UI.to_string()));
        return;
    }
    if path == "/health" {
        let running = upstream().is_some();
        let _ = request.respond(text(200, "application/json", serde_json::json!({"ok": true, "model_running": running}).to_string()));
        return;
    }
    if !path.starts_with("/v1/") { let _ = request.respond(json_error(404, "not found")); return; }
    let given = bearer(request.headers()).unwrap_or_default();
    if !token_matches(token, &given) { let _ = request.respond(json_error(401, "无效的访问令牌")); return; }
    let Some((base, key)) = upstream() else { let _ = request.respond(json_error(503, "电脑上的模型还没有启动")); return; };
    let mut body = Vec::new();
    if request.as_reader().take(64 * 1024 * 1024).read_to_end(&mut body).is_err() { let _ = request.respond(json_error(400, "读取请求失败")); return; }
    let target = format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches("/v1/"));
    let builder = if crate::openai::is_local_url(&base) { reqwest::blocking::Client::builder().no_proxy() } else { reqwest::blocking::Client::builder() };
    let client = match builder.connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(3600)).build() { Ok(c) => c, Err(e) => { let _ = request.respond(json_error(500, &e.to_string())); return; } };
    let mut req = client.request(if method == tiny_http::Method::Get { reqwest::Method::GET } else { reqwest::Method::POST }, target).header("Content-Type", "application/json");
    if !key.is_empty() { req = req.bearer_auth(key); }
    if method != tiny_http::Method::Get { req = req.body(body); }
    match req.send() {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/json").to_string();
            let reader: Box<dyn Read + Send> = Box::new(resp);
            let mut r = tiny_http::Response::new(tiny_http::StatusCode(status), vec![], reader, None, None);
            r.add_header(header("Content-Type", &content_type));
            r.add_header(header("Cache-Control", "no-cache"));
            let _ = request.respond(cors(r));
        }
        Err(e) => { let _ = request.respond(json_error(502, &format!("转发到本机模型失败：{e}"))); }
    }
}

/// 网页聊天界面（手机 / 平板 / 其他电脑的浏览器打开 http://电脑IP:端口/）。
const WEB_UI: &str = include_str!("../ui/remote-web.html");

/// 列出本机的局域网 IPv4 地址，方便告诉用户手机该访问哪个地址。
pub fn lan_addresses() -> Vec<String> {
    let mut out = Vec::new();
    // 通过“连接”一个外部地址拿到默认出口的本机地址（UDP 不会真的发包）
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("192.168.0.1:9").is_ok() || socket.connect("10.255.255.255:9").is_ok() {
            if let Ok(addr) = socket.local_addr() { if !addr.ip().is_loopback() && !addr.ip().is_unspecified() { out.push(addr.ip().to_string()); } }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_config_validation() {
        let c = GatewayConfig::default();
        assert!(c.token.starts_with("mod-") && c.token.len() > 40);
        assert!(c.validate().is_ok());
        assert!(GatewayConfig { token: "short".into(), ..c.clone() }.validate().is_err());
        assert!(GatewayConfig { host: "example.com".into(), ..c.clone() }.validate().is_err());
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abc", "abd"));
        assert!(!token_matches("abc", "ab"));
    }

    #[test]
    fn proxies_with_auth_to_upstream() {
        // 假上游
        let upstream_server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let up_addr = upstream_server.server_addr().to_ip().unwrap();
        let s2 = upstream_server.clone();
        thread::spawn(move || {
            for req in s2.incoming_requests() {
                let body = format!("{{\"path\":\"{}\"}}", req.url());
                let _ = req.respond(tiny_http::Response::from_string(body));
            }
        });
        let base = format!("http://{up_addr}/v1");
        let upstream: Upstream = Arc::new(move || Some((base.clone(), String::new())));
        let config = GatewayConfig { host: "127.0.0.1".into(), port: 0, token: "mod-test-token-123456".into(), enabled: true };
        // 端口 0 只在测试里允许：直接构造
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut gw = Gateway::start(&GatewayConfig { port, ..config.clone() }, upstream).unwrap();
        let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}");
        assert_eq!(client.get(format!("{url}/v1/models")).send().unwrap().status(), 401);
        let r = client.get(format!("{url}/v1/models")).bearer_auth("mod-test-token-123456").send().unwrap();
        assert_eq!(r.status(), 200);
        assert!(r.text().unwrap().contains("/v1/models"));
        let page = client.get(&url).send().unwrap().text().unwrap();
        assert!(page.contains("MOD"));
        assert!(client.get(format!("{url}/health")).send().unwrap().text().unwrap().contains("model_running"));
        gw.stop();
    }
}
