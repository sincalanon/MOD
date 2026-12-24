//! 通用的 OpenAI 兼容客户端：本机 llama-server、用户自己的第三方 API（DeepSeek、通义、OpenAI……）
//! 以及知识库用的嵌入服务都走这里。只依赖 reqwest 阻塞客户端，方便在后台线程里调用。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Duration;

/// 一个 OpenAI 兼容的服务端点。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    /// 形如 `https://api.deepseek.com/v1` 或 `http://127.0.0.1:8666/v1`。
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
}

impl Endpoint {
    pub fn local(host: &str, port: u16) -> Self {
        Self {
            base_url: format!("http://{host}:{port}/v1"),
            api_key: String::new(),
            model: "local-model".to_string(),
        }
    }

    /// 拼出 `{base}/{path}`，容忍 base 末尾多余的 `/`。
    pub fn url(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.base_url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    pub fn validate(&self) -> Result<(), String> {
        let parsed = url::Url::parse(self.base_url.trim())
            .map_err(|_| format!("API 地址无效：{}", self.base_url))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("API 地址只能是 http 或 https".to_string());
        }
        if self.api_key.contains(['\r', '\n']) {
            return Err("API Key 含有换行符".to_string());
        }
        Ok(())
    }
}

/// 本机或局域网地址（127.0.0.1、localhost、::1、10/172.16/192.168 私有段）。
/// 这些地址必须绕过系统代理：Windows 上开着 Clash/V2Ray 等“系统代理”时，
/// reqwest 会把 http://127.0.0.1:8666 也转发给代理，导致本机 llama-server 对话失败
/// （v1.0.0 “对话无法运行”的根因之一）。
pub fn is_local_url(base_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(base_url.trim()) else { return false };
    match parsed.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost") || d.ends_with(".localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

fn client_for(endpoint: &Endpoint, timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .user_agent(concat!("MOD/", env!("CARGO_PKG_VERSION")));
    if is_local_url(&endpoint.base_url) {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|error| format!("无法初始化 HTTP 客户端：{error}"))
}

/// 把 HTTP 错误翻译成用户看得懂的说明（401/403/404/429/5xx）。
pub fn explain_status(status: u16, body: &str, endpoint: &Endpoint) -> String {
    let detail = extract_error_message(body).unwrap_or_else(|| body.chars().take(400).collect());
    let hint = match status {
        401 => "API Key 无效或未填写（HTTP 401）。请在「设置 → 模型来源 / API」里检查密钥".to_string(),
        403 => "没有权限访问这个模型（HTTP 403）。请检查 API Key 的权限或账户余额".to_string(),
        404 => format!("接口或模型不存在（HTTP 404）。请检查地址 {} 和模型名「{}」", endpoint.base_url, endpoint.model),
        429 => "请求太频繁或额度用完（HTTP 429），请稍后再试".to_string(),
        400 => "请求被拒绝（HTTP 400）".to_string(),
        500..=599 => format!("服务端出错（HTTP {status}）"),
        _ => format!("HTTP {status}"),
    };
    if detail.trim().is_empty() { hint } else { format!("{hint}：{}", detail.trim()) }
}

/// 从 `{"error":{"message":..}}` / `{"error":"..."}` / `{"message":..}` 中取出错误说明。
pub fn extract_error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body.trim()).ok()?;
    let e = &value["error"];
    e["message"].as_str().or_else(|| e.as_str()).or_else(|| value["message"].as_str()).or_else(|| value["detail"].as_str()).map(|s| s.chars().take(600).collect())
}

fn connect_error(endpoint: &Endpoint, error: reqwest::Error) -> String {
    if is_local_url(&endpoint.base_url) {
        if error.is_connect() {
            return format!("连接不上本机模型服务 {}：模型可能还在加载、已退出或端口被占用。请到「运行」页查看状态后重试（{error}）", endpoint.base_url);
        }
        if error.is_timeout() { return format!("本机模型服务 {} 响应超时（{error}）", endpoint.base_url); }
    }
    if error.is_timeout() { return format!("连接 {} 超时，请检查网络（{error}）", endpoint.base_url); }
    format!("连接 {} 失败：{}", endpoint.base_url, error_chain(&error))
}

/// reqwest 的顶层错误只有一句 “error sending request”，真正原因（证书、代理、DNS）在 source 链里。
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let line = cause.to_string();
        if !text.contains(&line) { text.push_str(" → "); text.push_str(&line); }
        source = cause.source();
    }
    text
}

fn authorized(
    request: reqwest::blocking::RequestBuilder,
    endpoint: &Endpoint,
) -> reqwest::blocking::RequestBuilder {
    if endpoint.api_key.trim().is_empty() {
        request
    } else {
        request.bearer_auth(endpoint.api_key.trim())
    }
}

fn error_body(response: reqwest::blocking::Response, endpoint: &Endpoint) -> String {
    let status = response.status().as_u16();
    let body: String = response.text().unwrap_or_default().chars().take(2000).collect();
    explain_status(status, &body, endpoint)
}

/// 列出服务端提供的模型（`GET /models`）。
pub fn list_models(endpoint: &Endpoint) -> Result<Vec<String>, String> {
    endpoint.validate()?;
    let response = authorized(client_for(endpoint, Duration::from_secs(30))?.get(endpoint.url("models")), endpoint)
        .send()
        .map_err(|error| connect_error(endpoint, error))?;
    if !response.status().is_success() {
        return Err(error_body(response, endpoint));
    }
    let value: Value = response.json().map_err(|error| format!("模型列表不是 JSON：{error}"))?;
    let mut models: Vec<String> = value["data"]
        .as_array()
        .or_else(|| value["models"].as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item["id"]
                        .as_str()
                        .or_else(|| item["name"].as_str())
                        .or_else(|| item["model"].as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    models.sort();
    models.dedup();
    Ok(models)
}

/// 构造聊天请求体。`messages` 原样传递（可以包含图片内容数组和工具消息）。
pub fn chat_body(
    endpoint: &Endpoint,
    messages: &Value,
    tools: Option<&Value>,
    temperature: Option<f32>,
    stream: bool,
) -> Value {
    let mut body = json!({
        "model": if endpoint.model.is_empty() { "local-model" } else { endpoint.model.as_str() },
        "messages": messages,
        "stream": stream,
    });
    if let Some(temperature) = temperature.filter(|value| value.is_finite()) {
        body["temperature"] = json!(temperature.clamp(0.0, 2.0));
    }
    if let Some(tools) = tools.filter(|tools| tools.as_array().is_some_and(|items| !items.is_empty())) {
        body["tools"] = tools.clone();
        body["tool_choice"] = json!("auto");
    }
    body
}

/// 非流式聊天，返回第一条 choice 的 `message`（可能含 `tool_calls`）。
pub fn chat(
    endpoint: &Endpoint,
    messages: &Value,
    tools: Option<&Value>,
    temperature: Option<f32>,
) -> Result<Value, String> {
    endpoint.validate()?;
    let response = authorized(
        client_for(endpoint, Duration::from_secs(30 * 60))?
            .post(endpoint.url("chat/completions"))
            .json(&chat_body(endpoint, messages, tools, temperature, false)),
        endpoint,
    )
    .send()
    .map_err(|error| connect_error(endpoint, error))?;
    if !response.status().is_success() {
        return Err(error_body(response, endpoint));
    }
    let value: Value = response.json().map_err(|error| format!("回答不是 JSON：{error}"))?;
    value["choices"][0]["message"]
        .as_object()
        .map(|message| Value::Object(message.clone()))
        .ok_or_else(|| "回答里没有 choices[0].message".to_string())
}

/// 一行 SSE 数据解析出的增量。
#[derive(Debug, Default, PartialEq)]
pub struct StreamDelta {
    pub content: String,
    pub reasoning: String,
    pub done: bool,
}

/// 解析一行 `data: {...}` 形式的 SSE。非 data 行返回 None。
pub fn parse_sse_line(line: &str) -> Option<StreamDelta> {
    let data = line.strip_prefix("data:")?.trim();
    if data == "[DONE]" {
        return Some(StreamDelta {
            done: true,
            ..Default::default()
        });
    }
    let value: Value = serde_json::from_str(data).ok()?;
    let delta = &value["choices"][0]["delta"];
    Some(StreamDelta {
        content: delta["content"].as_str().unwrap_or_default().to_string(),
        reasoning: delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
            .unwrap_or_default()
            .to_string(),
        done: value["choices"][0]["finish_reason"].is_string(),
    })
}

/// 流式聊天：每个增量回调一次；`cancelled` 返回 true 时提前结束。返回完整文本。
pub fn stream_chat(
    endpoint: &Endpoint,
    messages: &Value,
    temperature: Option<f32>,
    mut on_delta: impl FnMut(&StreamDelta),
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    endpoint.validate()?;
    let response = authorized(
        client_for(endpoint, Duration::from_secs(30 * 60))?
            .post(endpoint.url("chat/completions"))
            .json(&chat_body(endpoint, messages, None, temperature, true)),
        endpoint,
    )
    .send()
    .map_err(|error| connect_error(endpoint, error))?;
    if !response.status().is_success() {
        return Err(error_body(response, endpoint));
    }
    let mut text = String::new();
    let mut reasoning_len = 0usize;
    let mut non_sse = String::new();
    let reader = BufReader::new(response);
    for line in reader.lines() {
        if cancelled() {
            break;
        }
        let line = line.map_err(|error| format!("读取流式回答失败：{error}"))?;
        let trimmed = line.trim_end();
        if let Some(message) = sse_error(trimmed) {
            return Err(format!("模型服务返回错误：{message}"));
        }
        if !trimmed.is_empty() && !trimmed.starts_with("data:") && !trimmed.starts_with(':') && !trimmed.starts_with("event:") && !trimmed.starts_with("id:") && non_sse.len() < 4000 {
            non_sse.push_str(trimmed);
        }
        if let Some(delta) = parse_sse_line(trimmed) {
            reasoning_len += delta.reasoning.len();
            text.push_str(&delta.content);
            let finished = delta.done;
            on_delta(&delta);
            if finished && delta.content.is_empty() && delta.reasoning.is_empty() {
                // 结束标记；继续读到流关闭即可
            }
        }
    }
    if text.is_empty() && reasoning_len == 0 && !cancelled() {
        if let Some(message) = extract_error_message(&non_sse) {
            return Err(format!("模型服务返回错误：{message}"));
        }
        if !non_sse.trim().is_empty() {
            return Err(format!("模型服务返回了无法识别的内容：{}", non_sse.chars().take(300).collect::<String>()));
        }
    }
    Ok(text)
}

/// llama-server / 部分网关在流里用 `error: {...}` 或 `data: {"error":...}` 报错。
pub fn sse_error(line: &str) -> Option<String> {
    let data = line.strip_prefix("error:").or_else(|| line.strip_prefix("data:"))?.trim();
    if !data.starts_with('{') { return None; }
    let value: Value = serde_json::from_str(data).ok()?;
    if value.get("error").is_none() { return None; }
    extract_error_message(data).or_else(|| Some(value["error"].to_string()))
}

/// 调用 `/embeddings`，返回与输入同序的向量（已做 L2 归一化）。
pub fn embeddings(endpoint: &Endpoint, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
    endpoint.validate()?;
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let response = authorized(
        client_for(endpoint, Duration::from_secs(10 * 60))?
            .post(endpoint.url("embeddings"))
            .json(&json!({ "model": if endpoint.model.is_empty() { "embedding" } else { endpoint.model.as_str() }, "input": inputs })),
        endpoint,
    )
    .send()
    .map_err(|error| format!("连接嵌入服务失败：{error}"))?;
    if !response.status().is_success() {
        return Err(error_body(response, endpoint));
    }
    let value: Value = response.json().map_err(|error| format!("嵌入结果不是 JSON：{error}"))?;
    parse_embeddings(&value, inputs.len())
}

pub fn parse_embeddings(value: &Value, expected: usize) -> Result<Vec<Vec<f32>>, String> {
    let items = value["data"]
        .as_array()
        .ok_or_else(|| "嵌入结果缺少 data".to_string())?;
    let mut out = vec![Vec::new(); items.len()];
    for (position, item) in items.iter().enumerate() {
        let index = item["index"].as_u64().map(|v| v as usize).unwrap_or(position);
        let vector: Vec<f32> = item["embedding"]
            .as_array()
            .ok_or_else(|| "嵌入结果缺少 embedding".to_string())?
            .iter()
            .map(|number| number.as_f64().unwrap_or(0.0) as f32)
            .collect();
        if index < out.len() {
            out[index] = normalize(vector);
        }
    }
    if out.len() != expected || out.iter().any(Vec::is_empty) {
        return Err("嵌入结果数量与输入不一致".to_string());
    }
    Ok(out)
}

pub fn normalize(mut vector: Vec<f32>) -> Vec<f32> {
    let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut vector {
            *x /= norm;
        }
    }
    vector
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_joins_without_double_slash() {
        let endpoint = Endpoint {
            base_url: "https://api.example.com/v1/".into(),
            ..Default::default()
        };
        assert_eq!(endpoint.url("/models"), "https://api.example.com/v1/models");
        assert_eq!(Endpoint::local("127.0.0.1", 8666).url("chat/completions"), "http://127.0.0.1:8666/v1/chat/completions");
    }

    #[test]
    fn validate_rejects_bad_scheme_and_key() {
        let mut endpoint = Endpoint { base_url: "ftp://x".into(), ..Default::default() };
        assert!(endpoint.validate().is_err());
        endpoint.base_url = "https://x.org/v1".into();
        endpoint.api_key = "a\nb".into();
        assert!(endpoint.validate().is_err());
        endpoint.api_key = "sk-1".into();
        assert!(endpoint.validate().is_ok());
    }

    #[test]
    fn sse_parsing_handles_content_reasoning_and_done() {
        let d = parse_sse_line(r#"data: {"choices":[{"delta":{"content":"你好"}}]}"#).unwrap();
        assert_eq!(d.content, "你好");
        let d = parse_sse_line(r#"data: {"choices":[{"delta":{"reasoning_content":"想"}}]}"#).unwrap();
        assert_eq!(d.reasoning, "想");
        assert!(parse_sse_line("data: [DONE]").unwrap().done);
        assert!(parse_sse_line(": keep-alive").is_none());
    }

    #[test]
    fn chat_body_only_sends_tools_when_present() {
        let endpoint = Endpoint { base_url: "http://x/v1".into(), model: "m".into(), ..Default::default() };
        let body = chat_body(&endpoint, &json!([]), Some(&json!([])), Some(5.0), false);
        assert!(body.get("tools").is_none());
        assert_eq!(body["temperature"], json!(2.0));
        let body = chat_body(&endpoint, &json!([]), Some(&json!([{"type":"function"}])), None, true);
        assert_eq!(body["tool_choice"], "auto");
        assert_eq!(body["model"], "m");
    }

    #[test]
    fn embeddings_are_ordered_and_normalized() {
        let value = json!({"data":[{"index":1,"embedding":[0.0,2.0]},{"index":0,"embedding":[3.0,4.0]}]});
        let out = parse_embeddings(&value, 2).unwrap();
        assert!((out[0][0] - 0.6).abs() < 1e-6);
        assert!((out[1][1] - 1.0).abs() < 1e-6);
        assert!(parse_embeddings(&value, 3).is_err());
        assert!((cosine(&out[0], &out[0]) - 1.0).abs() < 1e-5);
    }

    /// 真实联网测试：`MOD_LIVE_API=1 cargo test --lib live_api -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_api_modelscope() {
        let ep = Endpoint { base_url: "https://api-inference.modelscope.cn/v1".into(), model: "Qwen/Qwen3.8-Flash-Next".into(), ..Default::default() };
        let r = chat(&ep, &json!([{"role":"user","content":"say hi"}]), None, None);
        println!("{r:?}");
        assert!(r.is_ok());
    }

    #[test]
    fn local_urls_bypass_proxy() {
        assert!(is_local_url("http://127.0.0.1:8666/v1"));
        assert!(is_local_url("http://localhost:8080/v1"));
        assert!(is_local_url("http://192.168.1.20:8666/v1"));
        assert!(is_local_url("http://[::1]:8666/v1"));
        assert!(!is_local_url("https://api-inference.modelscope.cn/v1"));
        assert!(!is_local_url("https://api.deepseek.com/v1"));
    }

    #[test]
    fn errors_are_explained() {
        let ep = Endpoint { base_url: "https://x.org/v1".into(), model: "m".into(), ..Default::default() };
        let m = explain_status(401, r#"{"error":{"message":"bad key"}}"#, &ep);
        assert!(m.contains("401") && m.contains("bad key") && m.contains("API Key"));
        assert!(explain_status(404, "", &ep).contains("「m」"));
        assert_eq!(extract_error_message(r#"{"error":"boom"}"#).as_deref(), Some("boom"));
        assert_eq!(sse_error(r#"error: {"error":{"message":"ctx too long"}}"#).as_deref(), Some("ctx too long"));
        assert_eq!(sse_error(r#"data: {"error":{"code":500,"message":"oops"}}"#).as_deref(), Some("oops"));
        assert!(sse_error(r#"data: {"choices":[{"delta":{"content":"hi"}}]}"#).is_none());
    }
}
