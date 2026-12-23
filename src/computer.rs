//! 操作电脑（computer use）：截屏给多模态模型看，再按模型的指令移动鼠标、点击、输入文字、按键、滚动。
//!
//! - Windows：GDI 截屏 + SendInput（不依赖额外程序）。
//! - Linux（X11）：`xdotool` 操作鼠标键盘，截屏用 `grim`（Wayland）/ `import`（ImageMagick）/ `scrot` / `gnome-screenshot` 之一。
//!
//! 截图会缩小到长边不超过 `max_edge`；模型给的坐标按截图坐标，执行时换算回真实屏幕坐标。

use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
    /// 真实像素 / 截图像素
    pub scale: f64,
}

/// 把 RGB 图片按面积平均缩小到长边不超过 max_edge。
pub fn downscale(rgb: &[u8], w: u32, h: u32, max_edge: u32) -> (Vec<u8>, u32, u32, f64) {
    let long = w.max(h);
    if long <= max_edge || max_edge == 0 { return (rgb.to_vec(), w, h, 1.0); }
    let scale = long as f64 / max_edge as f64;
    let nw = ((w as f64 / scale).round() as u32).max(1);
    let nh = ((h as f64 / scale).round() as u32).max(1);
    let mut out = vec![0u8; (nw * nh * 3) as usize];
    for y in 0..nh {
        let y0 = (y as f64 * scale) as u32;
        let y1 = (((y + 1) as f64 * scale) as u32).min(h).max(y0 + 1);
        for x in 0..nw {
            let x0 = (x as f64 * scale) as u32;
            let x1 = (((x + 1) as f64 * scale) as u32).min(w).max(x0 + 1);
            let mut acc = [0u32; 3];
            let mut n = 0u32;
            for sy in y0..y1 { for sx in x0..x1 { let i = ((sy * w + sx) * 3) as usize; acc[0] += rgb[i] as u32; acc[1] += rgb[i + 1] as u32; acc[2] += rgb[i + 2] as u32; n += 1; } }
            let o = ((y * nw + x) * 3) as usize;
            for c in 0..3 { out[o + c] = (acc[c] / n.max(1)) as u8; }
        }
    }
    (out, nw, nh, w as f64 / nw as f64)
}

pub fn encode_png(rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgb).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}

/// 解码 PNG 成 RGB。
pub fn decode_png(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("截图解码失败：{e}"))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("截图解码失败：{e}"))?;
    let (w, h) = (info.width, info.height);
    let data = &buf[..info.buffer_size()];
    let rgb = match info.color_type {
        png::ColorType::Rgb => data.to_vec(),
        png::ColorType::Rgba => data.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|g| [*g, *g, *g]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks(2).flat_map(|p| [p[0], p[0], p[0]]).collect(),
        _ => return Err("不支持的截图颜色格式".to_string()),
    };
    Ok((rgb, w, h))
}

pub fn screenshot(max_edge: u32) -> Result<Screenshot, String> {
    let (rgb, w, h) = platform::capture()?;
    let (small, nw, nh, scale) = downscale(&rgb, w, h, max_edge);
    let png = encode_png(&small, nw, nh)?;
    Ok(Screenshot { png_base64: base64::engine::general_purpose::STANDARD.encode(png), width: nw, height: nh, scale })
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Click { x: i32, y: i32, button: Button, double: bool },
    Move { x: i32, y: i32 },
    Drag { x: i32, y: i32, to_x: i32, to_y: i32 },
    Type(String),
    Key(Vec<String>),
    Scroll { x: Option<(i32, i32)>, amount: i32 },
    Wait(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button { Left, Right, Middle }

fn coord(v: &Value, key: &str, scale: f64) -> Option<i32> {
    v.get(key).and_then(|n| n.as_f64()).map(|n| (n * scale).round() as i32)
}

/// 解析模型给的动作（坐标按截图坐标，乘 scale 换成真实坐标）。
pub fn parse_action(v: &Value, scale: f64) -> Result<Action, String> {
    let name = v["action"].as_str().ok_or("缺少 action")?;
    let xy = || -> Result<(i32, i32), String> {
        if let Some(arr) = v.get("coordinate").and_then(Value::as_array) {
            if arr.len() == 2 { return Ok(((arr[0].as_f64().unwrap_or(0.0) * scale).round() as i32, (arr[1].as_f64().unwrap_or(0.0) * scale).round() as i32)); }
        }
        Ok((coord(v, "x", scale).ok_or("缺少 x 坐标")?, coord(v, "y", scale).ok_or("缺少 y 坐标")?))
    };
    Ok(match name {
        "click" | "left_click" => { let (x, y) = xy()?; Action::Click { x, y, button: Button::Left, double: false } }
        "double_click" => { let (x, y) = xy()?; Action::Click { x, y, button: Button::Left, double: true } }
        "right_click" => { let (x, y) = xy()?; Action::Click { x, y, button: Button::Right, double: false } }
        "middle_click" => { let (x, y) = xy()?; Action::Click { x, y, button: Button::Middle, double: false } }
        "move" | "mouse_move" => { let (x, y) = xy()?; Action::Move { x, y } }
        "drag" | "left_click_drag" => {
            let (x, y) = xy()?;
            Action::Drag { x, y, to_x: coord(v, "to_x", scale).ok_or("缺少 to_x")?, to_y: coord(v, "to_y", scale).ok_or("缺少 to_y")? }
        }
        "type" => { let t = v["text"].as_str().ok_or("缺少 text")?; if t.chars().count() > 2000 { return Err("一次输入不能超过 2000 字".into()); } Action::Type(t.to_string()) }
        "key" | "hotkey" => {
            let keys = v["keys"].as_str().or_else(|| v["text"].as_str()).ok_or("缺少 keys")?;
            let list: Vec<String> = keys.split('+').map(|k| k.trim().to_ascii_lowercase()).filter(|k| !k.is_empty()).collect();
            if list.is_empty() || list.len() > 5 { return Err("按键组合无效".into()); }
            Action::Key(list)
        }
        "scroll" => {
            let amount = v["amount"].as_i64().unwrap_or(-3).clamp(-50, 50) as i32;
            let at = xy().ok();
            Action::Scroll { x: at, amount }
        }
        "wait" => Action::Wait((v["seconds"].as_f64().unwrap_or(1.0).clamp(0.1, 10.0) * 1000.0).round() as u64),
        other => return Err(format!("不支持的电脑操作：{other}")),
    })
}

pub fn perform(action: &Action) -> Result<String, String> {
    match action {
        Action::Wait(ms) => { std::thread::sleep(Duration::from_millis(*ms)); Ok(format!("等待了 {ms} 毫秒")) }
        _ => { platform::perform(action)?; std::thread::sleep(Duration::from_millis(250)); Ok("已执行".to_string()) }
    }
}

/// 打开系统的语音输入（Windows 11 / 10：Win+H）。
pub fn start_dictation() -> Result<(), String> {
    if cfg!(windows) { platform::perform(&Action::Key(vec!["win".into(), "h".into()])) } else { Err("语音输入目前只支持 Windows（系统自带的 Win+H 听写）".to_string()) }
}

/// 给模型的工具定义（OpenAI function 格式）。
pub fn tool_definition(width: u32, height: u32) -> Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": "computer",
            "description": format!("操作这台电脑。屏幕截图大小 {width}x{height}，坐标以截图左上角为原点。每次操作后会自动发回新的截图。动作：click/double_click/right_click/move（需要 x,y），drag（x,y→to_x,to_y），type（text），key（keys 如 ctrl+c、enter、win），scroll（amount 负数向下，可带 x,y），wait（seconds）。"),
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["click","double_click","right_click","middle_click","move","drag","type","key","scroll","wait"]},
                    "x": {"type": "number"}, "y": {"type": "number"},
                    "to_x": {"type": "number"}, "to_y": {"type": "number"},
                    "text": {"type": "string"}, "keys": {"type": "string"},
                    "amount": {"type": "integer"}, "seconds": {"type": "number"}
                },
                "required": ["action"]
            }
        }
    })
}

#[cfg(windows)]
mod platform {
    use super::{Action, Button};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub fn capture() -> Result<(Vec<u8>, u32, u32), String> {
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN);
            let h = GetSystemMetrics(SM_CYSCREEN);
            if w <= 0 || h <= 0 { return Err("读不到屏幕大小".into()); }
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bmp as _);
            let ok = BitBlt(mem, 0, 0, w, h, screen, 0, 0, SRCCOPY | CAPTUREBLT);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let lines = GetDIBits(mem, bmp, 0, h as u32, buf.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS);
            SelectObject(mem, old);
            DeleteObject(bmp as _);
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            if ok == 0 || lines == 0 { return Err("截屏失败".into()); }
            let rgb = buf.chunks(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
            Ok((rgb, w as u32, h as u32))
        }
    }

    fn mouse(flags: u32, data: i32) -> INPUT {
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        input
    }

    fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        input
    }

    fn send(inputs: &[INPUT]) -> Result<(), String> {
        let n = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if n as usize == inputs.len() { Ok(()) } else { Err("系统拒绝了模拟输入（可能有管理员权限的窗口在前台）".into()) }
    }

    fn vk(name: &str) -> Option<u16> {
        Some(match name {
            "ctrl" | "control" => VK_CONTROL, "shift" => VK_SHIFT, "alt" => VK_MENU, "win" | "super" | "cmd" | "meta" => VK_LWIN,
            "enter" | "return" => VK_RETURN, "esc" | "escape" => VK_ESCAPE, "tab" => VK_TAB, "space" => VK_SPACE, "backspace" => VK_BACK,
            "delete" | "del" => VK_DELETE, "home" => VK_HOME, "end" => VK_END, "pageup" => VK_PRIOR, "pagedown" => VK_NEXT,
            "up" => VK_UP, "down" => VK_DOWN, "left" => VK_LEFT, "right" => VK_RIGHT, "insert" => VK_INSERT, "printscreen" => VK_SNAPSHOT,
            n if n.len() == 1 => { let c = n.chars().next()?.to_ascii_uppercase(); if c.is_ascii_alphanumeric() { c as u16 } else { return None; } }
            n if n.starts_with('f') && n.len() <= 3 => { let k: u16 = n[1..].parse().ok()?; if (1..=24).contains(&k) { VK_F1 + k - 1 } else { return None; } }
            _ => return None,
        })
    }

    pub fn perform(action: &Action) -> Result<(), String> {
        unsafe {
            match action {
                Action::Move { x, y } => { SetCursorPos(*x, *y); Ok(()) }
                Action::Click { x, y, button, double } => {
                    SetCursorPos(*x, *y);
                    let (down, up) = match button { Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP), Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP), Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP) };
                    let times = if *double { 2 } else { 1 };
                    for _ in 0..times { send(&[mouse(down, 0), mouse(up, 0)])?; std::thread::sleep(std::time::Duration::from_millis(60)); }
                    Ok(())
                }
                Action::Drag { x, y, to_x, to_y } => {
                    SetCursorPos(*x, *y);
                    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)])?;
                    for i in 1..=10 { SetCursorPos(x + (to_x - x) * i / 10, y + (to_y - y) * i / 10); std::thread::sleep(std::time::Duration::from_millis(20)); }
                    send(&[mouse(MOUSEEVENTF_LEFTUP, 0)])
                }
                Action::Scroll { x, amount } => {
                    if let Some((x, y)) = x { SetCursorPos(*x, *y); }
                    send(&[mouse(MOUSEEVENTF_WHEEL, amount * 120)])
                }
                Action::Type(text) => {
                    let mut inputs = Vec::new();
                    for unit in text.encode_utf16() { inputs.push(key(0, unit, KEYEVENTF_UNICODE)); inputs.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)); }
                    for chunk in inputs.chunks(200) { send(chunk)?; }
                    Ok(())
                }
                Action::Key(keys) => {
                    let codes: Vec<u16> = keys.iter().map(|k| vk(k).ok_or_else(|| format!("不认识的按键：{k}"))).collect::<Result<_, _>>()?;
                    let mut inputs: Vec<INPUT> = codes.iter().map(|c| key(*c, 0, 0)).collect();
                    inputs.extend(codes.iter().rev().map(|c| key(*c, 0, KEYEVENTF_KEYUP)));
                    send(&inputs)
                }
                Action::Wait(_) => Ok(()),
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{Action, Button};
    use std::process::Command;

    fn run(program: &str, args: &[String]) -> Result<std::process::Output, String> {
        Command::new(program).args(args).output().map_err(|e| format!("找不到 {program}（{e}）"))
    }

    pub fn capture() -> Result<(Vec<u8>, u32, u32), String> {
        let tmp = std::env::temp_dir().join(format!("mod-shot-{}.png", std::process::id()));
        let path = tmp.display().to_string();
        let wayland = std::env::var("WAYLAND_DISPLAY").is_ok();
        let mut attempts: Vec<(&str, Vec<String>)> = Vec::new();
        if wayland { attempts.push(("grim", vec![path.clone()])); }
        attempts.push(("import", vec!["-window".into(), "root".into(), path.clone()]));
        attempts.push(("scrot", vec!["-o".into(), path.clone()]));
        attempts.push(("gnome-screenshot", vec!["-f".into(), path.clone()]));
        if !wayland { attempts.push(("grim", vec![path.clone()])); }
        let mut errors = Vec::new();
        for (program, args) in attempts {
            match run(program, &args) {
                Ok(out) if out.status.success() && tmp.is_file() => {
                    let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
                    let _ = std::fs::remove_file(&tmp);
                    return super::decode_png(&bytes);
                }
                Ok(out) => errors.push(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim())),
                Err(e) => errors.push(e),
            }
        }
        Err(format!("截屏失败。请安装 ImageMagick（import）、scrot 或 grim 之一。{}", errors.join("；")))
    }

    fn xdotool(args: Vec<String>) -> Result<(), String> {
        let out = run("xdotool", &args).map_err(|_| "操作电脑需要安装 xdotool（sudo apt install xdotool），目前只支持 X11 桌面".to_string())?;
        if out.status.success() { Ok(()) } else { Err(format!("xdotool 失败：{}", String::from_utf8_lossy(&out.stderr).trim())) }
    }

    fn key_name(k: &str) -> String {
        match k {
            "ctrl" | "control" => "ctrl".into(), "win" | "super" | "cmd" | "meta" => "super".into(), "enter" | "return" => "Return".into(),
            "esc" | "escape" => "Escape".into(), "backspace" => "BackSpace".into(), "delete" | "del" => "Delete".into(), "pageup" => "Prior".into(), "pagedown" => "Next".into(),
            "up" => "Up".into(), "down" => "Down".into(), "left" => "Left".into(), "right" => "Right".into(), "tab" => "Tab".into(), "space" => "space".into(), "home" => "Home".into(), "end" => "End".into(),
            other if other.starts_with('f') && other[1..].parse::<u8>().is_ok() => other.to_uppercase(),
            other => other.to_string(),
        }
    }

    pub fn perform(action: &Action) -> Result<(), String> {
        match action {
            Action::Move { x, y } => xdotool(vec!["mousemove".into(), x.to_string(), y.to_string()]),
            Action::Click { x, y, button, double } => {
                let b = match button { Button::Left => "1", Button::Middle => "2", Button::Right => "3" };
                let mut args = vec!["mousemove".into(), x.to_string(), y.to_string(), "click".into()];
                if *double { args.extend(["--repeat".into(), "2".into()]); }
                args.push(b.into());
                xdotool(args)
            }
            Action::Drag { x, y, to_x, to_y } => xdotool(vec!["mousemove".into(), x.to_string(), y.to_string(), "mousedown".into(), "1".into(), "mousemove".into(), to_x.to_string(), to_y.to_string(), "mouseup".into(), "1".into()]),
            Action::Scroll { x, amount } => {
                let mut args = Vec::new();
                if let Some((x, y)) = x { args.extend(["mousemove".into(), x.to_string(), y.to_string()]); }
                args.extend(["click".into(), "--repeat".into(), amount.unsigned_abs().to_string(), if *amount < 0 { "5".into() } else { "4".into() }]);
                xdotool(args)
            }
            Action::Type(text) => xdotool(vec!["type".into(), "--delay".into(), "12".into(), "--".into(), text.clone()]),
            Action::Key(keys) => xdotool(vec!["key".into(), keys.iter().map(|k| key_name(k)).collect::<Vec<_>>().join("+")]),
            Action::Wait(_) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_actions_with_scaling() {
        assert_eq!(parse_action(&json!({"action":"click","x":10,"y":20}), 2.0).unwrap(), Action::Click { x: 20, y: 40, button: Button::Left, double: false });
        assert_eq!(parse_action(&json!({"action":"left_click","coordinate":[5,5]}), 1.5).unwrap(), Action::Click { x: 8, y: 8, button: Button::Left, double: false });
        assert_eq!(parse_action(&json!({"action":"key","keys":"Ctrl+C"}), 1.0).unwrap(), Action::Key(vec!["ctrl".into(), "c".into()]));
        assert_eq!(parse_action(&json!({"action":"scroll","amount":-3}), 1.0).unwrap(), Action::Scroll { x: None, amount: -3 });
        assert_eq!(parse_action(&json!({"action":"wait","seconds":0.5}), 1.0).unwrap(), Action::Wait(500));
        assert!(parse_action(&json!({"action":"click"}), 1.0).is_err());
        assert!(parse_action(&json!({"action":"format_disk"}), 1.0).is_err());
        assert_eq!(tool_definition(1280, 720)["function"]["name"], "computer");
    }

    #[test]
    fn downscale_and_png_roundtrip() {
        let (w, h) = (40u32, 20u32);
        let rgb: Vec<u8> = (0..w * h).flat_map(|i| [(i % 256) as u8, 100, 200]).collect();
        let (small, nw, nh, scale) = downscale(&rgb, w, h, 20);
        assert_eq!((nw, nh), (20, 10));
        assert!((scale - 2.0).abs() < 1e-9);
        assert_eq!(small.len(), (20 * 10 * 3) as usize);
        let png = encode_png(&small, nw, nh).unwrap();
        let (back, bw, bh) = decode_png(&png).unwrap();
        assert_eq!((bw, bh), (20, 10));
        assert_eq!(back, small);
        let (same, _, _, s) = downscale(&rgb, w, h, 100);
        assert_eq!(same.len(), rgb.len());
        assert_eq!(s, 1.0);
    }
}
