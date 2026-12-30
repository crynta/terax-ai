<div align="center">
  <img src="public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>

  <p><strong>Fast terminal-first agentic development environment (ADE).</strong></p>
  <p>
    <a href="https://terax.app">Website</a>
    ·
    <a href="https://terax.app/docs">Docs</a>
    ·
    <a href="https://github.com/crynta/Terax-website">Website's source code</a>
  </p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="version" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="downloads" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="platform" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="docs/readme/README.zh-CN.md">简体中文</a> |
  <a href="docs/readme/README.es.md">Español</a> |
  <a href="docs/readme/README.de.md">Deutsch</a> |
  <a href="docs/readme/README.fr.md">Français</a> |
  <a href="docs/readme/README.ja.md">日本語</a> |
  <a href="docs/readme/README.ko.md">한국어</a> |
  <a href="docs/readme/README.pt-BR.md">Português</a> |
  <a href="docs/readme/README.pl.md">Polski</a> |
  <a href="docs/readme/README.ru.md">Русский</a> |
  <a href="docs/readme/README.id.md">Bahasa Indonesia</a> |
  <a href="docs/readme/README.hi.md">हिन्दी</a>
</p>

---

Terax is an open-source terminal for working with several coding agents at once and still knowing what happens in your code. Claude Code and Codex run in it as they are, can hand each other work, and their changes are reviewed right beside the terminal. Around it: a code editor, file explorer, Git with a graph, pull requests, a web preview, and an assistant that runs on your own keys or local models. Built on Tauri 2, Rust and Solid 2, with a native Ghostty terminal drawn by WebGPU. About 25 MB on disk. No telemetry. No account.

<p align="center">
  <img src="docs/readme/agents.png" alt="Claude Code in the middle, the agents it started on the left, and its changes with a comment on a line on the right" />
</p>
<p align="center"><sub>Agents that work together, and their changes beside the terminal</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/readme/editor.png" alt="File explorer, terminal and code editor side by side" /><br/><sub>Files, terminal and editor side by side</sub></td>
    <td align="center" width="50%"><img src="docs/readme/preview.png" alt="Claude Code next to a web preview of a local site" /><br/><sub>Web preview of what the agent builds</sub></td>
  </tr>
</table>

<p align="center">
  <img src="docs/readme/themes.png" alt="One Terax window in six of its themes" />
</p>
<p align="center"><sub>16 themes, or your own</sub></p>

## Features

### Agents

- All Claude Code and Codex sessions in one list, by project, with search. Also the ones started somewhere else. One click continues them.
- Claude Code and Codex start each other as real sessions, hand over work and report back. You can open and take over any of them. A worker never gets more rights than the session that started it. (Not on native Windows yet.)
- The bell collects what needs you and what happened while you were away.
- Model, context and the limits of your plan at the bottom of the window.
- One screen sets up both, shows every line it changes, and writes only when you press the button.

### Review

- See what changed since you last looked, in one turn, uncommitted or on the whole branch, next to the terminal.
- Follow an agent while it works and read the code as it is written.
- Comment on a line and send it to the agent, undo a piece, or go back to before a turn.

### Terminal

- Native libghostty-vt with WebGPU rendering, a WebGL fallback and background streaming
- Pictures in the terminal, through the Kitty graphics protocol
- Dictation at the prompt. In Claude Code it is Claude's own voice.
- Optional command blocks with an editor-like input
- Native PTY backend via `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Split panels (horizontal and vertical)
- Inline search, link detection, true-color
- Drag files from the explorer or desktop into a terminal as shell-safe quoted paths
- Per-tab workspace environments on Windows (Local, or any installed WSL distro)
- Spaces restore tabs, working directories, and split layouts across launches

### Code editor

- CodeMirror 6 (supports all popular languages - TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown, etc.)
- Inline AI autocomplete with local model support
- AI edit diffs, accept or reject hunk by hunk
- Opt-in language server support with diagnostics, navigation, completion, formatting, and custom servers
- Rendered Markdown plus image, video, audio, and PDF viewing
- Vim mode
- Built-in editor themes including Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub, and Xcode

### Source control

- Stage / unstage hunks, commit (Cmd+Enter / Ctrl+Enter), push with upstream awareness
- Branch display including detached HEAD state
- Create, switch and remove branches and worktrees in one place. A worktree with work of its own is never removed silently.
- Read, search, review and merge pull requests, and read issues, through your own `gh`
- Git history pane with a real commit graph (lane rendering for merges and branches)
- Commit search and filter, click through to the remote commit page

### File explorer

- Catppuccin icon theme
- Fuzzy search, keyboard navigation, inline rename, context actions
- Live updates when files change on disk
- Attach files and selections directly to the AI side-panel

### Web preview

- Auto-detects local dev servers and opens them in a preview tab
- External URL preview via a native child webview

### Themes and customization

- 16 built-in themes, or your own, built in the app
- Create your own themes, share them or import from the community
- Background images with adjustable opacity and blur
- Editor theme is independent from the app theme

### AI

- **BYOK providers:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral, plus any OpenAI-compatible endpoint
- **Local / offline:** LM Studio, MLX, Ollama
- **Agentic workflow:** plans, sub-agents, project memory via `TERAX.md`, file read / write / edit / multi-edit / grep / glob, bash with approval gating, background processes
- **Composer:** prompt snippets via `#handle`, files via `@path`, voice input, attach-to-agent from explorer or selection
- **Custom agents** with their own system prompt and tool subset
- **Plan mode** for multi-step work, generates and confirms before doing

## Install

Get Terax for macOS, Windows and Linux on [terax.app](https://terax.app/#download), or take a file from the [latest release](https://github.com/crynta/terax-ai/releases/latest). Linux builds are for x86_64 and arm64. Terax finds updates by itself and installs them when you say so.

### Windows notes

- Default shell detection: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL is a first-class workspace environment, not a wrapped subprocess.

### Linux notes

- **Arch / AUR:** `yay -S terax-bin` (or `paru`, etc.). Tracks the latest release.
- **NixOS / Nix**: use the official flake - `nix profile install github:crynta/terax-ai` (non-NixOS), or import the flake and add `inputs.terax.packages.${pkgs.system}.terax` to `environment.systemPackages` (NixOS). The `nixosModules.terax` output is also available for a simpler setup.
- **AppImage:** needs FUSE. Without it: `./Terax_*.AppImage --appimage-extract-and-run`. On Wayland with rendering glitches, try `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Otherwise the `.deb` / `.rpm` packages link against the system GTK stack and tend to be smoother.

## Configure AI

1. Open **Settings > Models and keys**.
2. Pick a provider and paste your API key. For local inference, point Terax at your LM Studio / MLX / Ollama endpoint.
3. Keys are kept in the macOS Keychain or the Windows Credential Manager. On Linux they are in a file that only your user can read.

### Amazon Bedrock

In **Models and keys**, choose **Add provider > Amazon Bedrock**. Enter
the name of an existing AWS profile, a commercial AWS Region and a
model ID supported by [Bedrock Runtime Chat Completions](https://docs.aws.amazon.com/bedrock/latest/userguide/inference-chat-completions.html).
For example, try `openai.gpt-oss-20b-1:0` in `us-east-1` if your profile
has access. Select the saved model for chat or code completion.

Enter only the profile name in Terax. The desktop app reads the keys
and optional session token from `~/.aws/credentials` or `~/.aws/config`.
SSO, role and process profiles are unsupported. For a Bedrock API key,
use **OpenAI Compatible** with the regional base URL instead.
See [Bedrock setup](docs/architecture/ai-subsystem.md#amazon-bedrock).

## Build from source

**Prerequisites**
- Rust (stable), https://rustup.rs
- Node 22+ and [pnpm](https://pnpm.io)
- Tauri prerequisites for your platform, https://tauri.app/start/prerequisites/
- Python 3.12+ and `minisign` on PATH for native terminal provisioning.

**Run**
```bash
python3 scripts/provision-native-vt.py  # use python on Windows
pnpm install
pnpm tauri dev          # development
pnpm tauri build        # production bundle
```

To share verified native inputs across checkouts, set `TERAX_VT_TOOLS` to the provisioned `.tools` directory.

**Checks**
```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # Rust lint (matches CI)
cd src-tauri && cargo nextest run --locked                           # or: cargo test --locked
```

## Tech stack

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 and Tailwind v4. Rust owns the workspace state and assistant runtime.

## Contributing

Issues and PRs are welcome! Feel free to open issues, suggest features, or submit pull requests. See [CONTRIBUTING.md](CONTRIBUTING.md) and the [architecture docs](docs/README.md) for more details.

## Code signing

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Windows builds are signed with a free code signing certificate provided by [SignPath.io](https://signpath.io), certificate by the [SignPath Foundation](https://signpath.org).

<br clear="left" />

## License

Terax is licensed under the Apache-2.0 License. For more information on our dependencies, see [Apache License 2.0](LICENSE).
