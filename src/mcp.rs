//! MCP（Model Context Protocol）客户端。
//!
//! 支持三种传输：
//! - stdio：启动本地进程，按行收发 JSON-RPC；
//! - Streamable HTTP：POST JSON-RPC，回答可能是 JSON 或 SSE，带 `Mcp-Session-Id`；
//! - 旧版 HTTP+SSE：GET `/sse` 拿到 `endpoint` 事件后 POST 消息，回答从 SSE 流里取。
//!
//! 配置文件和 Claude Desktop / Cursor 的 `mcpServers` 格式兼容。

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub const PROTOCOL_VERSION: &str = "2025-03-26";
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const INIT_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ServerConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// "stdio" / "http" / "sse"；省略时按 command / url 推断（url 以 /sse 结尾视为 sse）。
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ServerConfig {
    pub fn transport(&self) -> Result<&'static str, String> {
        match self.kind.as_deref() {
            Some("stdio") => return Ok("stdio"),
            Some("http") | Some("streamable-http") | Some("streamableHttp") => return Ok("http"),
            Some("sse") => return Ok("sse"),
            Some(other) => return Err(format!("不支持的 MCP 传输类型：{other}")),
            None => {}
        }
        if self.command.as_deref().is_some_and(|c| !c.trim().is_empty()) {
            Ok("stdio")
        } else if let Some(url) = &self.url {
            if url.trim_end_matches('/').ends_with("/sse") { Ok("sse") } else { Ok("http") }
        } else {
            Err("MCP 服务需要 command（本地程序）或 url（远程服务）".to_string())
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct McpConfig {
    #[serde(rename = "mcpServers", default)]
    pub servers: BTreeMap<String, ServerConfig>,
}

impl McpConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| format!("MCP 配置不是有效的 JSON：{e}"))?;
        // 也接受直接给出 { name: {...} } 的写法
        let config = if value.get("mcpServers").is_some() {
            serde_json::from_value(value).map_err(|e| format!("MCP 配置格式不对：{e}"))?
        } else if value.as_object().is_some_and(|o| o.values().all(|v| v.get("command").is_some() || v.get("url").is_some())) {
            McpConfig { servers: serde_json::from_value(value).map_err(|e| format!("MCP 配置格式不对：{e}"))? }
        } else {
            return Err("MCP 配置需要 mcpServers 对象".to_string());
        };
        for (name, server) in &config.servers {
            if name.trim().is_empty() || name.len() > 64 {
                return Err("MCP 服务名字不能为空且不超过 64 个字符".to_string());
            }
            server.transport().map_err(|e| format!("{name}：{e}"))?;
        }
        Ok(config)
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct McpTool {
    pub server: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// 把 MCP 工具名改成 OpenAI 工具名：`mcp__服务__工具`，只保留安全字符，最长 64。
pub fn openai_tool_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect() };
    let mut name = format!("mcp__{}__{}", clean(server), clean(tool));
    name.truncate(64);
    name
}

pub fn openai_tools(tools: &[McpTool]) -> Vec<Value> {
    tools.iter().map(|t| json!({
        "type": "function",
        "function": {
            "name": openai_tool_name(&t.server, &t.name),
            "description": format!("[MCP·{}] {}", t.server, t.description.chars().take(900).collect::<String>()),
            "parameters": if t.input_schema.is_object() { t.input_schema.clone() } else { json!({"type":"object","properties":{}}) },
        }
    })).collect()
}

/// 把工具调用结果（content 数组）转成给模型看的文字；图片只保留说明。
pub fn result_text(result: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(items) = result["content"].as_array() {
        for item in items {
            match item["type"].as_str() {
                Some("text") => parts.push(item["text"].as_str().unwrap_or_default().to_string()),
                Some("image") => parts.push(format!("[图片 {}]", item["mimeType"].as_str().unwrap_or("image"))),
                Some("resource") => parts.push(item["resource"]["text"].as_str().map(str::to_string).unwrap_or_else(|| item["resource"]["uri"].as_str().unwrap_or("").to_string())),
                _ => parts.push(item.to_string()),
            }
        }
    }
    if parts.is_empty() {
        if let Some(structured) = result.get("structuredContent") { parts.push(structured.to_string()); }
    }
    let mut text = parts.join("\n");
    if result["isError"].as_bool() == Some(true) { text = format!("工具返回错误：{text}"); }
    text
}

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": {"name": "MOD", "version": env!("CARGO_PKG_VERSION")}
    })
}

/// 从 JSON-RPC 回答里取 result 或者把 error 变成错误文字。
pub fn take_result(response: &Value) -> Result<Value, String> {
    if let Some(error) = response.get("error") {
        return Err(format!("MCP 错误 {}：{}", error["code"], error["message"].as_str().unwrap_or("")));
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

/// 解析一段 SSE 文本，返回 (event, data) 列表。
pub fn parse_sse(text: &str) -> Vec<(String, String)> {
    let mut events = Vec::new();
    let mut event = String::new();
    let mut data = Vec::new();
    for line in text.lines().chain(std::iter::once("")) {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            if !data.is_empty() {
                events.push((if event.is_empty() { "message".to_string() } else { event.clone() }, data.join("\n")));
            }
            event.clear();
            data.clear();
        } else if let Some(v) = line.strip_prefix("event:") {
            event = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("data:") {
            data.push(v.strip_prefix(' ').unwrap_or(v).to_string());
        }
    }
    events
}

trait Transport: Send {
    fn send(&mut self, message: &Value) -> Result<(), String>;
    /// 发送请求并等 id 对应的回答。
    fn request(&mut self, message: &Value, timeout: Duration) -> Result<Value, String>;
    fn close(&mut self);
}

// ------------------------------------------------------------------ stdio

struct StdioTransport {
    child: Child,
    stdin: ChildStdin,
    responses: Receiver<Value>,
    stderr_tail: Arc<Mutex<String>>,
}

impl StdioTransport {
    fn spawn(config: &ServerConfig) -> Result<Self, String> {
        let command = config.command.as_deref().unwrap_or_default().trim();
        let mut cmd = resolve_command(command, &config.args);
        cmd.envs(&config.env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("启动 {command} 失败：{e}（请确认已安装并在 PATH 里）"))?;
        let stdin = child.stdin.take().ok_or("无法写入 MCP 进程")?;
        let stdout = child.stdout.take().ok_or("无法读取 MCP 进程")?;
        let stderr = child.stderr.take();
        let (tx, rx): (Sender<Value>, Receiver<Value>) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let line = line.trim();
                if line.is_empty() { continue; }
                if let Ok(value) = serde_json::from_str::<Value>(line) {
                    if tx.send(value).is_err() { break; }
                }
            }
        });
        let stderr_tail = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = stderr {
            let tail = stderr_tail.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut t = tail.lock().unwrap();
                    t.push_str(&line);
                    t.push('\n');
                    if t.len() > 4000 { let cut = t.len() - 3000; let idx = t.char_indices().map(|(i, _)| i).find(|i| *i >= cut).unwrap_or(0); *t = t[idx..].to_string(); }
                }
            });
        }
        Ok(Self { child, stdin, responses: rx, stderr_tail })
    }
}

/// Windows 上 npx / uvx 等是 .cmd 脚本，需要经过 cmd /c 启动。
fn resolve_command(command: &str, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        let lower = command.to_ascii_lowercase();
        let needs_shell = ["npx", "npm", "pnpm", "yarn", "bunx", "uvx"].iter().any(|n| lower == *n) || lower.ends_with(".cmd") || lower.ends_with(".bat");
        if needs_shell {
            let mut cmd = Command::new("cmd");
            cmd.arg("/C").arg(command).args(args);
            return cmd;
        }
    }
    let mut cmd = Command::new(command);
    cmd.args(args);
    cmd
}

impl Transport for StdioTransport {
    fn send(&mut self, message: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(message).map_err(|e| e.to_string())?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).and_then(|_| self.stdin.flush()).map_err(|e| {
            let tail = self.stderr_tail.lock().map(|t| t.clone()).unwrap_or_default();
            format!("MCP 进程已退出：{e}\n{tail}")
        })
    }

    fn request(&mut self, message: &Value, timeout: Duration) -> Result<Value, String> {
        self.send(message)?;
        let id = message["id"].clone();
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.responses.recv_timeout(left) {
                Ok(value) if value.get("id") == Some(&id) && value.get("method").is_none() => return Ok(value),
                Ok(value) => {
                    // 服务端发来的请求（如 ping / roots/list）：礼貌回一个空结果
                    if value.get("method").is_some() && value.get("id").is_some() {
                        let _ = self.send(&json!({"jsonrpc":"2.0","id":value["id"],"result":{}}));
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Err("等待 MCP 回答超时".to_string()),
                Err(RecvTimeoutError::Disconnected) => {
                    let tail = self.stderr_tail.lock().map(|t| t.clone()).unwrap_or_default();
                    return Err(format!("MCP 进程已退出。{tail}"));
                }
            }
        }
    }

    fn close(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ------------------------------------------------------------------ Streamable HTTP

struct HttpTransport {
    url: String,
    headers: BTreeMap<String, String>,
    session: Option<String>,
    client: reqwest::blocking::Client,
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(CALL_TIMEOUT)
        .user_agent(concat!("MOD/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

impl HttpTransport {
    fn new(config: &ServerConfig) -> Result<Self, String> {
        let url = config.url.clone().unwrap_or_default();
        let parsed = url::Url::parse(&url).map_err(|_| format!("MCP 地址无效：{url}"))?;
        if !matches!(parsed.scheme(), "http" | "https") { return Err("MCP 地址只能是 http/https".to_string()); }
        Ok(Self { url, headers: config.headers.clone(), session: None, client: http_client()? })
    }

    fn post(&mut self, message: &Value) -> Result<Option<Value>, String> {
        let mut req = self.client.post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .header("MCP-Protocol-Version", PROTOCOL_VERSION);
        for (k, v) in &self.headers { req = req.header(k.as_str(), v.as_str()); }
        if let Some(s) = &self.session { req = req.header("Mcp-Session-Id", s.as_str()); }
        let response = req.json(message).send().map_err(|e| format!("连接 MCP 服务失败：{e}"))?;
        if let Some(s) = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) { self.session = Some(s.to_string()); }
        let status = response.status();
        let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let body = response.text().map_err(|e| format!("读取 MCP 回答失败：{e}"))?;
        if !status.is_success() {
            return Err(format!("MCP 服务返回 HTTP {status}：{}", body.chars().take(500).collect::<String>()));
        }
        if message.get("id").is_none() || body.trim().is_empty() { return Ok(None); }
        let id = &message["id"];
        if content_type.contains("text/event-stream") {
            for (_, data) in parse_sse(&body) {
                if let Ok(v) = serde_json::from_str::<Value>(&data) {
                    if v.get("id") == Some(id) { return Ok(Some(v)); }
                }
            }
            Err("MCP 服务的 SSE 回答里没有对应的结果".to_string())
        } else {
            serde_json::from_str(&body).map(Some).map_err(|e| format!("MCP 回答不是 JSON：{e}"))
        }
    }
}

impl Transport for HttpTransport {
    fn send(&mut self, message: &Value) -> Result<(), String> { self.post(message).map(|_| ()) }
    fn request(&mut self, message: &Value, _timeout: Duration) -> Result<Value, String> {
        self.post(message)?.ok_or_else(|| "MCP 服务没有返回结果".to_string())
    }
    fn close(&mut self) {
        if let Some(s) = &self.session {
            let _ = self.client.delete(&self.url).header("Mcp-Session-Id", s.as_str()).send();
        }
    }
}

// ------------------------------------------------------------------ 旧版 SSE

struct SseTransport {
    post_url: String,
    headers: BTreeMap<String, String>,
    client: reqwest::blocking::Client,
    responses: Receiver<Value>,
}

impl SseTransport {
    fn connect(config: &ServerConfig) -> Result<Self, String> {
        let url = config.url.clone().unwrap_or_default();
        let base = url::Url::parse(&url).map_err(|_| format!("MCP 地址无效：{url}"))?;
        let stream_client = reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(15)).timeout(None).build().map_err(|e| e.to_string())?;
        let mut req = stream_client.get(&url).header("Accept", "text/event-stream");
        for (k, v) in &config.headers { req = req.header(k.as_str(), v.as_str()); }
        let response = req.send().map_err(|e| format!("连接 MCP SSE 失败：{e}"))?;
        if !response.status().is_success() { return Err(format!("MCP SSE 返回 HTTP {}", response.status())); }
        let (endpoint_tx, endpoint_rx) = mpsc::channel::<String>();
        let (tx, rx) = mpsc::channel::<Value>();
        thread::spawn(move || {
            let reader = BufReader::new(response);
            let mut event = String::new();
            let mut data = String::new();
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let line = line.trim_end_matches('\r').to_string();
                if line.is_empty() {
                    if event == "endpoint" { let _ = endpoint_tx.send(data.clone()); }
                    else if !data.is_empty() { if let Ok(v) = serde_json::from_str::<Value>(&data) { if tx.send(v).is_err() { break; } } }
                    event.clear(); data.clear();
                } else if let Some(v) = line.strip_prefix("event:") { event = v.trim().to_string(); }
                else if let Some(v) = line.strip_prefix("data:") { if !data.is_empty() { data.push('\n'); } data.push_str(v.trim_start()); }
            }
        });
        let endpoint = endpoint_rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "MCP SSE 服务没有发来 endpoint 事件".to_string())?;
        let post_url = base.join(&endpoint).map_err(|_| "MCP SSE endpoint 无效".to_string())?.to_string();
        Ok(Self { post_url, headers: config.headers.clone(), client: http_client()?, responses: rx })
    }
}

impl Transport for SseTransport {
    fn send(&mut self, message: &Value) -> Result<(), String> {
        let mut req = self.client.post(&self.post_url).json(message);
        for (k, v) in &self.headers { req = req.header(k.as_str(), v.as_str()); }
        let r = req.send().map_err(|e| format!("发送 MCP 消息失败：{e}"))?;
        if !r.status().is_success() { return Err(format!("MCP 服务返回 HTTP {}", r.status())); }
        Ok(())
    }
    fn request(&mut self, message: &Value, timeout: Duration) -> Result<Value, String> {
        self.send(message)?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match self.responses.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok(v) if v.get("id") == Some(&message["id"]) && v.get("method").is_none() => return Ok(v),
                Ok(_) => continue,
                Err(_) => return Err("等待 MCP 回答超时".to_string()),
            }
        }
    }
    fn close(&mut self) {}
}

// ------------------------------------------------------------------ 会话

pub struct Session {
    transport: Box<dyn Transport>,
    next_id: u64,
    pub server_name: String,
    pub tools: Vec<McpTool>,
    pub server_info: Value,
}

impl Session {
    pub fn connect(name: &str, config: &ServerConfig) -> Result<Self, String> {
        let transport: Box<dyn Transport> = match config.transport()? {
            "stdio" => Box::new(StdioTransport::spawn(config)?),
            "sse" => Box::new(SseTransport::connect(config)?),
            _ => Box::new(HttpTransport::new(config)?),
        };
        let mut session = Self { transport, next_id: 1, server_name: name.to_string(), tools: Vec::new(), server_info: Value::Null };
        let init = session.call_raw("initialize", initialize_params(), INIT_TIMEOUT)?;
        session.server_info = init.get("serverInfo").cloned().unwrap_or(Value::Null);
        session.transport.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        session.refresh_tools()?;
        Ok(session)
    }

    fn call_raw(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let response = self.transport.request(&request(id, method, params), timeout)?;
        take_result(&response)
    }

    pub fn refresh_tools(&mut self) -> Result<(), String> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = match &cursor { Some(c) => json!({"cursor": c}), None => json!({}) };
            let result = self.call_raw("tools/list", params, INIT_TIMEOUT)?;
            for tool in result["tools"].as_array().cloned().unwrap_or_default() {
                tools.push(McpTool {
                    server: self.server_name.clone(),
                    name: tool["name"].as_str().unwrap_or_default().to_string(),
                    description: tool["description"].as_str().unwrap_or_default().to_string(),
                    input_schema: tool.get("inputSchema").cloned().unwrap_or_else(|| json!({"type":"object"})),
                });
            }
            cursor = result["nextCursor"].as_str().map(str::to_string);
            if cursor.is_none() { break; }
        }
        self.tools = tools;
        Ok(())
    }

    pub fn call_tool(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let arguments = if arguments.is_object() { arguments } else { Value::Object(Map::new()) };
        self.call_raw("tools/call", json!({"name": tool, "arguments": arguments}), CALL_TIMEOUT)
    }
}

impl Drop for Session {
    fn drop(&mut self) { self.transport.close(); }
}

/// 管理全部已连接的 MCP 服务。
#[derive(Default)]
pub struct Manager {
    sessions: HashMap<String, Arc<Mutex<Session>>>,
    errors: HashMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub name: String,
    pub transport: String,
    pub enabled: bool,
    pub connected: bool,
    pub error: Option<String>,
    pub tools: Vec<McpTool>,
}

impl Manager {
    /// 按配置重新连接：关掉全部旧连接，再连接所有启用的服务。
    pub fn restart(&mut self, config: &McpConfig) {
        self.sessions.clear();
        self.errors.clear();
        for (name, server) in &config.servers {
            if server.disabled { continue; }
            match Session::connect(name, server) {
                Ok(session) => { self.sessions.insert(name.clone(), Arc::new(Mutex::new(session))); }
                Err(e) => { self.errors.insert(name.clone(), e); }
            }
        }
    }

    pub fn stop_all(&mut self) { self.sessions.clear(); }

    pub fn status(&self, config: &McpConfig) -> Vec<ServerStatus> {
        config.servers.iter().map(|(name, server)| {
            let session = self.sessions.get(name);
            ServerStatus {
                name: name.clone(),
                transport: server.transport().unwrap_or("?").to_string(),
                enabled: !server.disabled,
                connected: session.is_some(),
                error: self.errors.get(name).cloned(),
                tools: session.map(|s| s.lock().map(|s| s.tools.clone()).unwrap_or_default()).unwrap_or_default(),
            }
        }).collect()
    }

    pub fn tools(&self) -> Vec<McpTool> {
        self.sessions.values().flat_map(|s| s.lock().map(|s| s.tools.clone()).unwrap_or_default()).collect()
    }

    pub fn session(&self, server: &str) -> Option<Arc<Mutex<Session>>> { self.sessions.get(server).cloned() }

    /// 按 OpenAI 工具名（mcp__服务__工具）找到服务和原始工具名。
    pub fn resolve(&self, openai_name: &str) -> Option<(String, String)> {
        self.tools().into_iter().find(|t| openai_tool_name(&t.server, &t.name) == openai_name).map(|t| (t.server, t.name))
    }
}

/// 在不持有管理器锁的情况下调用工具。
pub fn call(session: Arc<Mutex<Session>>, tool: &str, arguments: Value) -> Result<Value, String> {
    let mut guard = session.lock().map_err(|_| "MCP 会话不可用".to_string())?;
    guard.call_tool(tool, arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_style_config_and_infers_transport() {
        let c = McpConfig::parse(r#"{"mcpServers":{"fs":{"command":"npx","args":["-y","@modelcontextprotocol/server-filesystem","/tmp"]},"web":{"url":"https://example.com/mcp"},"old":{"url":"http://localhost:3000/sse"}}}"#).unwrap();
        assert_eq!(c.servers["fs"].transport().unwrap(), "stdio");
        assert_eq!(c.servers["web"].transport().unwrap(), "http");
        assert_eq!(c.servers["old"].transport().unwrap(), "sse");
        let bare = McpConfig::parse(r#"{"a":{"command":"x"}}"#).unwrap();
        assert!(bare.servers.contains_key("a"));
        assert!(McpConfig::parse(r#"{"mcpServers":{"bad":{}}}"#).is_err());
        assert!(McpConfig::parse("[").is_err());
    }

    #[test]
    fn tool_names_are_safe_and_bounded() {
        assert_eq!(openai_tool_name("my server", "read.file"), "mcp__my_server__read_file");
        assert!(openai_tool_name(&"s".repeat(80), "t").len() <= 64);
        let tools = openai_tools(&[McpTool { server: "a".into(), name: "b".into(), description: "d".into(), input_schema: json!(null) }]);
        assert_eq!(tools[0]["function"]["parameters"]["type"], "object");
    }

    #[test]
    fn sse_and_results() {
        let events = parse_sse("event: endpoint\ndata: /messages?x=1\n\ndata: {\"id\":1}\n\n");
        assert_eq!(events[0], ("endpoint".to_string(), "/messages?x=1".to_string()));
        assert_eq!(events[1].0, "message");
        let text = result_text(&json!({"content":[{"type":"text","text":"ok"},{"type":"image","mimeType":"image/png"}],"isError":true}));
        assert!(text.starts_with("工具返回错误") && text.contains("[图片 image/png]"));
        assert!(take_result(&json!({"error":{"code":-32601,"message":"nope"}})).is_err());
    }

    /// 用 python3 写一个极简 stdio MCP 服务做端到端测试；没有 python3 时跳过。
    #[test]
    fn stdio_end_to_end_with_fake_server() {
        let python = ["python3", "python"].into_iter().find(|p| Command::new(p).arg("--version").output().map(|o| o.status.success()).unwrap_or(false));
        let Some(python) = python else { return };
        let script = r#"
import sys, json
for line in sys.stdin:
    m = json.loads(line)
    if 'id' not in m: continue
    if m['method'] == 'initialize':
        r = {'protocolVersion': '2025-03-26', 'capabilities': {'tools': {}}, 'serverInfo': {'name': 'fake'}}
    elif m['method'] == 'tools/list':
        r = {'tools': [{'name': 'echo', 'description': 'Echo back', 'inputSchema': {'type': 'object', 'properties': {'text': {'type': 'string'}}}}]}
    elif m['method'] == 'tools/call':
        r = {'content': [{'type': 'text', 'text': 'echo:' + m['params']['arguments'].get('text', '')}]}
    else:
        r = {}
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
"#;
        let config = ServerConfig { command: Some(python.to_string()), args: vec!["-u".into(), "-c".into(), script.into()], ..Default::default() };
        let mut manager = Manager::default();
        let mut cfg = McpConfig::default();
        cfg.servers.insert("fake".into(), config);
        manager.restart(&cfg);
        let status = manager.status(&cfg);
        assert!(status[0].connected, "{:?}", status[0].error);
        assert_eq!(status[0].tools[0].name, "echo");
        let (server, tool) = manager.resolve("mcp__fake__echo").unwrap();
        let result = call(manager.session(&server).unwrap(), &tool, json!({"text":"hi"})).unwrap();
        assert_eq!(result_text(&result), "echo:hi");
        manager.stop_all();
    }
}
