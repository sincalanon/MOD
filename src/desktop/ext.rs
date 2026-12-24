//! MOD 1.0 新增功能的 Tauri 命令：模型来源（第三方 API）、知识库、MCP、技能、ComfyUI / WebUI、
//! 远程访问网关、Telegram 遥控、格式转换与量化、操作电脑、模型目录、开机自启、显卡状态、对话备份。
//! 业务逻辑都在 `mod_core` 库里（有单元测试），这里只做参数校验、状态管理和事件转发。

use mod_core::{api_server, catalog, comfy, computer, convert, extras, kb, mcp, openai, skills};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

const EMBED_PORT: u16 = 8667;

#[derive(Default)]
pub struct ExtState {
    mcp: Mutex<mcp::Manager>,
    gateway: Mutex<Option<api_server::Gateway>>,
    embed: Mutex<Option<(Child, String)>>,
    convert_cancel: Mutex<Option<Arc<AtomicBool>>>,
    comfy_cancel: Arc<AtomicBool>,
    stream_cancel: Mutex<HashSet<String>>,
}

impl ExtState {
    pub fn shutdown(&self) {
        if let Ok(mut m) = self.mcp.lock() { m.stop_all(); }
        if let Ok(mut g) = self.gateway.lock() { if let Some(mut g) = g.take() { g.stop(); } }
        if let Ok(mut e) = self.embed.lock() { if let Some((mut c, _)) = e.take() { let _ = c.kill(); let _ = c.wait(); } }
        if let Ok(c) = self.convert_cancel.lock() { if let Some(c) = c.as_ref() { c.store(true, Ordering::SeqCst); } }
    }
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| format!("无法确定应用数据目录：{e}"))?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("后台任务失败：{e}"))?
}

// ------------------------------------------------------------------ 扩展设置（第三方 API、知识库嵌入、网关、ComfyUI）

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub model: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KbSettings {
    /// none / local（本机嵌入模型）/ api（第三方 API 的嵌入接口）
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub embed_model_path: String,
    #[serde(default)]
    pub api_provider: String,
    #[serde(default)]
    pub api_model: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtSettings {
    #[serde(default)]
    pub providers: Vec<ApiProvider>,
    /// 对话用哪个来源："local" 或某个 provider 的 id
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub kb: KbSettings,
    #[serde(default)]
    pub gateway: Option<api_server::GatewayConfig>,
    #[serde(default)]
    pub comfy: comfy::ComfyState,
    #[serde(default)]
    pub close_to_tray: bool,
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> { Ok(data_dir(app)?.join("mod-ext.json")) }

pub fn load_ext(app: &AppHandle) -> ExtSettings {
    settings_path(app).ok().and_then(|p| fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_ext(app: &AppHandle, s: &ExtSettings) -> Result<(), String> {
    let path = settings_path(app)?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()).map_err(|e| format!("保存设置失败：{e}"))?;
    fs::rename(tmp, path).map_err(|e| format!("保存设置失败：{e}"))
}

fn local_endpoint(app: &AppHandle) -> Result<openai::Endpoint, String> {
    let settings = super::desktop_backend::load_settings(app)?;
    let status = super::runtime_status_sync(app, settings.api_port)?;
    if !status.running { return Err("本地模型还没有启动；请先到「运行」页启动一个模型，或在模型来源里选择 API".to_string()); }
    Ok(openai::Endpoint::local(&status.bind_host, settings.api_port))
}

/// 解析对话来源：local 或某个第三方 API。
fn endpoint_for(app: &AppHandle, source: &str) -> Result<openai::Endpoint, String> {
    if source.is_empty() || source == "local" { return local_endpoint(app); }
    let ext = load_ext(app);
    let p = ext.providers.iter().find(|p| p.id == source).ok_or("找不到这个 API 来源")?;
    let model = if p.model.is_empty() { p.models.first().cloned().unwrap_or_default() } else { p.model.clone() };
    if model.is_empty() { return Err(format!("API「{}」还没有选择模型", p.name)); }
    Ok(openai::Endpoint { base_url: p.base_url.clone(), api_key: p.api_key.clone(), model })
}

#[tauri::command]
pub fn ext_settings(app: AppHandle) -> ExtSettings { load_ext(&app) }

#[tauri::command]
pub fn api_save(app: AppHandle, providers: Vec<ApiProvider>, source: String) -> Result<(), String> {
    for p in &providers {
        if p.name.trim().is_empty() || p.id.trim().is_empty() { return Err("API 名称不能为空".to_string()); }
        openai::Endpoint { base_url: p.base_url.clone(), api_key: p.api_key.clone(), model: p.model.clone() }.validate()?;
    }
    if source != "local" && !source.is_empty() && !providers.iter().any(|p| p.id == source) { return Err("所选来源不存在".to_string()); }
    let mut ext = load_ext(&app);
    ext.providers = providers;
    ext.source = source;
    save_ext(&app, &ext)
}

#[tauri::command]
pub async fn api_models(base_url: String, api_key: String) -> Result<Vec<String>, String> {
    blocking(move || openai::list_models(&openai::Endpoint { base_url, api_key, model: String::new() })).await
}

/// 用一条很短的消息测试第三方 API（地址、Key、模型名），把错误原样告诉用户。
#[tauri::command]
pub async fn api_test(base_url: String, api_key: String, model: String) -> Result<String, String> {
    if model.trim().is_empty() { return Err("请先填写模型名".to_string()); }
    blocking(move || {
        let endpoint = openai::Endpoint { base_url, api_key, model };
        let messages = json!([{ "role": "user", "content": "请只回复：OK" }]);
        let reply = openai::chat(&endpoint, &messages, None, Some(0.0))?;
        let text = reply["content"].as_str().unwrap_or_default().trim().to_string();
        if text.is_empty() && reply["reasoning_content"].as_str().unwrap_or_default().is_empty() { return Err("API 返回了空回答".to_string()); }
        Ok(if text.is_empty() { "（模型只返回了思考过程）".to_string() } else { text })
    }).await
}

fn validate_messages(messages: &Value) -> Result<(), String> {
    let list = messages.as_array().ok_or("messages 需要是数组")?;
    if list.is_empty() || list.len() > 400 { return Err("对话消息数量无效".to_string()); }
    if messages.to_string().len() > 40 * 1024 * 1024 { return Err("对话内容超过 40 MB（图片太多或太大）".to_string()); }
    for m in list {
        if !matches!(m["role"].as_str(), Some("system" | "user" | "assistant" | "tool")) { return Err("消息角色无效".to_string()); }
    }
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StreamChunk { request_id: String, delta: String, reasoning: String, done: bool }

/// 流式对话（本地或第三方 API），增量通过 `chat-stream` 事件发回（与本地聊天相同格式，多一个 reasoning）。
#[tauri::command]
pub async fn llm_stream(app: AppHandle, state: State<'_, Arc<ExtState>>, request_id: String, source: String, messages: Value, temperature: Option<f32>) -> Result<String, String> {
    if request_id.is_empty() || request_id.len() > 128 || !request_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) { return Err("请求 ID 无效".to_string()); }
    validate_messages(&messages)?;
    let state = state.inner().clone();
    state.stream_cancel.lock().unwrap().remove(&request_id);
    blocking(move || {
        let endpoint = endpoint_for(&app, &source)?;
        let (app2, id2, id3, st2) = (app.clone(), request_id.clone(), request_id.clone(), state.clone());
        let text = openai::stream_chat(&endpoint, &messages, temperature, |d| {
            let _ = app2.emit("chat-stream", StreamChunk { request_id: id2.clone(), delta: d.content.clone(), reasoning: d.reasoning.clone(), done: false });
        }, move || st2.stream_cancel.lock().map(|s| s.contains(&id3)).unwrap_or(false))?;
        let _ = app.emit("chat-stream", StreamChunk { request_id: request_id.clone(), delta: String::new(), reasoning: String::new(), done: true });
        state.stream_cancel.lock().unwrap().remove(&request_id);
        Ok(text)
    }).await
}

#[tauri::command]
pub fn llm_abort(state: State<'_, Arc<ExtState>>, request_id: String) { state.stream_cancel.lock().unwrap().insert(request_id); }

/// 非流式对话，可带工具（OpenAI tools），返回 assistant message（可能含 tool_calls）。
#[tauri::command]
pub async fn llm_chat(app: AppHandle, source: String, messages: Value, tools: Option<Value>, temperature: Option<f32>) -> Result<Value, String> {
    validate_messages(&messages)?;
    blocking(move || { let endpoint = endpoint_for(&app, &source)?; openai::chat(&endpoint, &messages, tools.as_ref(), temperature) }).await
}

// ------------------------------------------------------------------ 知识库

fn kb_store(app: &AppHandle) -> Result<kb::KbStore, String> { Ok(kb::KbStore::new(data_dir(app)?.join("kb"))) }

/// 当前可用的嵌入端点：本机嵌入服务（已启动）或第三方 API。
fn embed_endpoint(app: &AppHandle) -> Option<openai::Endpoint> {
    let ext = load_ext(app);
    match ext.kb.mode.as_str() {
        "local" => {
            let state = app.state::<Arc<ExtState>>();
            let running = state.embed.lock().ok().map(|mut e| e.as_mut().map(|(c, _)| c.try_wait().ok().flatten().is_none()).unwrap_or(false)).unwrap_or(false);
            running.then(|| openai::Endpoint { base_url: format!("http://127.0.0.1:{EMBED_PORT}/v1"), api_key: String::new(), model: "embedding".into() })
        }
        "api" => ext.providers.iter().find(|p| p.id == ext.kb.api_provider).map(|p| openai::Endpoint { base_url: p.base_url.clone(), api_key: p.api_key.clone(), model: ext.kb.api_model.clone() }),
        _ => None,
    }
}

#[tauri::command]
pub async fn kb_list(app: AppHandle) -> Result<Vec<kb::KnowledgeBase>, String> { blocking(move || kb_store(&app)?.list()).await }

#[tauri::command]
pub async fn kb_create(app: AppHandle, name: String) -> Result<kb::KnowledgeBase, String> { blocking(move || kb_store(&app)?.create(&name)).await }

#[tauri::command]
pub async fn kb_rename(app: AppHandle, id: String, name: String) -> Result<(), String> { blocking(move || kb_store(&app)?.rename(&id, &name)).await }

#[tauri::command]
pub async fn kb_delete(app: AppHandle, id: String) -> Result<(), String> { blocking(move || kb_store(&app)?.delete(&id)).await }

#[tauri::command]
pub async fn kb_remove_file(app: AppHandle, id: String, file_id: String) -> Result<(), String> { blocking(move || kb_store(&app)?.remove_file(&id, &file_id)).await }

fn add_with_embedding(app: &AppHandle, id: &str, paths: Vec<PathBuf>) -> Result<kb::AddReport, String> {
    let store = kb_store(app)?;
    let endpoint = embed_endpoint(app);
    let embed_fn = endpoint.map(|e| move |inputs: &[String]| openai::embeddings(&e, inputs));
    match &embed_fn { Some(f) => store.add_paths(id, &paths, Some(f)), None => store.add_paths(id, &paths, None) }
}

#[tauri::command]
pub async fn kb_add(app: AppHandle, id: String, paths: Vec<String>) -> Result<kb::AddReport, String> {
    blocking(move || add_with_embedding(&app, &id, paths.into_iter().map(PathBuf::from).collect())).await
}

/// 弹出系统对话框选文件（folder=true 时选文件夹）再导入。
#[tauri::command]
pub async fn kb_pick(app: AppHandle, id: String, folder: bool) -> Result<Option<kb::AddReport>, String> {
    blocking(move || {
        let paths: Vec<PathBuf> = if folder {
            app.dialog().file().blocking_pick_folder().and_then(|p| p.into_path().ok()).into_iter().collect()
        } else {
            app.dialog().file().add_filter("文档", &["pdf", "docx", "pptx", "xlsx", "txt", "md", "csv", "json", "html", "htm", "rtf", "py", "js", "ts", "rs", "java", "go", "c", "cpp", "h", "cs"]).blocking_pick_files().unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).collect()
        };
        if paths.is_empty() { return Ok(None); }
        add_with_embedding(&app, &id, paths).map(Some)
    }).await
}

#[tauri::command]
pub async fn kb_refresh(app: AppHandle, id: String) -> Result<kb::AddReport, String> {
    blocking(move || {
        let store = kb_store(&app)?;
        let endpoint = embed_endpoint(&app);
        let embed_fn = endpoint.map(|e| move |inputs: &[String]| openai::embeddings(&e, inputs));
        match &embed_fn { Some(f) => store.refresh(&id, Some(f)), None => store.refresh(&id, None) }
    }).await
}

#[tauri::command]
pub async fn kb_search(app: AppHandle, ids: Vec<String>, query: String, k: Option<usize>) -> Result<Vec<kb::KbHit>, String> {
    blocking(move || {
        let qv = embed_endpoint(&app).and_then(|e| openai::embeddings(&e, std::slice::from_ref(&query)).ok()).and_then(|mut v| v.pop());
        kb_store(&app)?.search(&ids, &query, k.unwrap_or(6), qv.as_deref())
    }).await
}

#[tauri::command]
pub fn kb_settings_save(app: AppHandle, settings: KbSettings) -> Result<(), String> {
    if !matches!(settings.mode.as_str(), "" | "none" | "local" | "api") { return Err("嵌入方式无效".to_string()); }
    let mut ext = load_ext(&app);
    ext.kb = settings;
    save_ext(&app, &ext)
}

#[tauri::command]
pub fn kb_pick_embed_model(app: AppHandle) -> Option<String> {
    app.dialog().file().add_filter("GGUF 嵌入模型", &["gguf"]).blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedStatus { running: bool, model: String, mode: String }

#[tauri::command]
pub fn kb_embed_status(app: AppHandle, state: State<'_, Arc<ExtState>>) -> EmbedStatus {
    let mut guard = state.embed.lock().unwrap();
    let mut running = false;
    let mut model = String::new();
    if let Some((child, m)) = guard.as_mut() {
        if child.try_wait().ok().flatten().is_none() { running = true; model = m.clone(); }
    }
    if !running { *guard = None; }
    EmbedStatus { running, model, mode: load_ext(&app).kb.mode }
}

/// 用对话引擎的 llama-server 以嵌入模式启动选中的嵌入模型（127.0.0.1:8667）。
#[tauri::command]
pub async fn kb_embed_start(app: AppHandle, state: State<'_, Arc<ExtState>>) -> Result<(), String> {
    let state = state.inner().clone();
    blocking(move || {
        let ext = load_ext(&app);
        let model = PathBuf::from(&ext.kb.embed_model_path);
        if !model.is_file() { return Err("请先选择一个 GGUF 嵌入模型（例如 Qwen3-Embedding-0.6B）".to_string()); }
        let settings = super::desktop_backend::load_settings(&app)?;
        let statuses = super::engine_manager::desktop_statuses().map_err(|e| e.to_string())?;
        let exe = super::locate_llama_server(&statuses, settings.llama_server_path.as_deref(), &settings.chat_engine_variant)?;
        let caps = mod_core::run_config::probe_capabilities(&exe)?;
        let flag = if caps.options.iter().any(|o| o == "--embeddings") { "--embeddings" } else { "--embedding" };
        let mut guard = state.embed.lock().unwrap();
        if let Some((mut c, _)) = guard.take() { let _ = c.kill(); let _ = c.wait(); }
        let mut cmd = Command::new(&exe);
        cmd.args(["-m"]).arg(&model).args([flag, "--host", "127.0.0.1", "--port", &EMBED_PORT.to_string(), "-c", "8192", "-ub", "8192", "-b", "8192"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
        let child = cmd.spawn().map_err(|e| format!("启动嵌入服务失败：{e}"))?;
        *guard = Some((child, model.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
        drop(guard);
        let client = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().map_err(|e| e.to_string())?;
        for _ in 0..240 {
            std::thread::sleep(Duration::from_millis(500));
            if let Ok(r) = client.get(format!("http://127.0.0.1:{EMBED_PORT}/health")).send() { if r.status().is_success() { return Ok(()); } }
            let mut g = state.embed.lock().unwrap();
            if let Some((c, _)) = g.as_mut() { if let Ok(Some(status)) = c.try_wait() { *g = None; return Err(format!("嵌入服务启动后退出（{status}）；请确认选的是嵌入模型")); } }
        }
        Err("嵌入服务 2 分钟内没有就绪".to_string())
    }).await
}

#[tauri::command]
pub fn kb_embed_stop(state: State<'_, Arc<ExtState>>) {
    if let Some((mut c, _)) = state.embed.lock().unwrap().take() { let _ = c.kill(); let _ = c.wait(); }
}

// ------------------------------------------------------------------ MCP

fn mcp_path(app: &AppHandle) -> Result<PathBuf, String> { Ok(data_dir(app)?.join("mcp.json")) }

fn load_mcp(app: &AppHandle) -> mcp::McpConfig {
    mcp_path(app).ok().and_then(|p| fs::read_to_string(p).ok()).and_then(|t| mcp::McpConfig::parse(&t).ok()).unwrap_or_default()
}

#[tauri::command]
pub fn mcp_config(app: AppHandle) -> String {
    let cfg = load_mcp(&app);
    serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| "{\"mcpServers\":{}}".into())
}

#[tauri::command]
pub async fn mcp_save_config(app: AppHandle, state: State<'_, Arc<ExtState>>, text: String) -> Result<Vec<mcp::ServerStatus>, String> {
    let cfg = mcp::McpConfig::parse(&text)?;
    fs::write(mcp_path(&app)?, serde_json::to_string_pretty(&cfg).unwrap_or_default()).map_err(|e| format!("保存 MCP 配置失败：{e}"))?;
    let state = state.inner().clone();
    blocking(move || { let mut m = state.mcp.lock().unwrap(); m.restart(&cfg); Ok(m.status(&cfg)) }).await
}

#[tauri::command]
pub async fn mcp_restart(app: AppHandle, state: State<'_, Arc<ExtState>>) -> Result<Vec<mcp::ServerStatus>, String> {
    let state = state.inner().clone();
    blocking(move || { let cfg = load_mcp(&app); let mut m = state.mcp.lock().unwrap(); m.restart(&cfg); Ok(m.status(&cfg)) }).await
}

#[tauri::command]
pub fn mcp_status(app: AppHandle, state: State<'_, Arc<ExtState>>) -> Vec<mcp::ServerStatus> {
    let cfg = load_mcp(&app);
    state.mcp.lock().map(|m| m.status(&cfg)).unwrap_or_default()
}

/// 当前已连接服务的工具（OpenAI function 格式）。
#[tauri::command]
pub fn mcp_tools(state: State<'_, Arc<ExtState>>) -> Vec<Value> {
    state.mcp.lock().map(|m| mcp::openai_tools(&m.tools())).unwrap_or_default()
}

#[tauri::command]
pub async fn mcp_call(state: State<'_, Arc<ExtState>>, name: String, arguments: Value) -> Result<String, String> {
    let (session, tool) = {
        let m = state.mcp.lock().map_err(|_| "MCP 不可用".to_string())?;
        let (server, tool) = m.resolve(&name).ok_or_else(|| format!("没有这个 MCP 工具：{name}"))?;
        (m.session(&server).ok_or("MCP 服务已断开")?, tool)
    };
    blocking(move || mcp::call(session, &tool, arguments).map(|r| mcp::result_text(&r))).await
}

// ------------------------------------------------------------------ 技能

fn skill_store(app: &AppHandle) -> Result<skills::SkillStore, String> { Ok(skills::SkillStore::new(data_dir(app)?.join("skills"))) }

#[tauri::command]
pub fn skills_list(app: AppHandle) -> Result<Vec<skills::Skill>, String> { skill_store(&app)?.list() }

#[tauri::command]
pub fn skills_dir(app: AppHandle) -> Result<String, String> {
    let s = skill_store(&app)?;
    fs::create_dir_all(s.dir()).map_err(|e| e.to_string())?;
    Ok(s.dir().display().to_string())
}

#[tauri::command]
pub fn skills_set_enabled(app: AppHandle, id: String, enabled: bool) -> Result<(), String> { skill_store(&app)?.set_enabled(&id, enabled) }

#[tauri::command]
pub fn skills_delete(app: AppHandle, id: String) -> Result<(), String> { skill_store(&app)?.delete(&id) }

#[tauri::command]
pub async fn skills_import_pick(app: AppHandle, zip: bool) -> Result<Vec<String>, String> {
    blocking(move || {
        let store = skill_store(&app)?;
        if zip {
            match app.dialog().file().add_filter("技能压缩包", &["zip"]).blocking_pick_file().and_then(|p| p.into_path().ok()) {
                Some(p) => store.import_zip(&p, &p.display().to_string()),
                None => Ok(Vec::new()),
            }
        } else {
            match app.dialog().file().blocking_pick_folder().and_then(|p| p.into_path().ok()) {
                Some(p) => store.import_dir(&p, &p.display().to_string()),
                None => Ok(Vec::new()),
            }
        }
    }).await
}

#[tauri::command]
pub async fn skills_import_url(app: AppHandle, url: String) -> Result<Vec<String>, String> { blocking(move || skill_store(&app)?.import_url(&url)).await }

#[tauri::command]
pub fn skill_read(app: AppHandle, name: String) -> Result<String, String> { skill_store(&app)?.read(&name).map(|(_, body)| body) }

#[tauri::command]
pub fn skill_read_file(app: AppHandle, name: String, path: String) -> Result<String, String> { skill_store(&app)?.read_file(&name, &path) }

#[tauri::command]
pub fn skills_prompt(app: AppHandle) -> Result<String, String> { Ok(skills::prompt_listing(&skill_store(&app)?.list()?)) }

// ------------------------------------------------------------------ ComfyUI / WebUI

#[tauri::command]
pub fn comfy_state(app: AppHandle) -> comfy::ComfyState { load_ext(&app).comfy }

#[tauri::command]
pub async fn comfy_test(url: String) -> Result<Value, String> { blocking(move || comfy::comfy_test(&url)).await }

#[tauri::command]
pub fn comfy_save_url(app: AppHandle, url: String) -> Result<(), String> {
    let url = if url.trim().is_empty() { String::new() } else { comfy::normalize_url(&url)? };
    let mut ext = load_ext(&app);
    ext.comfy.url = url;
    save_ext(&app, &ext)
}

/// 导入工作流：`text` 为空时弹出文件选择框。
#[tauri::command]
pub fn comfy_import(app: AppHandle, name: String, text: Option<String>) -> Result<Option<comfy::Workflow>, String> {
    let (text, fallback) = match text.filter(|t| !t.trim().is_empty()) {
        Some(t) => (t, "工作流".to_string()),
        None => match app.dialog().file().add_filter("ComfyUI API 工作流", &["json"]).blocking_pick_file().and_then(|p| p.into_path().ok()) {
            Some(p) => (fs::read_to_string(&p).map_err(|e| e.to_string())?, p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()),
            None => return Ok(None),
        },
    };
    let graph: Value = serde_json::from_str(&text).map_err(|e| format!("工作流不是有效的 JSON：{e}"))?;
    let fields = comfy::analyze(&graph)?;
    let kind = comfy::guess_kind(&graph, &fields);
    let mut id = [0u8; 6];
    let _ = getrandom::getrandom(&mut id);
    let wf = comfy::Workflow { id: id.iter().map(|b| format!("{b:02x}")).collect(), name: if name.trim().is_empty() { fallback } else { name.trim().chars().take(60).collect() }, kind, graph, fields };
    let mut ext = load_ext(&app);
    ext.comfy.workflows.push(wf.clone());
    save_ext(&app, &ext)?;
    Ok(Some(wf))
}

#[tauri::command]
pub fn comfy_remove(app: AppHandle, id: String) -> Result<(), String> {
    let mut ext = load_ext(&app);
    ext.comfy.workflows.retain(|w| w.id != id);
    save_ext(&app, &ext)
}

#[tauri::command]
pub fn comfy_set_kind(app: AppHandle, id: String, kind: String) -> Result<(), String> {
    if !matches!(kind.as_str(), "image" | "video" | "lipsync") { return Err("种类无效".to_string()); }
    let mut ext = load_ext(&app);
    let wf = ext.comfy.workflows.iter_mut().find(|w| w.id == id).ok_or("找不到工作流")?;
    wf.kind = kind;
    save_ext(&app, &ext)
}

fn out_dir_for(app: &AppHandle, kind: &str) -> Result<PathBuf, String> {
    super::desktop_backend::creations_directory(app, if kind == "image" { "image" } else { "video" })
}

#[tauri::command]
pub async fn comfy_generate(app: AppHandle, state: State<'_, Arc<ExtState>>, workflow_id: String, input: comfy::GenerateInput) -> Result<Vec<String>, String> {
    let state = state.inner().clone();
    state.comfy_cancel.store(false, Ordering::SeqCst);
    blocking(move || {
        let ext = load_ext(&app);
        if ext.comfy.url.is_empty() { return Err("请先在设置里填写 ComfyUI 地址".to_string()); }
        let wf = ext.comfy.workflows.iter().find(|w| w.id == workflow_id).ok_or("找不到工作流")?.clone();
        let out = out_dir_for(&app, &wf.kind)?;
        let cancel = state.comfy_cancel.clone();
        let app2 = app.clone();
        let files = comfy::comfy_generate(&ext.comfy.url, &wf, &input, &out, &move || cancel.load(Ordering::SeqCst), &move |s| { let _ = app2.emit("comfy-progress", s.to_string()); })?;
        Ok(files.into_iter().map(|p| p.display().to_string()).collect())
    }).await
}

#[tauri::command]
pub fn comfy_cancel(state: State<'_, Arc<ExtState>>) { state.comfy_cancel.store(true, Ordering::SeqCst); }

#[tauri::command]
pub async fn webui_test(cfg: comfy::WebUiConfig) -> Result<Vec<String>, String> { blocking(move || comfy::webui_models(&cfg)).await }

#[tauri::command]
pub fn webui_save(app: AppHandle, cfg: comfy::WebUiConfig) -> Result<(), String> {
    if !cfg.url.trim().is_empty() { comfy::normalize_url(&cfg.url)?; }
    let mut ext = load_ext(&app);
    ext.comfy.webui = cfg;
    save_ext(&app, &ext)
}

#[tauri::command]
pub async fn webui_generate(app: AppHandle, input: comfy::GenerateInput, strength: Option<f32>) -> Result<Vec<String>, String> {
    blocking(move || {
        let ext = load_ext(&app);
        if ext.comfy.webui.url.is_empty() { return Err("请先在设置里填写 WebUI 地址".to_string()); }
        let out = out_dir_for(&app, "image")?;
        comfy::webui_generate(&ext.comfy.webui, &input, strength.unwrap_or(0.6), &out).map(|v| v.into_iter().map(|p| p.display().to_string()).collect())
    }).await
}

// ------------------------------------------------------------------ 远程访问网关

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayStatus { config: api_server::GatewayConfig, running: bool, addresses: Vec<String>, requests: u64, error: Option<String> }

fn gateway_upstream(app: &AppHandle) -> api_server::Upstream {
    let app = app.clone();
    Arc::new(move || {
        let ext = load_ext(&app);
        endpoint_for(&app, if ext.source.is_empty() { "local" } else { &ext.source }).ok().map(|e| (e.base_url, e.api_key))
    })
}

fn gateway_status(app: &AppHandle, state: &ExtState, error: Option<String>) -> GatewayStatus {
    let config = load_ext(app).gateway.unwrap_or_default();
    let g = state.gateway.lock().unwrap();
    GatewayStatus {
        running: g.is_some(),
        requests: g.as_ref().map(|g| g.requests.load(Ordering::Relaxed)).unwrap_or(0),
        addresses: api_server::lan_addresses(),
        config,
        error,
    }
}

#[tauri::command]
pub fn gateway_get(app: AppHandle, state: State<'_, Arc<ExtState>>) -> GatewayStatus { gateway_status(&app, &state, None) }

#[tauri::command]
pub fn gateway_save(app: AppHandle, state: State<'_, Arc<ExtState>>, config: api_server::GatewayConfig) -> Result<GatewayStatus, String> {
    config.validate()?;
    let mut ext = load_ext(&app);
    ext.gateway = Some(config.clone());
    save_ext(&app, &ext)?;
    let mut error = None;
    {
        let mut g = state.gateway.lock().unwrap();
        if let Some(mut old) = g.take() { old.stop(); }
        if config.enabled {
            match api_server::Gateway::start(&config, gateway_upstream(&app)) { Ok(gw) => *g = Some(gw), Err(e) => error = Some(e) }
        }
    }
    Ok(gateway_status(&app, &state, error))
}

#[tauri::command]
pub fn gateway_new_token() -> String { api_server::new_token() }

/// 启动时按保存的设置恢复网关和 MCP。
pub fn restore_on_startup(app: &AppHandle) {
    let state = app.state::<Arc<ExtState>>().inner().clone();
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(cfg) = load_ext(&app).gateway.filter(|c| c.enabled) {
            if let Ok(gw) = api_server::Gateway::start(&cfg, gateway_upstream(&app)) { *state.gateway.lock().unwrap() = Some(gw); }
        }
        let cfg = load_mcp(&app);
        if !cfg.servers.is_empty() { state.mcp.lock().unwrap().restart(&cfg); }
    });
}

// ------------------------------------------------------------------ Telegram 手机遥控

#[tauri::command]
pub async fn tg_updates(token: String, api: Option<String>, offset: i64, wait: u64) -> Result<Vec<extras::TgMessage>, String> {
    blocking(move || extras::tg_updates(&token, api.as_deref().unwrap_or(""), offset, wait)).await
}

#[tauri::command]
pub async fn tg_send(token: String, api: Option<String>, chat_id: i64, text: String) -> Result<(), String> {
    blocking(move || extras::tg_send(&token, api.as_deref().unwrap_or(""), chat_id, &text)).await
}

// ------------------------------------------------------------------ 转换与量化

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertStatus { python: Option<convert::PythonInfo>, quantize: Option<String>, busy: bool, quant_types: Vec<&'static str>, convert_types: Vec<&'static str> }

fn chat_engine_dir() -> Option<PathBuf> {
    let statuses = super::engine_manager::desktop_statuses().ok()?;
    statuses.iter().find(|s| s.engine == "llama.cpp").map(|s| PathBuf::from(&s.install_path))
}

#[tauri::command]
pub async fn convert_status(state: State<'_, Arc<ExtState>>) -> Result<ConvertStatus, String> {
    let busy = state.convert_cancel.lock().unwrap().is_some();
    blocking(move || Ok(ConvertStatus {
        python: convert::find_python(),
        quantize: chat_engine_dir().and_then(|d| convert::find_quantize(&d)).map(|p| p.display().to_string()),
        busy,
        quant_types: convert::QUANT_TYPES.to_vec(),
        convert_types: convert::CONVERT_TYPES.to_vec(),
    })).await
}

fn run_job(app: AppHandle, state: Arc<ExtState>, job: impl FnOnce(Arc<dyn Fn(&str) + Send + Sync>, Arc<AtomicBool>) -> Result<String, String> + Send + 'static) -> Result<(), String> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state.convert_cancel.lock().unwrap();
        if slot.is_some() { return Err("已经有一个转换 / 量化任务在进行".to_string()); }
        *slot = Some(cancel.clone());
    }
    std::thread::spawn(move || {
        let app2 = app.clone();
        let log: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |line: &str| { let _ = app2.emit("convert-log", line.to_string()); });
        let result = job(log, cancel);
        *state.convert_cancel.lock().unwrap() = None;
        let _ = app.emit("convert-done", match result { Ok(path) => json!({"ok": true, "path": path}), Err(e) => json!({"ok": false, "error": e}) });
    });
    Ok(())
}

#[tauri::command]
pub fn quantize_start(app: AppHandle, state: State<'_, Arc<ExtState>>, input: String, kind: String, output: Option<String>) -> Result<String, String> {
    let exe = chat_engine_dir().and_then(|d| convert::find_quantize(&d)).ok_or("没找到 llama-quantize：请先在概览页安装对话引擎")?;
    let input = PathBuf::from(input);
    let output = output.filter(|o| !o.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| convert::suggest_output(&input, &kind));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let args = convert::quantize_args(&input, &output, &kind, threads)?;
    let out_str = output.display().to_string();
    let ret = out_str.clone();
    run_job(app, state.inner().clone(), move |log, cancel| {
        log(&format!("开始量化为 {kind} …"));
        convert::run_logged(&exe.display().to_string(), &args, &[], log, cancel).map(|_| out_str)
    })?;
    Ok(ret)
}

#[tauri::command]
pub fn convert_start(app: AppHandle, state: State<'_, Arc<ExtState>>, model_dir: String, outtype: String, outfile: Option<String>, install_deps: bool) -> Result<String, String> {
    let python = convert::find_python().ok_or("没有找到 Python 3：请先安装 Python 3.10+（python.org），安装时勾选 Add to PATH")?;
    let dir = PathBuf::from(&model_dir);
    convert::check_hf_dir(&dir)?;
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "model".into());
    let outfile = outfile.filter(|o| !o.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| dir.parent().unwrap_or(&dir).join(format!("{name}-{}.gguf", outtype.to_uppercase())));
    let tools = data_dir(&app)?.join("tools");
    let tag = super::engine_manager::desktop_statuses().ok().and_then(|s| s.into_iter().find(|s| s.engine == "llama.cpp")).and_then(|s| s.installed_versions.last().map(|v| v.directory.clone())).map(|d| d.split(['-', '_']).find(|p| p.starts_with('b') && p[1..].chars().all(|c| c.is_ascii_digit())).unwrap_or("master").to_string()).unwrap_or_else(|| "master".to_string());
    let out_str = outfile.display().to_string();
    let ret = out_str.clone();
    run_job(app, state.inner().clone(), move |log, cancel| {
        let l2 = log.clone();
        let script = convert::prepare_converter(&tools, &tag, &move |s| l2(s))?;
        let conv_dir = script.parent().unwrap().to_path_buf();
        if install_deps {
            log("安装转换依赖（numpy、torch CPU 版、transformers 等，首次约 1–2 GB）…");
            let mut args = python.args.clone();
            args.extend(convert::pip_args(&conv_dir));
            convert::run_logged(&python.command, &args, &[], log.clone(), cancel.clone())?;
        }
        let mut args = python.args.clone();
        args.extend(convert::convert_args(&script, &dir, &outfile, &outtype)?);
        let gguf_py = conv_dir.join("gguf-py").display().to_string();
        log("开始转换为 GGUF …");
        convert::run_logged(&python.command, &args, &[("PYTHONPATH".into(), gguf_py)], log, cancel).map(|_| out_str)
    })?;
    Ok(ret)
}

#[tauri::command]
pub fn convert_cancel(state: State<'_, Arc<ExtState>>) {
    if let Some(c) = state.convert_cancel.lock().unwrap().as_ref() { c.store(true, Ordering::SeqCst); }
}

#[tauri::command]
pub fn pick_path(app: AppHandle, folder: bool, filters: Option<Vec<String>>) -> Option<String> {
    if folder {
        app.dialog().file().blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
    } else {
        let mut d = app.dialog().file();
        if let Some(f) = filters.filter(|f| !f.is_empty()) { let exts: Vec<&str> = f.iter().map(String::as_str).collect(); d = d.add_filter("文件", &exts); }
        d.blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
    }
}

#[tauri::command]
pub fn pick_paths(app: AppHandle, filters: Option<Vec<String>>) -> Vec<String> {
    let mut d = app.dialog().file();
    if let Some(f) = filters.filter(|f| !f.is_empty()) { let exts: Vec<&str> = f.iter().map(String::as_str).collect(); d = d.add_filter("文件", &exts); }
    d.blocking_pick_files().unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.display().to_string()).collect()
}

/// 读图片为 data URL（对话里发图给视觉模型、预览参考图）；上限 20 MB。
#[tauri::command]
pub fn read_image_data_url(path: String) -> Result<String, String> {
    use base64::Engine as _;
    let p = Path::new(&path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mime = match ext.as_str() { "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "webp" => "image/webp", "gif" => "image/gif", "bmp" => "image/bmp", _ => return Err("只支持 PNG / JPG / WEBP / GIF / BMP 图片".to_string()) };
    let meta = fs::metadata(p).map_err(|e| e.to_string())?;
    if meta.len() > 20 * 1024 * 1024 { return Err("图片超过 20 MB".to_string()); }
    let bytes = fs::read(p).map_err(|e| e.to_string())?;
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// 读本机视频 / 音频为 data URL 用于预览（上限 200 MB）。
#[tauri::command]
pub fn read_media_data_url(path: String) -> Result<String, String> {
    use base64::Engine as _;
    let p = Path::new(&path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mime = match ext.as_str() { "mp4" => "video/mp4", "webm" => "video/webm", "gif" => "image/gif", "webp" => "image/webp", "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "wav" => "audio/wav", "mp3" => "audio/mpeg", "avi" => "video/x-msvideo", _ => return Err("不支持预览这种文件".to_string()) };
    let meta = fs::metadata(p).map_err(|e| e.to_string())?;
    if meta.len() > 200 * 1024 * 1024 { return Err("文件超过 200 MB，无法在应用内预览".to_string()); }
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(fs::read(p).map_err(|e| e.to_string())?)))
}

/// 用系统默认程序打开文件 / 文件夹。
#[tauri::command]
pub fn open_path(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.exists() { return Err("文件不存在".to_string()); }
    #[cfg(windows)]
    let mut cmd = { let mut c = Command::new("explorer"); c.arg(p); c };
    #[cfg(not(windows))]
    let mut cmd = { let mut c = Command::new("xdg-open"); c.arg(p); c };
    cmd.spawn().map(|_| ()).map_err(|e| format!("打开失败：{e}"))
}

/// 另存为文本文件（导出对话等）。
#[tauri::command]
pub fn save_text_file(app: AppHandle, name: String, content: String) -> Result<Option<String>, String> {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    match app.dialog().file().set_file_name(&safe).blocking_save_file().and_then(|p| p.into_path().ok()) {
        Some(p) => { fs::write(&p, content).map_err(|e| format!("保存失败：{e}"))?; Ok(Some(p.display().to_string())) }
        None => Ok(None),
    }
}

// ------------------------------------------------------------------ 操作电脑

#[tauri::command]
pub async fn computer_screenshot(max_edge: Option<u32>) -> Result<computer::Screenshot, String> {
    blocking(move || computer::screenshot(max_edge.unwrap_or(1280).clamp(640, 1920))).await
}

#[tauri::command]
pub async fn computer_action(action: Value, scale: f64) -> Result<String, String> {
    if !scale.is_finite() || !(0.1..=10.0).contains(&scale) { return Err("坐标比例无效".to_string()); }
    blocking(move || { let a = computer::parse_action(&action, scale)?; computer::perform(&a) }).await
}

#[tauri::command]
pub fn computer_tool(width: u32, height: u32) -> Value { computer::tool_definition(width, height) }

#[tauri::command]
pub fn start_dictation() -> Result<(), String> { computer::start_dictation() }

// ------------------------------------------------------------------ 模型目录、系统

#[tauri::command]
pub fn model_catalog() -> Vec<catalog::CatalogModel> { catalog::catalog() }

#[tauri::command]
pub fn catalog_recommend(mem_gb: f32, tag: Option<String>) -> Vec<catalog::CatalogModel> { catalog::recommend(mem_gb, tag.as_deref()) }

#[tauri::command]
pub fn get_autostart() -> bool { extras::get_autostart() }

#[tauri::command]
pub fn set_autostart(enabled: bool) -> Result<(), String> { extras::set_autostart(enabled) }

#[tauri::command]
pub async fn gpu_stats() -> Result<Vec<extras::GpuStat>, String> { blocking(|| Ok(extras::gpu_stats())).await }

#[tauri::command]
pub fn set_close_to_tray(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut ext = load_ext(&app);
    ext.close_to_tray = enabled;
    save_ext(&app, &ext)
}

#[tauri::command]
pub fn chats_backup(app: AppHandle, json: String, day: String) -> Result<String, String> {
    extras::backup_chats(&data_dir(&app)?.join("backups"), &json, &day, 14).map(|p| p.display().to_string())
}

#[tauri::command]
pub fn chats_backups(app: AppHandle) -> Result<Vec<String>, String> { Ok(extras::list_backups(&data_dir(&app)?.join("backups"))) }

#[tauri::command]
pub fn chats_restore(app: AppHandle, name: String) -> Result<String, String> { extras::read_backup(&data_dir(&app)?.join("backups"), &name) }

#[tauri::command]
pub fn app_quit(app: AppHandle) { app.exit(0); }
