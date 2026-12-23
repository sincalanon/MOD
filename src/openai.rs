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

fn client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .user_agent(concat!("MOD/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("无法初始化 HTTP 客户端：{error}"))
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

fn error_body(response: reqwest::blocking::Response) -> String {
    let status = response.status();
    let body: String = response.text().unwrap_or_default().chars().take(800).collect();
    format!("HTTP {status}：{body}")
}

/// 列出服务端提供的模型（`GET /models`）。
pub fn list_models(endpoint: &Endpoint) -> Result<Vec<String>, String> {
    endpoint.validate()?;
    let response = authorized(client(Duration::from_secs(30))?.get(endpoint.url("models")), endpoint)
        .send()
        .map_err(|error| format!("连接 {} 失败：{error}", endpoint.base_url))?;
    if !response.status().is_success() {
        return Err(error_body(response));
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
        client(Duration::from_secs(30 * 60))?
            .post(endpoint.url("chat/completions"))
            .json(&chat_body(endpoint, messages, tools, temperature, false)),
        endpoint,
    )
    .send()
    .map_err(|error| format!("连接 {} 失败：{error}", endpoint.base_url))?;
    if !response.status().is_success() {
        return Err(error_body(response));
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
        client(Duration::from_secs(30 * 60))?
            .post(endpoint.url("chat/completions"))
            .json(&chat_body(endpoint, messages, None, temperature, true)),
        endpoint,
    )
    .send()
    .map_err(|error| format!("连接 {} 失败：{error}", endpoint.base_url))?;
    if !response.status().is_success() {
        return Err(error_body(response));
    }
    let mut text = String::new();
    let reader = BufReader::new(response);
    for line in reader.lines() {
        if cancelled() {
            break;
        }
        let line = line.map_err(|error| format!("读取流式回答失败：{error}"))?;
        if let Some(delta) = parse_sse_line(line.trim_end()) {
            text.push_str(&delta.content);
            let finished = delta.done;
            on_delta(&delta);
            if finished && delta.content.is_empty() && delta.reasoning.is_empty() {
                // 结束标记；继续读到流关闭即可
            }
        }
    }
    Ok(text)
}

/// 调用 `/embeddings`，返回与输入同序的向量（已做 L2 归一化）。
pub fn embeddings(endpoint: &Endpoint, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
    endpoint.validate()?;
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let response = authorized(
        client(Duration::from_secs(10 * 60))?
            .post(endpoint.url("embeddings"))
            .json(&json!({ "model": if endpoint.model.is_empty() { "embedding" } else { endpoint.model.as_str() }, "input": inputs })),
        endpoint,
    )
    .send()
    .map_err(|error| format!("连接嵌入服务失败：{error}"))?;
    if !response.status().is_success() {
        return Err(error_body(response));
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
}
