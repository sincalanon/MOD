//! 外部画图后端：
//! - ComfyUI：导入「API 格式」工作流，自动找到提示词 / 尺寸 / 步数 / 种子 / 时长 / 图片 / 音频输入，
//!   生成时把表单值填进去，POST /prompt，轮询 /history，再从 /view 下载结果。
//!   对口型（InfiniteTalk 等）、图生视频、首尾帧等 PyTorch 模型都可以通过 ComfyUI 工作流使用。
//! - Stable Diffusion WebUI（AUTOMATIC1111 / Forge）：/sdapi/v1/txt2img、img2img。

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowFields {
    pub positive: Option<(String, String)>,
    pub negative: Option<(String, String)>,
    pub width: Option<(String, String)>,
    pub height: Option<(String, String)>,
    pub steps: Option<(String, String)>,
    pub seed: Option<(String, String)>,
    pub cfg: Option<(String, String)>,
    pub length: Option<(String, String)>,
    pub fps: Option<(String, String)>,
    /// LoadImage 节点（按节点 ID 排序）：第一张 = 参考图/首帧，第二张 = 尾帧
    #[serde(default)]
    pub images: Vec<String>,
    /// LoadAudio 节点：对口型等工作流用
    #[serde(default)]
    pub audios: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub id: String,
    pub name: String,
    /// image / video / lipsync
    pub kind: String,
    pub graph: Value,
    pub fields: WorkflowFields,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ComfyState {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub workflows: Vec<Workflow>,
    /// Stable Diffusion WebUI（A1111 / Forge）
    #[serde(default)]
    pub webui: WebUiConfig,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WebUiConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub model: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateInput {
    pub prompt: String,
    #[serde(default)]
    pub negative: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub steps: Option<u32>,
    pub seed: Option<i64>,
    pub cfg: Option<f32>,
    pub length: Option<u32>,
    pub fps: Option<u32>,
    /// 本机图片路径，按顺序对应 LoadImage 节点
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub audios: Vec<String>,
}

fn node_class(node: &Value) -> &str { node["class_type"].as_str().unwrap_or("") }

fn sorted_ids(graph: &Value) -> Vec<String> {
    let mut ids: Vec<String> = graph.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    ids.sort_by_key(|id| (id.parse::<u64>().unwrap_or(u64::MAX), id.clone()));
    ids
}

/// 一个输入如果是连线 `[node_id, slot]`，返回上游节点 ID。
fn link_source(value: &Value) -> Option<String> {
    let arr = value.as_array()?;
    if arr.len() == 2 && arr[1].is_number() { arr[0].as_str().map(str::to_string).or_else(|| arr[0].as_u64().map(|n| n.to_string())) } else { None }
}

/// 沿连线往上找第一个带文本输入的节点（中间可能隔着 ConditioningCombine 等）。
fn find_text_node(graph: &Value, start: &str, depth: usize) -> Option<(String, String)> {
    if depth > 6 { return None; }
    let node = graph.get(start)?;
    let inputs = node["inputs"].as_object()?;
    for key in ["text", "prompt", "positive_prompt", "text_g", "string", "value"] {
        if inputs.get(key).is_some_and(Value::is_string) { return Some((start.to_string(), key.to_string())); }
    }
    for value in inputs.values() {
        if let Some(src) = link_source(value) {
            if let Some(found) = find_text_node(graph, &src, depth + 1) { return Some(found); }
        }
    }
    None
}

fn first_input(graph: &Value, classes: &[&str], keys: &[&str]) -> Option<(String, String)> {
    for id in sorted_ids(graph) {
        let node = &graph[&id];
        let class = node_class(node);
        if !classes.is_empty() && !classes.iter().any(|c| class.contains(c)) { continue; }
        for key in keys {
            if node["inputs"].get(*key).is_some_and(|v| v.is_number()) { return Some((id.clone(), key.to_string())); }
        }
    }
    None
}

/// 分析工作流，找出可自动填写的输入。
pub fn analyze(graph: &Value) -> Result<WorkflowFields, String> {
    let obj = graph.as_object().ok_or("工作流需要是 ComfyUI 的「API 格式」JSON（菜单 Workflow → Export (API)）")?;
    if obj.is_empty() || obj.values().any(|n| n.get("class_type").is_none()) {
        return Err("这不是 API 格式的工作流：请在 ComfyUI 里用 Export (API) 导出".to_string());
    }
    let mut fields = WorkflowFields::default();
    // 采样器的 positive / negative 输入往上找文本节点
    for id in sorted_ids(graph) {
        let node = &graph[&id];
        let inputs = &node["inputs"];
        if fields.positive.is_none() {
            if let Some(src) = inputs.get("positive").and_then(link_source) { fields.positive = find_text_node(graph, &src, 0); }
        }
        if fields.negative.is_none() {
            if let Some(src) = inputs.get("negative").and_then(link_source) { fields.negative = find_text_node(graph, &src, 0); }
        }
    }
    if fields.positive.is_none() {
        // 没有采样器（如 Flux 用 SamplerCustomAdvanced + guider）：取第一个文本编码节点
        for id in sorted_ids(graph) {
            if node_class(&graph[&id]).contains("TextEncode") {
                if let Some(found) = find_text_node(graph, &id, 0) { fields.positive = Some(found); break; }
            }
        }
    }
    let latent = ["EmptyLatentImage", "EmptySD3LatentImage", "EmptyHunyuanLatentVideo", "EmptyMochiLatentVideo", "EmptyLTXVLatentVideo", "WanImageToVideo", "WanFirstLastFrameToVideo", "Wan22ImageToVideoLatent", "EmptyFlux2LatentImage", "ImageScale", "WanVaceToVideo", "Latent"];
    fields.width = first_input(graph, &latent, &["width"]);
    fields.height = first_input(graph, &latent, &["height"]);
    fields.length = first_input(graph, &latent, &["length", "num_frames", "video_length", "frames"]);
    fields.steps = first_input(graph, &["Sampler", "Scheduler"], &["steps"]);
    fields.seed = first_input(graph, &["Sampler", "Noise", "Seed"], &["seed", "noise_seed"]);
    fields.cfg = first_input(graph, &["Sampler", "Guider", "Guidance"], &["cfg", "guidance"]);
    fields.fps = first_input(graph, &["Video", "Combine", "Save"], &["fps", "frame_rate"]);
    for id in sorted_ids(graph) {
        let class = node_class(&graph[&id]);
        if class == "LoadImage" || class == "LoadImageMask" { fields.images.push(id.clone()); }
        if class.contains("LoadAudio") { fields.audios.push(id.clone()); }
    }
    Ok(fields)
}

/// 推断工作流种类：有音频输入 = 对口型；有视频保存或时长 = 视频；否则画图。
pub fn guess_kind(graph: &Value, fields: &WorkflowFields) -> String {
    if !fields.audios.is_empty() { return "lipsync".into(); }
    let video = graph.as_object().map(|o| o.values().any(|n| { let c = node_class(n); c.contains("Video") || c.contains("WEBM") || c.contains("Animated") })).unwrap_or(false);
    if video || fields.length.is_some() { "video".into() } else { "image".into() }
}

fn set(graph: &mut Value, field: &Option<(String, String)>, value: Value) {
    if let Some((id, key)) = field {
        if let Some(inputs) = graph.get_mut(id).and_then(|n| n.get_mut("inputs")) { inputs[key] = value; }
    }
}

/// 把表单值填进工作流（不修改原图）。`uploaded_*` 是已经上传到 ComfyUI 的文件名。
pub fn fill(graph: &Value, fields: &WorkflowFields, input: &GenerateInput, uploaded_images: &[String], uploaded_audios: &[String]) -> Value {
    let mut g = graph.clone();
    set(&mut g, &fields.positive, json!(input.prompt));
    if !input.negative.is_empty() { set(&mut g, &fields.negative, json!(input.negative)); }
    if let Some(w) = input.width { set(&mut g, &fields.width, json!(w)); }
    if let Some(h) = input.height { set(&mut g, &fields.height, json!(h)); }
    if let Some(s) = input.steps { set(&mut g, &fields.steps, json!(s)); }
    if let Some(c) = input.cfg { set(&mut g, &fields.cfg, json!(c)); }
    if let Some(l) = input.length { set(&mut g, &fields.length, json!(l)); }
    if let Some(f) = input.fps { set(&mut g, &fields.fps, json!(f)); }
    let seed = input.seed.filter(|s| *s >= 0).unwrap_or_else(|| {
        let mut b = [0u8; 6];
        let _ = getrandom::getrandom(&mut b);
        b.iter().fold(0i64, |acc, x| (acc << 8) | *x as i64)
    });
    set(&mut g, &fields.seed, json!(seed));
    for (id, name) in fields.images.iter().zip(uploaded_images) { if let Some(n) = g.get_mut(id) { n["inputs"]["image"] = json!(name); } }
    for (id, name) in fields.audios.iter().zip(uploaded_audios) { if let Some(n) = g.get_mut(id) { n["inputs"]["audio"] = json!(name); } }
    g
}

/// 从 /history 结果里列出输出文件 (filename, subfolder, type)。
pub fn outputs(history_entry: &Value) -> Vec<(String, String, String)> {
    let mut files = Vec::new();
    if let Some(nodes) = history_entry["outputs"].as_object() {
        for out in nodes.values() {
            for key in ["images", "gifs", "videos", "video", "audio", "animated"] {
                if let Some(items) = out[key].as_array() {
                    for item in items {
                        if let Some(name) = item["filename"].as_str() {
                            let t = item["type"].as_str().unwrap_or("output").to_string();
                            if t == "temp" && key == "images" && nodes.len() > 1 { continue; }
                            files.push((name.to_string(), item["subfolder"].as_str().unwrap_or("").to_string(), t));
                        }
                    }
                }
            }
        }
    }
    files
}

pub fn normalize_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim().trim_end_matches('/');
    let with_scheme = if trimmed.contains("://") { trimmed.to_string() } else { format!("http://{trimmed}") };
    let parsed = url::Url::parse(&with_scheme).map_err(|_| format!("地址无效：{url}"))?;
    if !matches!(parsed.scheme(), "http" | "https") { return Err("地址只能是 http/https".to_string()); }
    Ok(with_scheme)
}

fn client(timeout: u64) -> Result<reqwest::blocking::Client, String> {
    // ComfyUI / WebUI 一般在本机或局域网：绕过系统代理，否则开着 Clash 等系统代理时连不上 127.0.0.1
    reqwest::blocking::Client::builder().no_proxy().connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(timeout)).user_agent(concat!("MOD/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())
}

/// 测试 ComfyUI 连接，返回显卡/版本概要。
pub fn comfy_test(url: &str) -> Result<Value, String> {
    let base = normalize_url(url)?;
    let r = client(15)?.get(format!("{base}/system_stats")).send().map_err(|e| format!("连不上 ComfyUI（{base}）：{e}"))?;
    if !r.status().is_success() { return Err(format!("ComfyUI 返回 HTTP {}", r.status())); }
    r.json().map_err(|e| format!("ComfyUI 回答不是 JSON：{e}"))
}

fn upload(base: &str, path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "input.png".into());
    let part = reqwest::blocking::multipart::Part::bytes(bytes).file_name(name);
    let form = reqwest::blocking::multipart::Form::new().part("image", part).text("overwrite", "true");
    let r = client(300)?.post(format!("{base}/upload/image")).multipart(form).send().map_err(|e| format!("上传到 ComfyUI 失败：{e}"))?;
    if !r.status().is_success() { return Err(format!("上传到 ComfyUI 失败：HTTP {}", r.status())); }
    let v: Value = r.json().map_err(|e| e.to_string())?;
    let name = v["name"].as_str().unwrap_or_default().to_string();
    let sub = v["subfolder"].as_str().unwrap_or_default();
    Ok(if sub.is_empty() { name } else { format!("{sub}/{name}") })
}

/// 运行工作流，结果下载到 `out_dir`，返回本机文件路径。`cancelled` 为 true 时调用 /interrupt。
pub fn comfy_generate(url: &str, wf: &Workflow, input: &GenerateInput, out_dir: &Path, cancelled: &dyn Fn() -> bool, progress: &dyn Fn(&str)) -> Result<Vec<PathBuf>, String> {
    let base = normalize_url(url)?;
    let mut images = Vec::new();
    for p in &input.images { progress("上传图片"); images.push(upload(&base, Path::new(p))?); }
    let mut audios = Vec::new();
    for p in &input.audios { progress("上传音频"); audios.push(upload(&base, Path::new(p))?); }
    if wf.fields.images.len() > images.len() && !wf.fields.images.is_empty() && images.is_empty() {
        return Err("这个工作流需要一张输入图片".to_string());
    }
    let graph = fill(&wf.graph, &wf.fields, input, &images, &audios);
    let mut cid = [0u8; 8];
    let _ = getrandom::getrandom(&mut cid);
    let client_id: String = cid.iter().map(|b| format!("{b:02x}")).collect();
    let r = client(60)?.post(format!("{base}/prompt")).json(&json!({"prompt": graph, "client_id": client_id})).send().map_err(|e| format!("提交到 ComfyUI 失败：{e}"))?;
    let status = r.status();
    let v: Value = r.json().unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(format!("ComfyUI 拒绝了这个工作流：{}", v.get("error").map(|e| e.to_string()).unwrap_or_else(|| status.to_string()).chars().take(800).collect::<String>()));
    }
    let prompt_id = v["prompt_id"].as_str().ok_or("ComfyUI 没有返回 prompt_id")?.to_string();
    progress("排队中");
    let started = Instant::now();
    let http = client(60)?;
    loop {
        if cancelled() {
            let _ = http.post(format!("{base}/interrupt")).send();
            let _ = http.post(format!("{base}/queue")).json(&json!({"delete":[prompt_id]})).send();
            return Err("已取消".to_string());
        }
        if started.elapsed() > Duration::from_secs(6 * 3600) { return Err("ComfyUI 生成超时（6 小时）".to_string()); }
        std::thread::sleep(Duration::from_millis(1500));
        let h: Value = match http.get(format!("{base}/history/{prompt_id}")).send().and_then(|r| r.json()) { Ok(v) => v, Err(_) => continue };
        let Some(entry) = h.get(&prompt_id) else { progress(&format!("生成中 · {} 秒", started.elapsed().as_secs())); continue };
        if entry["status"]["status_str"].as_str() == Some("error") {
            let msg = entry["status"]["messages"].to_string();
            return Err(format!("ComfyUI 执行出错：{}", msg.chars().take(800).collect::<String>()));
        }
        let files = outputs(entry);
        if files.is_empty() {
            if entry["status"]["completed"].as_bool() == Some(true) { return Err("ComfyUI 完成了，但工作流没有输出文件（需要 SaveImage / VHS_VideoCombine 等保存节点）".to_string()); }
            continue;
        }
        fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
        let mut saved = Vec::new();
        for (name, sub, kind) in files {
            progress("下载结果");
            let bytes = client(600)?.get(format!("{base}/view")).query(&[("filename", name.as_str()), ("subfolder", sub.as_str()), ("type", kind.as_str())]).send().and_then(|r| r.bytes()).map_err(|e| format!("下载结果失败：{e}"))?;
            let safe: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
            let target = unique_path(out_dir, &format!("comfy-{safe}"));
            fs::write(&target, &bytes).map_err(|e| e.to_string())?;
            saved.push(target);
        }
        return Ok(saved);
    }
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let mut p = dir.join(name);
    let mut i = 1;
    while p.exists() {
        let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let ext = Path::new(name).extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
        p = dir.join(format!("{stem}-{i}{ext}"));
        i += 1;
    }
    p
}

// ------------------------------------------------------------------ SD WebUI

fn webui_request(cfg: &WebUiConfig, method: reqwest::Method, path: &str, timeout: u64) -> Result<reqwest::blocking::RequestBuilder, String> {
    let base = normalize_url(&cfg.url)?;
    let mut req = client(timeout)?.request(method, format!("{base}{path}"));
    if let Some((user, pass)) = cfg.auth.split_once(':') { req = req.basic_auth(user, Some(pass)); }
    Ok(req)
}

/// 测试 WebUI，返回模型列表。
pub fn webui_models(cfg: &WebUiConfig) -> Result<Vec<String>, String> {
    let r = webui_request(cfg, reqwest::Method::GET, "/sdapi/v1/sd-models", 20)?.send().map_err(|e| format!("连不上 WebUI：{e}（启动时需要加 --api）"))?;
    if !r.status().is_success() { return Err(format!("WebUI 返回 HTTP {}（启动时需要加 --api）", r.status())); }
    let v: Value = r.json().map_err(|e| e.to_string())?;
    Ok(v.as_array().map(|a| a.iter().filter_map(|m| m["title"].as_str().map(str::to_string)).collect()).unwrap_or_default())
}

/// WebUI 文生图 / 图生图（有 init 图时）。返回保存的 PNG 路径。
pub fn webui_generate(cfg: &WebUiConfig, input: &GenerateInput, init_strength: f32, out_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut body = json!({
        "prompt": input.prompt,
        "negative_prompt": input.negative,
        "width": input.width.unwrap_or(1024),
        "height": input.height.unwrap_or(1024),
        "steps": input.steps.unwrap_or(25),
        "cfg_scale": input.cfg.unwrap_or(6.0),
        "seed": input.seed.unwrap_or(-1),
        "batch_size": 1,
    });
    if !cfg.model.is_empty() { body["override_settings"] = json!({"sd_model_checkpoint": cfg.model}); }
    let path = if let Some(init) = input.images.first() {
        let bytes = fs::read(init).map_err(|e| format!("读取参考图失败：{e}"))?;
        body["init_images"] = json!([base64::engine::general_purpose::STANDARD.encode(bytes)]);
        body["denoising_strength"] = json!(init_strength.clamp(0.0, 1.0));
        "/sdapi/v1/img2img"
    } else { "/sdapi/v1/txt2img" };
    let r = webui_request(cfg, reqwest::Method::POST, path, 3600)?.json(&body).send().map_err(|e| format!("WebUI 生成失败：{e}"))?;
    if !r.status().is_success() { return Err(format!("WebUI 返回 HTTP {}：{}", r.status(), r.text().unwrap_or_default().chars().take(500).collect::<String>())); }
    let v: Value = r.json().map_err(|e| e.to_string())?;
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let mut saved = Vec::new();
    for (i, img) in v["images"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        let data = img.as_str().unwrap_or_default();
        let data = data.split_once(',').map(|(_, d)| d).unwrap_or(data);
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| format!("WebUI 图片解码失败：{e}"))?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let target = unique_path(out_dir, &format!("webui-{stamp}-{i}.png"));
        fs::write(&target, bytes).map_err(|e| e.to_string())?;
        saved.push(target);
    }
    if saved.is_empty() { return Err("WebUI 没有返回图片".to_string()); }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sdxl() -> Value {
        json!({
            "3": {"class_type":"KSampler","inputs":{"seed":1,"steps":20,"cfg":7.0,"model":["4",0],"positive":["6",0],"negative":["7",0],"latent_image":["5",0]}},
            "4": {"class_type":"CheckpointLoaderSimple","inputs":{"ckpt_name":"x.safetensors"}},
            "5": {"class_type":"EmptyLatentImage","inputs":{"width":512,"height":512,"batch_size":1}},
            "6": {"class_type":"CLIPTextEncode","inputs":{"text":"a cat","clip":["4",1]}},
            "7": {"class_type":"CLIPTextEncode","inputs":{"text":"bad","clip":["4",1]}},
            "9": {"class_type":"SaveImage","inputs":{"images":["8",0]}}
        })
    }

    #[test]
    fn analyze_and_fill_txt2img() {
        let g = sdxl();
        let f = analyze(&g).unwrap();
        assert_eq!(f.positive, Some(("6".into(), "text".into())));
        assert_eq!(f.negative, Some(("7".into(), "text".into())));
        assert_eq!(f.width, Some(("5".into(), "width".into())));
        assert_eq!(f.steps, Some(("3".into(), "steps".into())));
        assert_eq!(guess_kind(&g, &f), "image");
        let input = GenerateInput { prompt: "a dog".into(), width: Some(768), seed: Some(42), ..Default::default() };
        let out = fill(&g, &f, &input, &[], &[]);
        assert_eq!(out["6"]["inputs"]["text"], "a dog");
        assert_eq!(out["7"]["inputs"]["text"], "bad");
        assert_eq!(out["5"]["inputs"]["width"], 768);
        assert_eq!(out["3"]["inputs"]["seed"], 42);
        assert_eq!(g["6"]["inputs"]["text"], "a cat");
    }

    #[test]
    fn detects_video_and_lipsync_inputs() {
        let g = json!({
            "1": {"class_type":"LoadImage","inputs":{"image":"a.png"}},
            "2": {"class_type":"LoadAudio","inputs":{"audio":"a.wav"}},
            "3": {"class_type":"WanImageToVideo","inputs":{"width":832,"height":480,"length":81}},
            "4": {"class_type":"VHS_VideoCombine","inputs":{"frame_rate":16}}
        });
        let f = analyze(&g).unwrap();
        assert_eq!(f.images, vec!["1"]);
        assert_eq!(f.audios, vec!["2"]);
        assert_eq!(f.length, Some(("3".into(), "length".into())));
        assert_eq!(f.fps, Some(("4".into(), "frame_rate".into())));
        assert_eq!(guess_kind(&g, &f), "lipsync");
        let out = fill(&g, &f, &GenerateInput { prompt: "p".into(), ..Default::default() }, &["up.png".into()], &["s.wav".into()]);
        assert_eq!(out["1"]["inputs"]["image"], "up.png");
        assert_eq!(out["2"]["inputs"]["audio"], "s.wav");
    }

    #[test]
    fn rejects_ui_format_and_reads_outputs() {
        assert!(analyze(&json!({"nodes":[],"links":[]})).is_err());
        let h = json!({"outputs":{"9":{"images":[{"filename":"a.png","subfolder":"","type":"output"}]},"10":{"gifs":[{"filename":"v.mp4","subfolder":"vid","type":"output"}]}}});
        let mut files = outputs(&h);
        files.sort();
        assert_eq!(files.len(), 2);
        assert_eq!(normalize_url("127.0.0.1:8188/").unwrap(), "http://127.0.0.1:8188");
        assert!(normalize_url("file:///x").is_err());
    }
}
