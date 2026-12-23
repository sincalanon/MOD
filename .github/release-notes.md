MOD 1.0.0 是首个正式版：一个独立实现、MIT 开源的本地 AI 工作台（Rust + Tauri 2 + 原生 JS），功能范围参考 LocModel，但不含其任何代码、资源，也不含激活或付费功能。

### 下载

| 平台 | 文件 |
| --- | --- |
| Windows 10/11 x64 | `MOD_1.0.0_x64-setup.exe`（安装版）· `MOD.exe`（免安装版，需要 WebView2） |
| Linux x86_64 | `MOD_1.0.0_amd64.deb` · `MOD_1.0.0_amd64.AppImage` |

安装包未做代码签名；不含推理引擎和模型，首次运行在“概览”页安装。

### 主要功能

- llama.cpp / stable-diffusion.cpp 官方引擎一键安装（CPU / Vulkan / CUDA，SHA-256 校验）
- 本地或第三方 OpenAI 兼容 API 对话；Markdown、代码高亮、KaTeX 公式、简繁转换、角色预设、视觉模型
- 知识库（RAG）、MCP 客户端、SKILL.md 技能、Agent（文件 / 命令 / 联网 / 操作电脑）
- 文生图、图生图、文生视频、图生视频；ComfyUI 工作流与 SD WebUI 对接
- GGUF 量化、HF → GGUF 转换、精选模型目录
- 带令牌的远程网关（网页聊天 + API）、Telegram 遥控、定时任务与多渠道推送
- 托盘、开机自启、显卡监测、对话备份、中英文界面

### 已知限制

- Telegram `/agent` 的执行结果暂不回传到 Telegram
- Windows 操作电脑、Vulkan / CUDA 引擎未在真实硬件上验证
- 对口型、音频驱动视频仅通过 ComfyUI 工作流
- HF → GGUF 需要本机 Python 3.9+
- 英文界面为部分覆盖；未包含 Strata / Magnitude 等其他引擎
