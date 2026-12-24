MOD 1.1.0 修复“对话无法运行”，并让界面更接近 LocModel 的使用习惯。独立实现、MIT 开源，不含 LocModel 的任何代码、资源，也不含激活或付费功能。

### 下载

| 平台 | 文件 |
| --- | --- |
| Windows 10/11 x64 | `MOD_1.1.0_x64-setup.exe`（安装版）· `MOD.exe`（免安装版，需要 WebView2） |
| Linux x86_64 | `MOD_1.1.0_amd64.deb` · `MOD_1.1.0_amd64.AppImage` |

安装包未做代码签名；不含推理引擎和模型，首次运行在“概览”页安装。

### 修复

- 发送消息时自动加载本地模型；加载进度和错误直接显示在对话里，带下一步按钮
- 本机 / 局域网地址绕过系统代理（Clash、V2Ray 等不再导致本地对话失败）
- 第三方 API 使用系统证书库，连接失败显示完整原因；新增停止按钮
- 设置页语言说明被端口说明覆盖

### 改进

- 引擎安装：找到第一个带匹配资产的 llama.cpp Release 即停止，跳过空 Release
- LocModel 风格界面：对话页模型选择器与新手引导、一行输入工具、全屏 Agent、设置页左侧导航 + 行式布局、概览一句话结论、模型“流畅 / 可用 / 较慢”标注
- 魔搭 ModelScope API 预设与“测试对话”
- CI 增加前端 ↔ Rust 命令绑定检查与前端单元测试

### 已知限制

- Telegram `/agent` 的执行结果暂不回传到 Telegram
- Windows 操作电脑、Vulkan / CUDA 引擎未在真实硬件上验证
- 对口型、音频驱动视频仅通过 ComfyUI 工作流
- HF → GGUF 需要本机 Python 3.9+
- 英文界面为部分覆盖；未包含 Strata / Magnitude 等其他引擎
