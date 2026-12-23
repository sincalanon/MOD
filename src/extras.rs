//! 零散的系统功能：开机自启、NVIDIA 显卡实时状态、Telegram 手机遥控、对话自动备份。

use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

// ------------------------------------------------------------------ 开机自启

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const APP_NAME: &str = "MOD";

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}

/// Linux 的 autostart .desktop 文件位置。
pub fn linux_autostart_file(config_home: &Path) -> PathBuf {
    config_home.join("autostart").join("mod-app.desktop")
}

pub fn desktop_entry(exe: &Path) -> String {
    format!("[Desktop Entry]\nType=Application\nName=MOD\nComment=MOD 本地 AI 工作台\nExec=\"{}\" --minimized\nX-GNOME-Autostart-enabled=true\nTerminal=false\n", exe.display())
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

pub fn get_autostart() -> bool {
    if cfg!(windows) {
        hidden(Command::new("reg").args(["query", RUN_KEY, "/v", APP_NAME])).output().map(|o| o.status.success()).unwrap_or(false)
    } else {
        config_home().map(|c| linux_autostart_file(&c).is_file()).unwrap_or(false)
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(windows) {
        let out = if enabled {
            hidden(Command::new("reg").args(["add", RUN_KEY, "/v", APP_NAME, "/t", "REG_SZ", "/d", &format!("\"{}\" --minimized", exe.display()), "/f"])).output()
        } else {
            hidden(Command::new("reg").args(["delete", RUN_KEY, "/v", APP_NAME, "/f"])).output()
        }
        .map_err(|e| e.to_string())?;
        if out.status.success() || !enabled { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).to_string()) }
    } else {
        let file = linux_autostart_file(&config_home().ok_or("找不到 HOME")?);
        if enabled {
            // AppImage 运行时 current_exe 是临时挂载路径，改用 $APPIMAGE
            let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).unwrap_or(exe);
            fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::write(&file, desktop_entry(&exe)).map_err(|e| e.to_string())
        } else if file.exists() {
            fs::remove_file(&file).map_err(|e| e.to_string())
        } else { Ok(()) }
    }
}

// ------------------------------------------------------------------ 显卡

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GpuStat {
    pub name: String,
    pub util_percent: Option<f32>,
    pub mem_used_mb: Option<f32>,
    pub mem_total_mb: Option<f32>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
}

pub fn parse_nvidia_smi(csv: &str) -> Vec<GpuStat> {
    csv.lines().filter(|l| !l.trim().is_empty()).filter_map(|line| {
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        if cols.len() < 6 { return None; }
        let num = |s: &str| s.split_whitespace().next().and_then(|v| v.parse::<f32>().ok());
        Some(GpuStat { name: cols[0].to_string(), util_percent: num(cols[1]), mem_used_mb: num(cols[2]), mem_total_mb: num(cols[3]), temp_c: num(cols[4]), power_w: num(cols[5]) })
    }).collect()
}

/// 读 NVIDIA 显卡状态（需要驱动自带的 nvidia-smi）；其他显卡返回空列表。
pub fn gpu_stats() -> Vec<GpuStat> {
    let out = hidden(Command::new("nvidia-smi").args(["--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw", "--format=csv,noheader,nounits"])).output();
    match out { Ok(o) if o.status.success() => parse_nvidia_smi(&String::from_utf8_lossy(&o.stdout)), _ => Vec::new() }
}

// ------------------------------------------------------------------ Telegram 遥控

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TgMessage {
    pub update_id: i64,
    pub chat_id: i64,
    pub text: String,
}

pub fn parse_updates(value: &Value) -> Result<Vec<TgMessage>, String> {
    if value["ok"].as_bool() != Some(true) { return Err(format!("Telegram 返回错误：{}", value["description"].as_str().unwrap_or("未知"))); }
    Ok(value["result"].as_array().cloned().unwrap_or_default().iter().map(|u| TgMessage {
        update_id: u["update_id"].as_i64().unwrap_or(0),
        chat_id: u["message"]["chat"]["id"].as_i64().unwrap_or(0),
        text: u["message"]["text"].as_str().unwrap_or("").to_string(),
    }).collect())
}

fn tg_base(api: &str) -> Result<String, String> {
    let base = if api.trim().is_empty() { "https://api.telegram.org".to_string() } else { api.trim().trim_end_matches('/').to_string() };
    let u = url::Url::parse(&base).map_err(|_| "Telegram API 地址无效".to_string())?;
    if u.scheme() != "https" && u.host_str() != Some("127.0.0.1") && u.host_str() != Some("localhost") { return Err("Telegram API 地址必须是 https".to_string()); }
    Ok(base)
}

fn valid_token(token: &str) -> bool {
    token.len() > 20 && token.len() < 100 && token.contains(':') && token.chars().all(|c| c.is_ascii_alphanumeric() || c == ':' || c == '_' || c == '-')
}

/// 长轮询读取新消息（wait 秒）。
pub fn tg_updates(token: &str, api: &str, offset: i64, wait: u64) -> Result<Vec<TgMessage>, String> {
    if !valid_token(token) { return Err("Telegram 机器人 Token 格式不对".to_string()); }
    let base = tg_base(api)?;
    let wait = wait.min(50);
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(wait + 15)).build().map_err(|e| e.to_string())?;
    let v: Value = client.get(format!("{base}/bot{token}/getUpdates")).query(&[("offset", offset.to_string()), ("timeout", wait.to_string()), ("allowed_updates", "[\"message\"]".to_string())]).send().and_then(|r| r.json()).map_err(|e| format!("连接 Telegram 失败：{e}"))?;
    parse_updates(&v)
}

pub fn tg_send(token: &str, api: &str, chat_id: i64, text: &str) -> Result<(), String> {
    if !valid_token(token) { return Err("Telegram 机器人 Token 格式不对".to_string()); }
    let base = tg_base(api)?;
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
    // Telegram 单条上限 4096 字
    let chars: Vec<char> = text.chars().collect();
    for chunk in chars.chunks(4000) {
        let body: String = chunk.iter().collect();
        let v: Value = client.post(format!("{base}/bot{token}/sendMessage")).json(&serde_json::json!({"chat_id": chat_id, "text": body})).send().and_then(|r| r.json()).map_err(|e| format!("发送到 Telegram 失败：{e}"))?;
        if v["ok"].as_bool() != Some(true) { return Err(format!("Telegram 返回错误：{}", v["description"].as_str().unwrap_or("未知"))); }
    }
    Ok(())
}

// ------------------------------------------------------------------ 对话备份

/// 把对话 JSON 写到备份目录，保留最近 `keep` 份（按天一份）。
pub fn backup_chats(dir: &Path, json: &str, day: &str, keep: usize) -> Result<PathBuf, String> {
    serde_json::from_str::<Value>(json).map_err(|_| "对话数据不是有效的 JSON".to_string())?;
    if !day.chars().all(|c| c.is_ascii_digit() || c == '-') || day.len() != 10 { return Err("日期格式无效".to_string()); }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("chats-{day}.json"));
    fs::write(&path, json).map_err(|e| format!("备份对话失败：{e}"))?;
    let mut files: Vec<PathBuf> = fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.file_name().map(|n| { let n = n.to_string_lossy(); n.starts_with("chats-") && n.ends_with(".json") }).unwrap_or(false)).collect();
    files.sort();
    while files.len() > keep.max(1) { let _ = fs::remove_file(files.remove(0)); }
    Ok(path)
}

pub fn list_backups(dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("chats-") && n.ends_with(".json")).collect()).unwrap_or_default();
    files.sort();
    files.reverse();
    files
}

pub fn read_backup(dir: &Path, name: &str) -> Result<String, String> {
    if !name.starts_with("chats-") || !name.ends_with(".json") || name.contains(['/', '\\']) || name.contains("..") { return Err("备份文件名无效".to_string()); }
    fs::read_to_string(dir.join(name)).map_err(|e| format!("读取备份失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nvidia_smi_parsing() {
        let stats = parse_nvidia_smi("NVIDIA GeForce RTX 4070, 35, 2048, 12282, 51, 63.20\n");
        assert_eq!(stats[0].name, "NVIDIA GeForce RTX 4070");
        assert_eq!(stats[0].util_percent, Some(35.0));
        assert_eq!(stats[0].power_w, Some(63.2));
        assert_eq!(parse_nvidia_smi("x, [N/A], 1, 2, 3, [N/A]")[0].power_w, None);
    }

    #[test]
    fn telegram_parsing_and_validation() {
        let v = json!({"ok":true,"result":[{"update_id":5,"message":{"chat":{"id":42},"text":"hi"}}]});
        assert_eq!(parse_updates(&v).unwrap(), vec![TgMessage { update_id: 5, chat_id: 42, text: "hi".into() }]);
        assert!(parse_updates(&json!({"ok":false,"description":"Unauthorized"})).is_err());
        assert!(valid_token("123456789:AAEhBP0av28_abcdefghijklmnopqrstu"));
        assert!(!valid_token("../../etc"));
        assert!(tg_base("http://evil.example").is_err());
        assert_eq!(tg_base("").unwrap(), "https://api.telegram.org");
    }

    #[test]
    fn backup_rotation_and_autostart_entry() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["2026-01-01", "2026-01-02", "2026-01-03"] { backup_chats(dir.path(), "[]", d, 2).unwrap(); }
        let list = list_backups(dir.path());
        assert_eq!(list, vec!["chats-2026-01-03.json", "chats-2026-01-02.json"]);
        assert_eq!(read_backup(dir.path(), &list[0]).unwrap(), "[]");
        assert!(read_backup(dir.path(), "../x.json").is_err());
        assert!(backup_chats(dir.path(), "{bad", "2026-01-04", 2).is_err());
        let entry = desktop_entry(Path::new("/opt/MOD"));
        assert!(entry.contains("Exec=\"/opt/MOD\" --minimized"));
        assert!(linux_autostart_file(Path::new("/h/.config")).ends_with("autostart/mod-app.desktop"));
    }
}
