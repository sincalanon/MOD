//! 模型格式转换与量化：
//! - Hugging Face（safetensors）→ GGUF：调用 llama.cpp 官方 `convert_hf_to_gguf.py`
//!   （需要本机 Python 3.9+；脚本和 gguf-py 从 llama.cpp 官方仓库对应版本下载，依赖用 pip 安装）。
//! - GGUF 量化：调用对话引擎自带的 `llama-quantize`（例如 F16 → Q4_K_M）。

use serde::Serialize;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const QUANT_TYPES: &[&str] = &[
    "Q2_K", "Q3_K_S", "Q3_K_M", "Q3_K_L", "IQ4_XS", "IQ4_NL", "Q4_0", "Q4_K_S", "Q4_K_M", "Q5_0", "Q5_K_S", "Q5_K_M", "Q6_K", "Q8_0", "F16", "BF16",
];
pub const CONVERT_TYPES: &[&str] = &["f16", "bf16", "q8_0", "f32", "auto"];

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PythonInfo {
    pub command: String,
    pub args: Vec<String>,
    pub version: String,
}

/// 找一个可用的 Python 3（Windows 上优先 `py -3`）。
pub fn find_python() -> Option<PythonInfo> {
    let mut candidates: Vec<(String, Vec<String>)> = Vec::new();
    if cfg!(windows) { candidates.push(("py".into(), vec!["-3".into()])); }
    candidates.push(("python3".into(), vec![]));
    candidates.push(("python".into(), vec![]));
    for (command, args) in candidates {
        let mut cmd = Command::new(&command);
        cmd.args(&args).arg("--version").stdin(Stdio::null());
        hide_window(&mut cmd);
        if let Ok(out) = cmd.output() {
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            if out.status.success() && text.contains("Python 3") {
                return Some(PythonInfo { command, args, version: text.trim().to_string() });
            }
        }
    }
    None
}

fn hide_window(_cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _cmd.creation_flags(0x08000000);
    }
}

pub fn validate_quant(kind: &str) -> Result<(), String> {
    if QUANT_TYPES.contains(&kind) { Ok(()) } else { Err(format!("不支持的量化类型：{kind}")) }
}

/// `llama-quantize` 的参数：输入 输出 类型 [线程数]。
pub fn quantize_args(input: &Path, output: &Path, kind: &str, threads: usize) -> Result<Vec<String>, String> {
    validate_quant(kind)?;
    if !input.is_file() { return Err("找不到要量化的 GGUF 文件".to_string()); }
    if input == output { return Err("输出文件不能和输入文件相同".to_string()); }
    if output.exists() { return Err("输出文件已存在，请换个名字".to_string()); }
    Ok(vec![input.display().to_string(), output.display().to_string(), kind.to_string(), threads.clamp(1, 256).to_string()])
}

/// 根据输入名字建议输出名字：`model-F16.gguf` + Q4_K_M → `model-Q4_K_M.gguf`。
pub fn suggest_output(input: &Path, kind: &str) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "model".into());
    let mut base = stem.clone();
    for t in QUANT_TYPES.iter().chain(["f16", "bf16", "f32", "F32"].iter()) {
        for sep in ["-", ".", "_"] {
            let suffix = format!("{sep}{t}");
            if base.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()) { base.truncate(base.len() - suffix.len()); }
        }
    }
    input.with_file_name(format!("{base}-{kind}.gguf"))
}

/// 找 llama-quantize：在对话引擎目录（含子目录）里找。
pub fn find_quantize(engine_dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "llama-quantize.exe" } else { "llama-quantize" };
    find_file(engine_dir, name, 0)
}

fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth > 4 { return None; }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut dirs = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() && p.file_name().is_some_and(|n| n == name) { return Some(p); }
        if p.is_dir() { dirs.push(p); }
    }
    dirs.sort();
    dirs.into_iter().rev().find_map(|d| find_file(&d, name, depth + 1))
}

/// HF 模型文件夹检查：需要 config.json 和权重。
pub fn check_hf_dir(dir: &Path) -> Result<(), String> {
    if !dir.join("config.json").is_file() { return Err("所选文件夹里没有 config.json，不是 Hugging Face 模型文件夹".to_string()); }
    let has_weights = std::fs::read_dir(dir).map(|r| r.flatten().any(|e| { let n = e.file_name().to_string_lossy().to_lowercase(); n.ends_with(".safetensors") || n.ends_with(".bin") || n.ends_with(".pth") })).unwrap_or(false);
    if !has_weights { return Err("所选文件夹里没有 .safetensors / .bin 权重".to_string()); }
    Ok(())
}

pub fn convert_args(script: &Path, model_dir: &Path, outfile: &Path, outtype: &str) -> Result<Vec<String>, String> {
    if !CONVERT_TYPES.contains(&outtype) { return Err(format!("不支持的输出类型：{outtype}")); }
    check_hf_dir(model_dir)?;
    if outfile.exists() { return Err("输出文件已存在，请换个名字".to_string()); }
    Ok(vec![script.display().to_string(), model_dir.display().to_string(), "--outfile".into(), outfile.display().to_string(), "--outtype".into(), outtype.to_string()])
}

/// 下载与引擎版本对应的 llama.cpp 源码包，取出转换脚本和 gguf-py。返回脚本路径。
pub fn prepare_converter(tools_dir: &Path, tag: &str, log: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let tag = if tag.trim().is_empty() { "master" } else { tag.trim() };
    if !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_') { return Err("引擎版本号无效".to_string()); }
    let dir = tools_dir.join(format!("llama-convert-{tag}"));
    let script = dir.join("convert_hf_to_gguf.py");
    if script.is_file() && dir.join("gguf-py").is_dir() { return Ok(script); }
    let url = if tag == "master" { "https://codeload.github.com/ggml-org/llama.cpp/zip/refs/heads/master".to_string() } else { format!("https://codeload.github.com/ggml-org/llama.cpp/zip/refs/tags/{tag}") };
    log(&format!("下载 llama.cpp {tag} 的转换脚本…"));
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(900)).user_agent(concat!("MOD/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())?;
    let mut resp = client.get(&url).send().map_err(|e| format!("下载失败：{e}"))?;
    if !resp.status().is_success() { return Err(format!("下载 {url} 失败：HTTP {}", resp.status())); }
    let tmp = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let mut file = tmp.reopen().map_err(|e| e.to_string())?;
    std::io::copy(&mut resp, &mut file).map_err(|e| format!("下载失败：{e}"))?;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(tmp.path()).map_err(|e| e.to_string())?).map_err(|e| format!("源码包损坏：{e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else { continue };
        let mut comps = rel.components();
        comps.next(); // 去掉 llama.cpp-<tag>/
        let inner: PathBuf = comps.collect();
        let s = inner.to_string_lossy().replace('\\', "/");
        let wanted = s == "convert_hf_to_gguf.py" || s == "convert_lora_to_gguf.py" || s.starts_with("gguf-py/") || s.starts_with("requirements/") || s == "requirements.txt";
        if !wanted || entry.is_dir() || entry.is_symlink() { continue; }
        let out = dir.join(&inner);
        if let Some(p) = out.parent() { std::fs::create_dir_all(p).map_err(|e| e.to_string())?; }
        let mut f = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
    }
    if !script.is_file() { return Err("源码包里没有 convert_hf_to_gguf.py".to_string()); }
    log("转换脚本已就绪");
    Ok(script)
}

/// pip 安装转换依赖的参数（CPU 版 PyTorch 足够转换使用）。
pub fn pip_args(converter_dir: &Path) -> Vec<String> {
    let req = converter_dir.join("requirements").join("requirements-convert_hf_to_gguf.txt");
    let mut args = vec!["-m".into(), "pip".into(), "install".into(), "--user".into(), "--upgrade".into()];
    if req.is_file() {
        args.extend(["-r".into(), req.display().to_string()]);
    } else {
        args.extend(["numpy".into(), "sentencepiece".into(), "transformers".into(), "safetensors".into(), "protobuf".into(), "torch".into()]);
    }
    args.extend(["--extra-index-url".into(), "https://download.pytorch.org/whl/cpu".into()]);
    args
}

/// 运行一个外部命令，逐行回调输出（stdout+stderr），可取消。
pub fn run_logged(program: &str, args: &[String], envs: &[(String, String)], log: Arc<dyn Fn(&str) + Send + Sync>, cancel: Arc<AtomicBool>) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in envs { cmd.env(k, v); }
    cmd.env("PYTHONUNBUFFERED", "1").env("PYTHONIOENCODING", "utf-8");
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("启动 {program} 失败：{e}"))?;
    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut readers = Vec::new();
    for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)].into_iter().flatten() {
        let (log, tail) = (log.clone(), tail.clone());
        readers.push(std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut buf = Vec::new();
            // 进度条用 \r 刷新，按 \r 和 \n 都切
            loop {
                buf.clear();
                let mut byte = [0u8; 1];
                let mut got = false;
                while reader.read(&mut byte).map(|n| n == 1).unwrap_or(false) {
                    got = true;
                    if byte[0] == b'\n' || byte[0] == b'\r' { break; }
                    buf.push(byte[0]);
                }
                if !got { break; }
                let line = String::from_utf8_lossy(&buf).trim().to_string();
                if line.is_empty() { continue; }
                log(&line);
                let mut t = tail.lock().unwrap();
                t.push(line);
                if t.len() > 20 { t.remove(0); }
            }
            let _ = reader.fill_buf();
        }));
    }
    loop {
        if cancel.load(Ordering::SeqCst) { let _ = child.kill(); let _ = child.wait(); return Err("已取消".to_string()); }
        match child.try_wait() {
            Ok(Some(status)) => {
                for r in readers { let _ = r.join(); }
                if status.success() { return Ok(()); }
                let t = tail.lock().unwrap().join("\n");
                return Err(format!("{program} 退出（{status}）：\n{t}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quant_args_and_names() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("qwen-F16.gguf");
        std::fs::write(&input, b"GGUF").unwrap();
        let out = suggest_output(&input, "Q4_K_M");
        assert_eq!(out.file_name().unwrap(), "qwen-Q4_K_M.gguf");
        let args = quantize_args(&input, &out, "Q4_K_M", 8).unwrap();
        assert_eq!(args[2], "Q4_K_M");
        assert!(quantize_args(&input, &out, "Q9", 8).is_err());
        assert!(quantize_args(&input, &input, "Q8_0", 8).is_err());
        assert_eq!(suggest_output(Path::new("/m/a.gguf"), "Q8_0").file_name().unwrap(), "a-Q8_0.gguf");
    }

    #[test]
    fn hf_dir_checks_and_convert_args() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_hf_dir(dir.path()).is_err());
        std::fs::write(dir.path().join("config.json"), "{}").unwrap();
        assert!(check_hf_dir(dir.path()).is_err());
        std::fs::write(dir.path().join("model.safetensors"), "x").unwrap();
        assert!(check_hf_dir(dir.path()).is_ok());
        let args = convert_args(Path::new("c.py"), dir.path(), &dir.path().join("o.gguf"), "f16").unwrap();
        assert_eq!(args[4], "--outtype");
        assert!(convert_args(Path::new("c.py"), dir.path(), &dir.path().join("o.gguf"), "q4").is_err());
        assert!(pip_args(dir.path()).contains(&"torch".to_string()));
    }

    #[test]
    fn finds_quantize_binary_and_runs_logged() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("b1/bin");
        std::fs::create_dir_all(&sub).unwrap();
        let name = if cfg!(windows) { "llama-quantize.exe" } else { "llama-quantize" };
        std::fs::write(sub.join(name), b"").unwrap();
        assert_eq!(find_quantize(dir.path()).unwrap(), sub.join(name));
        if cfg!(unix) {
            let lines = Arc::new(Mutex::new(Vec::new()));
            let l2 = lines.clone();
            let log: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |s: &str| l2.lock().unwrap().push(s.to_string()));
            run_logged("sh", &["-c".into(), "printf 'a\\rb\\n'; echo err >&2".into()], &[], log.clone(), Arc::new(AtomicBool::new(false))).unwrap();
            let got = lines.lock().unwrap().clone();
            assert!(got.contains(&"a".to_string()) && got.contains(&"b".to_string()) && got.contains(&"err".to_string()));
            assert!(run_logged("sh", &["-c".into(), "exit 3".into()], &[], log, Arc::new(AtomicBool::new(false))).is_err());
        }
    }
}
