<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>

  <p><strong>快速、终端优先的智能体开发环境（ADE）。</strong></p>

  <p>
    <a href="https://terax.app">网站</a>
    ·
    <a href="https://terax.app/docs">文档</a>
    ·
    <a href="https://github.com/crynta/Terax-website">网站源代码</a>
  </p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="版本" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="下载量" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="平台" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> |
  <a href="README.es.md">Español</a> |
  <a href="README.de.md">Deutsch</a> |
  <a href="README.fr.md">Français</a> |
  <a href="README.ja.md">日本語</a> |
  <a href="README.ko.md">한국어</a> |
  <a href="README.pt-BR.md">Português</a> |
  <a href="README.pl.md">Polski</a> |
  <a href="README.ru.md">Русский</a> |
  <a href="README.id.md">Bahasa Indonesia</a> |
  <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax 是一个开源终端，让你同时与多个编码智能体协作，并且仍然清楚代码里发生了什么。Claude Code 和 Codex 在其中按原样运行，可以互相交接工作，它们的改动就在终端旁边审查。周围还有：代码编辑器、文件浏览器、带提交图的 Git、拉取请求、网页预览，以及使用你自己的密钥或本地模型运行的助手。基于 Tauri 2、Rust 和 Solid 2 构建，原生 Ghostty 终端由 WebGPU 绘制。磁盘占用约 25 MB。无遥测。无需账户。

<p align="center">
  <img src="agents.png" alt="中间是 Claude Code，左侧是它启动的智能体，右侧是它的改动，其中一行带有评论" />
</p>
<p align="center"><sub>协同工作的智能体，改动就在终端旁边</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="文件浏览器、终端和代码编辑器并排显示" /><br/><sub>文件、终端和编辑器并排显示</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code 旁边是本地网站的网页预览" /><br/><sub>用网页预览查看智能体构建的内容</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="同一个 Terax 窗口的六种主题" />
</p>
<p align="center"><sub>16 种主题，或你自己的主题</sub></p>

## 功能

### 智能体

- 所有 Claude Code 和 Codex 会话汇总在一个列表中，按项目分组，支持搜索。在别处启动的会话也包括在内。点击一下即可继续。
- Claude Code 和 Codex 可以把对方作为真正的会话启动，交接工作并汇报结果。任何一个会话你都可以打开并接手。worker 获得的权限永远不会超过启动它的会话。（原生 Windows 上暂不支持。）
- 通知铃铛汇集需要你处理的事项，以及你离开期间发生的事情。
- 窗口底部显示模型、上下文和你订阅套餐的用量限制。
- 一个界面即可完成两者的设置，显示它修改的每一行，并且只在你按下按钮后才写入。

### 审查

- 在终端旁边查看自你上次查看以来、某一轮中、未提交的或整个分支上的改动。
- 跟随智能体的工作过程，在它编写代码的同时阅读代码。
- 对某一行添加评论并发送给智能体、撤销某一处改动，或回到某一轮之前的状态。

### 终端

- 原生 libghostty-vt，支持 WebGPU 渲染、WebGL 回退和后台流式输出
- 通过 Kitty 图形协议在终端中显示图片
- 在提示符处语音听写。在 Claude Code 中使用的是 Claude 自带的语音功能。
- 可选的命令块，提供类似编辑器的输入
- 通过 `portable-pty` 提供原生 PTY 后端（zsh、bash、pwsh、fish、cmd）
- 拆分面板（水平和垂直）
- 内联搜索、链接检测和真彩色
- 将文件从浏览器或桌面拖入终端，自动转换为适合 Shell 的安全引用路径
- Windows 上的逐标签工作区环境（本地或任意已安装的 WSL 发行版）
- Spaces 可跨启动恢复标签、工作目录和拆分布局

### 代码编辑器

- CodeMirror 6（支持所有常用语言，包括 TS/JS、Rust、Python、Go、C/C++、Java、HTML/CSS、JSON、Markdown 等）
- 支持本地模型的内联 AI 自动补全
- AI 编辑差异，可逐块接受或拒绝
- 可选语言服务器支持，提供诊断、导航、补全、格式化和自定义服务器
- 渲染 Markdown，并可查看图片、视频、音频和 PDF
- Vim 模式
- 内置编辑器主题，包括 Kanagawa、Catppuccin、Rosé Pine、Everforest、Dracula、Solarized、Nord、Tokyo Night、GitHub 和 Xcode

### 源代码管理

- 暂存或取消暂存代码块、提交（Cmd+Enter / Ctrl+Enter）、支持感知上游分支的推送
- 分支显示，包括分离 HEAD 状态
- 在一处创建、切换和删除分支与 worktree。包含自身工作内容的 worktree 绝不会被悄悄删除。
- 通过你自己的 `gh` 阅读、搜索、审查和合并拉取请求，并阅读 Issue
- 带真实提交图的 Git 历史面板（为合并和分支渲染轨道）
- 提交搜索与筛选，可点击跳转到远程提交页面

### 文件浏览器

- Catppuccin 图标主题
- 模糊搜索、键盘导航、内联重命名和上下文操作
- 磁盘文件变更时实时更新
- 将文件和选区直接附加到 AI 侧边栏

### 网页预览

- 自动检测本地开发服务器并在预览标签中打开
- 通过原生子 WebView 预览外部 URL

### 主题和自定义

- 16 种内置主题，或在应用内制作你自己的主题
- 创建自己的主题并分享，或从社区导入
- 背景图支持调整不透明度和模糊度
- 编辑器主题独立于应用主题

### AI

- **自带密钥提供商：** OpenAI、Anthropic、Google（Gemini）、Groq、xAI（Grok）、Cerebras、OpenRouter、DeepSeek、Mistral，以及任意兼容 OpenAI 的端点
- **本地 / 离线：** LM Studio、MLX、Ollama
- **智能体工作流：** 计划、子智能体、通过 `TERAX.md` 实现的项目记忆、文件读取 / 写入 / 编辑 / 多处编辑 / grep / glob、需要批准的 bash、后台进程
- **输入区：** 通过 `#handle` 使用提示片段、通过 `@path` 添加文件、语音输入，以及从文件浏览器或选区附加到智能体
- **自定义智能体**，拥有各自的系统提示和工具子集
- **计划模式**用于多步骤工作，在执行前生成计划并请求确认

## 安装

从 [terax.app](https://terax.app/#download) 获取适用于 macOS、Windows 和 Linux 的 Terax，或从[最新版本](https://github.com/crynta/terax-ai/releases/latest)下载文件。Linux 构建支持 x86_64 和 arm64。Terax 会自行发现更新，并在你同意后安装。

### Windows 说明

- 默认 Shell 检测：`pwsh.exe`（PowerShell 7+）-> `powershell.exe`（Windows PowerShell 5.1）-> `cmd.exe`。
- WSL 是一等工作区环境，而不是封装的子进程。

### Linux 说明

- **Arch / AUR：** `yay -S terax-bin`（也可使用 `paru` 等）。它会跟随最新版本。
- **NixOS / Nix：** 使用官方 flake。非 NixOS 运行 `nix profile install github:crynta/terax-ai`；NixOS 可导入 flake，并将 `inputs.terax.packages.${pkgs.system}.terax` 添加到 `environment.systemPackages`。也可以使用 `nixosModules.terax` 输出进行更简单的配置。
- **AppImage：** 需要 FUSE。没有 FUSE 时运行 `./Terax_*.AppImage --appimage-extract-and-run`。如果在 Wayland 上出现渲染问题，请尝试 `WEBKIT_DISABLE_DMABUF_RENDERER=1`。否则，`.deb` / `.rpm` 包会链接系统 GTK 栈，通常更流畅。

## 配置 AI

1. 打开 **Settings > Models and keys**。
2. 选择提供商并粘贴 API 密钥。对于本地推理，将 Terax 指向你的 LM Studio / MLX / Ollama 端点。
3. 密钥保存在 macOS Keychain 或 Windows Credential Manager 中。在 Linux 上，密钥存放在只有你的用户可以读取的文件中。

## 从源代码构建

**前置要求**

- Rust（stable），https://rustup.rs
- Node 22+ 和 [pnpm](https://pnpm.io)
- 适用于你平台的 Tauri 前置要求，https://tauri.app/start/prerequisites/
- PATH 中需要有 Python 3.12+ 和 `minisign`，用于准备原生终端。

**运行**

```bash
python3 scripts/provision-native-vt.py  # Windows 上使用 python
pnpm install
pnpm tauri dev          # 开发
pnpm tauri build        # 生产构建包
```

如需在多个检出目录之间共享已验证的原生输入文件，请将 `TERAX_VT_TOOLS` 设置为已准备好的 `.tools` 目录。

**检查**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # Rust 检查（与 CI 一致）
cd src-tauri && cargo nextest run --locked                           # 或：cargo test --locked
```

## 技术栈

Tauri 2、Rust、`portable-pty`、Solid 2、TypeScript、Vite、libghostty-vt、CodeMirror 6 和 Tailwind v4。工作区状态和助手运行时由 Rust 掌管。

## 贡献

欢迎提交 Issue 和 PR！你可以提出问题、建议功能或提交拉取请求。更多信息请参阅 [CONTRIBUTING.md](../../CONTRIBUTING.md) 和[架构文档](../README.md)。

## 代码签名

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Windows 构建使用 [SignPath.io](https://signpath.io) 提供的免费代码签名证书签名，证书来自 [SignPath Foundation](https://signpath.org)。

<br clear="left" />

## 许可证

Terax 使用 Apache-2.0 许可证。有关我们依赖项的更多信息，请参阅 [Apache License 2.0](../../LICENSE)。
