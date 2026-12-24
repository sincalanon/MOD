<p align="center">
  <img src="icons/mod-banner.png" alt="MOD" width="720">
</p>

<p align="center">
  <b>在自己电脑上跑大模型、知识库、Agent、画图和视频的本地 AI 工作台</b><br>
  Rust + Tauri 2 + 原生 JS · Windows x64 / Linux x86_64 · MIT 开源
</p>

<p align="center">
  <a href="https://github.com/sincalanon/MOD/releases">下载</a> ·
  <a href="CHANGELOG.md">更新记录</a> ·
  <a href="docs/DEPLOYMENT.md">部署手册</a> ·
  <a href="docs/ARCHITECTURE.md">架构说明</a>
</p>

---

MOD 是一个独立的开源桌面应用。它以 [llama.cpp](https://github.com/ggml-org/llama.cpp)（对话）和 [stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp)（画图与视频）两套官方引擎为核心，再加上第三方 API、知识库（RAG）、MCP、技能、ComfyUI / WebUI 对接、远程访问和模型转换，全部在一个界面里完成，数据默认只留在本机。

功能范围参考了 LocModel 的公开行为，**代码、界面和图标全部独立实现**，不包含 LocModel 的源码、品牌资源，也**不包含任何激活、会员或付费功能**。

## 功能

**引擎与模型**
- 对话引擎 llama.cpp 与媒体引擎 stable-diffusion.cpp 一键安装 / 更新，硬件版本可选 **CPU / Vulkan / CUDA**；只从官方 GitHub Release 下载并逐个校验 SHA-256，安全解包。
- 导入本地 GGUF，搜索并下载 Hugging Face 模型（官方 / hf-mirror.com / 自定义镜像），**精选模型目录**按本机内存推荐。
- 只读扫描 ComfyUI 模型文件夹，复用已有权重。

**对话**
- 本地 OpenAI 兼容 API（默认 `127.0.0.1:8666`），显卡层数、上下文、Flash Attention、KV 量化、额外启动参数、崩溃自动重启、启动失败诊断。
- **模型来源可切换**：本机 llama-server 或任意 OpenAI 兼容的第三方 API（DeepSeek、通义、OpenAI 等）。
- 流式多轮聊天、**Markdown 渲染、代码高亮、KaTeX 公式**、思考过程折叠、图片发给视觉模型（mmproj）、导出对话、**简繁转换**（opencc-js）。
- **角色预设**与 Agent 场景模板（MOD 原创内容）。

**知识库（RAG）**
- 导入 TXT / Markdown / 代码 / CSV / JSON / HTML / DOCX / PPTX / XLSX / PDF，切块后用 BM25（中文二元组）+ 可选嵌入向量混合检索；对话中可作为工具调用。

**Agent 与扩展**
- 在指定工作区内读、搜、写文件和执行命令，危险操作需系统原生确认；可选联网搜索 / 抓取网页。
- **MCP 客户端**：stdio、Streamable HTTP、旧版 HTTP+SSE，配置兼容 Claude Desktop / Cursor 的 `mcpServers`。
- **技能（SKILL.md）**：从文件夹、zip 或 GitHub 链接导入。
- **操作电脑（computer use）**：截屏给多模态模型，再执行鼠标 / 键盘操作（Windows：GDI + SendInput；Linux X11：xdotool）。

**画图与视频**
- 文生图、图生图、参考图改图、Wan 文生视频 / 图生视频（首帧 / 尾帧），可设帧数和种子。
- **外部后端**：导入 ComfyUI「API 格式」工作流（画图、视频、对口型），或对接 Stable Diffusion WebUI（A1111 / Forge）。

**转换与量化**
- GGUF 量化（调用引擎自带 `llama-quantize`）；Hugging Face safetensors → GGUF（调用 llama.cpp 官方转换脚本，需要本机 Python 3.9+）。

**远程访问与自动化**
- 带令牌认证的远程网关：OpenAI 兼容 `/v1/*` API + 手机 / 浏览器网页聊天。
- **Telegram 遥控**、定时提示词任务，结果可推送到 Telegram、Server 酱、PushPlus、钉钉、飞书、Bark 或 Webhook。

**系统**
- 系统托盘、开机自启、CPU / 内存 / NVIDIA 显卡实时监测、对话自动备份、浅色 / 深色外观、中英文界面（英文部分覆盖）、更新检查。

## 与 LocModel 的功能对照

“已具备”表示 MOD 有对应的独立实现，不代表行为与 LocModel 完全一致。

| 功能 | LocModel | MOD v1.1.0 |
| --- | --- | --- |
| 本地对话（llama.cpp）与聊天管理 | 有 | 已具备 |
| 引擎安装更新，CPU / Vulkan / CUDA | 有 | 已具备（官方 Release + SHA-256） |
| 第三方 API 模型来源 | 有 | 已具备 |
| Hugging Face 下载与国内镜像、精选模型 | 有 | 已具备 |
| Markdown / 公式 / 代码高亮 | 有 | 已具备 |
| 简繁转换 | 有 | 已具备 |
| 预设（角色、场景模板） | 有 | 已具备（内容为原创） |
| 知识库 | 有 | 已具备 |
| MCP | 有 | 已具备 |
| 技能（SKILL.md） | 有 | 已具备 |
| Agent 文件 / 命令 / 联网 | 有 | 已具备 |
| Agent 操作电脑 | 有 | 部分：Linux X11 可用；Windows 版已实现但未在真机上验证 |
| 文生图 / 图生图 / 文生视频 / 图生视频 | 有 | 已具备 |
| 对口型、音频驱动视频 | 有 | 部分：仅通过 ComfyUI 工作流 |
| ComfyUI / WebUI 对接 | 有 | 已具备 |
| 模型转换与量化 | 有 | 部分：GGUF 量化已具备；HF → GGUF 需要本机 Python |
| 远程访问（网页聊天 + API） | 有 | 已具备（令牌认证） |
| Telegram 遥控 | 有 | 部分：可聊天；`/agent` 任务的执行结果尚不回传到 Telegram |
| 定时任务与消息推送 | 有 | 已具备 |
| 托盘、开机自启、显卡监测、对话备份 | 有 | 已具备 |
| 多语言界面 | 有 | 部分：英文界面为部分覆盖 |
| Strata / Magnitude 等其他推理引擎 | 有 | 未包含 |
| 激活、会员、付费 | 有 | **不做** |

## 下载安装

在 [Releases](https://github.com/sincalanon/MOD/releases) 下载：

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| Windows 10/11 x64 | `MOD_1.1.0_x64-setup.exe` | NSIS 安装器；缺少 WebView2 时会联网安装 |
| Windows 10/11 x64 | `MOD.exe` | 免安装版（需要系统已有 WebView2） |
| Linux x86_64 | `MOD_1.1.0_amd64.deb` | 需要 WebKitGTK 4.1 |
| Linux x86_64 | `MOD_1.1.0_amd64.AppImage` | 下载后 `chmod +x` 直接运行 |

安装包不含推理引擎和模型权重。首次打开后在“概览”页按三步走：检测硬件 → 安装引擎 → 准备模型。之后在“对话”页点顶部的模型名选一个本地模型（或直接发送，MOD 会自动加载），也可以在“设置 → 第三方 API”里添加 DeepSeek / 通义 / 魔搭 ModelScope 等 API 后直接对话。

**对话出错时**：错误会直接显示在对话里，并给出下一步按钮。常见原因：还没安装引擎或模型（按引导安装）、API Key 或模型名不对（设置里点“测试对话”）、电脑开着系统代理（v1.1 起本机地址已自动绕过代理）。

> 安装包未做代码签名，Windows 可能弹出 SmartScreen 提示。

## 数据位置

| 内容 | Windows | Linux |
| --- | --- | --- |
| 设置、对话、知识库、模型（默认） | `%APPDATA%\com.mod.app` | `~/.local/share/com.mod.app` |
| 引擎 | `%LOCALAPPDATA%\MOD\engines` | `~/.local/share/mod-app/engines` |
| llama-server 日志 | `%TEMP%\MOD\llama-server.log` | `/tmp/MOD/llama-server.log` |

## 命令行

`mod-cli` 提供不依赖界面的引擎管理：

```sh
mod-cli engine status                       # 查看两套引擎状态（不联网）
mod-cli engine latest chat --variant cuda   # 查询官方最新版本（不下载）
mod-cli engine install media --variant vulkan
mod-cli engine update chat
mod-cli ./engine.json                       # 按 JSON 配置直接启动 llama-server
```

## 从源码构建

依赖：Rust stable、Node.js（Tauri CLI）；Linux 还需要 `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev`。

```sh
cargo run --features desktop --bin MOD            # 开发运行桌面版
cargo test --locked --features desktop            # Rust 测试
node --test ui/*.test.js                          # 前端测试
python3 tests/check_invokes.py                    # 前端 invoke() ↔ Rust 命令/参数一致性检查
npx @tauri-apps/cli@2 build --features desktop -- --no-default-features   # 打包
```

推送 `v*` 标签时，GitHub Actions（`.github/workflows/release.yml`）会在 Windows 和 Linux 上测试、打包，并把安装包发布到同名 Release。

## 安全说明

- 引擎只从官方仓库 Release 下载，地址、大小、SHA-256 任一不符即停止。
- 本机 llama-server 只监听 `127.0.0.1`；远程网关需要令牌，接口暴露到公网前请配合 HTTPS 反向代理。
- Agent 的命令和“操作电脑”以当前用户权限运行，工作区不是系统级沙箱，请只交给可信模型并留意确认弹窗。
- 第三方 API Key、推送凭据只保存在本机。

## 已知限制

- Vulkan / CUDA 引擎、Windows 操作电脑尚未在真实 Windows 电脑和显卡上实测。
- 未用真实模型权重做端到端的画图、视频生成验证。
- 定时任务只在应用打开时执行，错过的周期不补跑。
- 见上表中“部分”与“未包含”的条目。

## 许可证

[MIT](LICENSE)。MOD 与 LocModel 没有任何关联。
