# 部署与运行手册

本文说明 MOD 1.0.0 各安装包的系统依赖、首次配置和常见故障。MOD 基于 Tauri 2：窗口由操作系统提供的 WebView 绘制。Windows 使用 Microsoft Edge WebView2 Runtime；Linux 使用 GTK 3 与 WebKitGTK 4.1。

## 安装包

| 平台 | Release 文件 | 说明 |
| --- | --- | --- |
| Windows 10/11 x64 | `MOD_1.0.0_x64-setup.exe` | NSIS 安装向导；缺少 WebView2 时会联网安装微软 Bootstrapper |
| Windows 10/11 x64 | `MOD.exe` | 免安装版，单个可执行文件；需要系统已装 WebView2 Runtime（Windows 11 自带） |
| Linux x86_64 | `MOD_1.0.0_amd64.deb` | `sudo apt install ./MOD_1.0.0_amd64.deb`，会自动拉取 WebKitGTK 等依赖 |
| Linux x86_64 | `MOD_1.0.0_amd64.AppImage` | `chmod +x MOD_1.0.0_amd64.AppImage && ./MOD_1.0.0_amd64.AppImage` |

所有安装包都由 GitHub Actions 在对应系统上构建，未做代码签名，Windows 可能出现 SmartScreen 提示（“更多信息 → 仍要运行”）。

## 首次使用

安装包**不含**推理引擎和模型权重，启动程序也不会默默下载。建议顺序：

1. “概览”→ 检测硬件 → 安装对话引擎 llama.cpp（按显卡选择 CPU / Vulkan / CUDA）；画图 / 视频需另装 stable-diffusion.cpp。已有 `llama-server` 的可在“设置”里直接复用。
2. “模型”→ 从精选目录或 Hugging Face 下载 GGUF，或导入本地文件；国内网络可在“设置 → 模型下载源”选 hf-mirror.com。
3. “运行”→ 选择模型并启动，再打开“对话”。只想用云端模型时，在“设置”添加第三方 API 并在对话页切换模型来源，无需本地引擎。
4. 知识库、MCP、技能、ComfyUI / WebUI、远程访问、Telegram 遥控都在各自页面按需开启，默认关闭。

## 常见问题

- **Windows 窗口空白或提示 WebView2 缺失：** 安装 / 修复 Microsoft WebView2 Evergreen Runtime，或改用 NSIS 安装版。
- **Linux 报 `libwebkit2gtk-4.1.so.0` 等库缺失：** 安装 GTK 3 与 WebKitGTK 4.1（Debian / Ubuntu：`sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0`），或改用 `.deb`。托盘图标需要 `libayatana-appindicator3-1`。
- **Linux 提示 `GLIBC_x.y` 缺失：** 安装包在 Ubuntu 22.04 上构建，更旧的发行版可能不兼容。
- **模型启动失败：** 错误信息会附 llama-server 最近日志（Windows `%TEMP%\MOD\llama-server.log`，Linux `/tmp/MOD/llama-server.log`），常见原因是显存 / 内存不足、模型架构太新需更新引擎、显卡驱动过旧。
- **操作电脑在 Linux 上无效：** 需要 X11 会话和 `xdotool`，以及 `scrot` / `gnome-screenshot` / ImageMagick `import` / `grim` 之一。
- **HF → GGUF 转换失败：** 需要本机 Python 3.9+ 和可用的 pip。

## 验证范围

CI 在 Windows 与 Linux 上运行 Rust 单元测试并完成打包。Vulkan / CUDA 引擎、Windows 操作电脑和真实模型的端到端画图 / 视频生成尚未在真实硬件上验证。
