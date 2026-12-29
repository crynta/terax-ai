<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>빠른 터미널 중심의 에이전트형 개발 환경(ADE).</strong></p>
  <p><a href="https://terax.app">웹사이트</a> · <a href="https://terax.app/docs">문서</a> · <a href="https://github.com/crynta/Terax-website">웹사이트 소스 코드</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="버전" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="다운로드" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="플랫폼" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ja.md">日本語</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.pl.md">Polski</a> | <a href="README.ru.md">Русский</a> | <a href="README.id.md">Bahasa Indonesia</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax는 여러 코딩 에이전트와 동시에 작업하면서도 코드에서 무슨 일이 일어나는지 계속 파악할 수 있는 오픈 소스 터미널입니다. Claude Code와 Codex는 있는 그대로 실행되고, 서로 작업을 넘길 수 있으며, 그 변경 사항은 터미널 바로 옆에서 검토합니다. 그 주변에는 코드 편집기, 파일 탐색기, 그래프를 갖춘 Git, Pull Request, 웹 미리보기, 그리고 사용자의 키나 로컬 모델로 실행되는 어시스턴트가 있습니다. Tauri 2, Rust, Solid 2로 만들었으며, WebGPU로 그리는 네이티브 Ghostty 터미널을 사용합니다. 디스크 사용량은 약 25 MB입니다. 원격 측정 없음. 계정 필요 없음.

<p align="center">
  <img src="agents.png" alt="가운데에 Claude Code, 왼쪽에 Claude Code가 시작한 에이전트, 오른쪽에 한 줄에 댓글이 달린 변경 사항" />
</p>
<p align="center"><sub>함께 일하는 에이전트와 터미널 옆에 표시되는 변경 사항</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="파일 탐색기, 터미널, 코드 편집기를 나란히 배치한 화면" /><br/><sub>파일, 터미널, 편집기를 나란히</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="로컬 사이트의 웹 미리보기 옆에 있는 Claude Code" /><br/><sub>에이전트가 만드는 결과물의 웹 미리보기</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="여섯 가지 테마를 적용한 하나의 Terax 창" />
</p>
<p align="center"><sub>16가지 테마 또는 직접 만든 테마</sub></p>

## 기능

### 에이전트

- 모든 Claude Code 및 Codex 세션을 프로젝트별로, 검색 가능한 하나의 목록에 표시합니다. 다른 곳에서 시작한 세션도 포함됩니다. 클릭 한 번으로 이어서 작업합니다.
- Claude Code와 Codex는 서로를 실제 세션으로 시작하고, 작업을 넘기고, 결과를 보고합니다. 어느 세션이든 열어서 직접 이어받을 수 있습니다. 워커는 자신을 시작한 세션보다 더 많은 권한을 얻지 않습니다. (네이티브 Windows에서는 아직 지원하지 않습니다.)
- 알림 벨에는 확인이 필요한 일과 자리를 비운 동안 일어난 일이 모입니다.
- 창 하단에 모델, 컨텍스트, 요금제의 사용 한도를 표시합니다.
- 한 화면에서 둘 다 설정하며, 변경하는 모든 줄을 보여 주고, 버튼을 눌러야만 기록합니다.

### 리뷰

- 마지막으로 확인한 이후의 변경, 한 턴의 변경, 커밋하지 않은 변경 또는 브랜치 전체의 변경을 터미널 옆에서 확인합니다.
- 에이전트가 작업하는 동안 따라가며 코드가 작성되는 대로 읽습니다.
- 줄에 댓글을 달아 에이전트에게 보내거나, 일부를 되돌리거나, 특정 턴 이전 상태로 돌아갑니다.

### 터미널

- WebGPU 렌더링, WebGL 폴백, 백그라운드 스트리밍을 지원하는 네이티브 libghostty-vt
- Kitty 그래픽 프로토콜을 통한 터미널 내 이미지 표시
- 프롬프트에서 받아쓰기. Claude Code에서는 Claude 자체의 음성 입력을 사용합니다.
- 편집기처럼 입력하는 선택형 명령 블록
- `portable-pty`를 통한 네이티브 PTY 백엔드(zsh, bash, pwsh, fish, cmd)
- 분할 패널(가로 및 세로)
- 인라인 검색, 링크 감지, 트루 컬러
- 탐색기나 데스크톱의 파일을 터미널로 드래그하면 셸에서 안전하게 인용된 경로로 입력
- Windows의 탭별 워크스페이스 환경(Local 또는 설치된 WSL 배포판)
- Spaces가 탭, 작업 디렉터리, 분할 레이아웃을 다음 실행 시 복원

### 코드 편집기

- CodeMirror 6(TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown 등 모든 주요 언어 지원)
- 로컬 모델을 지원하는 인라인 AI 자동 완성
- AI 편집 차이를 헝크별로 수락하거나 거부
- 진단, 탐색, 완성, 포매팅, 사용자 지정 서버를 제공하는 선택형 언어 서버
- Markdown 렌더링과 이미지, 비디오, 오디오, PDF 보기
- Vim 모드
- Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub, Xcode 등의 내장 편집기 테마

### 소스 제어

- 헝크 스테이지 / 스테이지 해제, 커밋(Cmd+Enter / Ctrl+Enter), 업스트림을 인식하는 푸시
- 분리된 HEAD 상태를 포함한 브랜치 표시
- 브랜치와 worktree를 한곳에서 생성, 전환, 삭제합니다. 자체 작업이 있는 worktree는 알림 없이 삭제되지 않습니다.
- 자신의 `gh`를 통해 Pull Request를 읽고, 검색하고, 리뷰하고, 머지하며, Issue를 읽기
- 실제 커밋 그래프(머지와 브랜치 레인 렌더링)가 있는 Git 히스토리 창
- 커밋 검색 및 필터, 원격 커밋 페이지 열기

### 파일 탐색기

- Catppuccin 아이콘 테마
- 퍼지 검색, 키보드 탐색, 인라인 이름 변경, 컨텍스트 작업
- 디스크에서 파일이 바뀌면 실시간 업데이트
- 파일과 선택 항목을 AI 사이드 패널에 직접 첨부

### 웹 미리보기

- 로컬 개발 서버를 자동 감지해 미리보기 탭에서 열기
- 네이티브 자식 WebView를 통한 외부 URL 미리보기

### 테마와 사용자 지정

- 16가지 내장 테마 또는 앱에서 직접 만든 테마
- 자신만의 테마를 만들어 공유하거나 커뮤니티에서 가져오기
- 불투명도와 블러를 조절할 수 있는 배경 이미지
- 편집기 테마는 앱 테마와 독립적

### AI

- **BYOK 제공자:** OpenAI, Anthropic, Google(Gemini), Groq, xAI(Grok), Cerebras, OpenRouter, DeepSeek, Mistral 및 모든 OpenAI 호환 엔드포인트
- **로컬 / 오프라인:** LM Studio, MLX, Ollama
- **에이전트형 워크플로:** 계획, 하위 에이전트, `TERAX.md`를 통한 프로젝트 메모리, 파일 읽기 / 쓰기 / 편집 / 다중 편집 / grep / glob, 승인형 bash, 백그라운드 프로세스
- **작성기:** `#handle` 프롬프트 스니펫, `@path` 파일, 음성 입력, 탐색기나 선택 항목에서 에이전트로 첨부
- 자체 시스템 프롬프트와 도구 하위 집합을 가진 **사용자 지정 에이전트**
- 여러 단계의 작업을 위한 **계획 모드**. 실행 전에 계획을 만들고 확인합니다

## 설치

macOS, Windows, Linux용 Terax는 [terax.app](https://terax.app/#download)에서 받거나 [최신 릴리스](https://github.com/crynta/terax-ai/releases/latest)의 파일을 내려받으세요. Linux 빌드는 x86_64와 arm64용입니다. Terax는 업데이트를 스스로 찾고, 사용자가 허용하면 설치합니다.

### Windows 참고 사항

- 기본 셸 감지: `pwsh.exe`(PowerShell 7+) -> `powershell.exe`(Windows PowerShell 5.1) -> `cmd.exe`.
- WSL은 래핑된 하위 프로세스가 아니라 완전한 워크스페이스 환경입니다.

### Linux 참고 사항

- **Arch / AUR:** `yay -S terax-bin`(또는 `paru` 등). 최신 릴리스를 추적합니다.
- **NixOS / Nix:** 공식 flake를 사용하세요. NixOS 외부에서는 `nix profile install github:crynta/terax-ai`를 실행합니다. NixOS에서는 flake를 가져오고 `inputs.terax.packages.${pkgs.system}.terax`를 `environment.systemPackages`에 추가합니다. 더 간단한 설정에는 `nixosModules.terax` 출력도 사용할 수 있습니다.
- **AppImage:** FUSE가 필요합니다. 없다면 `./Terax_*.AppImage --appimage-extract-and-run`을 실행하세요. Wayland 렌더링 문제가 있으면 `WEBKIT_DISABLE_DMABUF_RENDERER=1`을 시도하세요. 그 밖의 경우에는 시스템 GTK 스택을 사용하는 `.deb` / `.rpm` 패키지가 보통 더 부드럽습니다.

## AI 설정

1. **Settings > Models and keys**를 엽니다.
2. 제공자를 선택하고 API 키를 붙여 넣습니다. 로컬 추론은 LM Studio / MLX / Ollama 엔드포인트를 지정합니다.
3. 키는 macOS Keychain 또는 Windows Credential Manager에 보관됩니다. Linux에서는 해당 사용자만 읽을 수 있는 파일에 저장됩니다.

## 소스에서 빌드

**필수 항목**

- Rust(stable), https://rustup.rs
- Node 22+와 [pnpm](https://pnpm.io)
- 플랫폼별 Tauri 필수 항목, https://tauri.app/start/prerequisites/
- 네이티브 터미널 프로비저닝을 위해 PATH에 있는 Python 3.12+와 `minisign`.

**실행**

```bash
python3 scripts/provision-native-vt.py  # Windows에서는 python 사용
pnpm install
pnpm tauri dev          # 개발
pnpm tauri build        # 프로덕션 번들
```

검증된 네이티브 입력을 여러 체크아웃에서 공유하려면 `TERAX_VT_TOOLS`를 프로비저닝된 `.tools` 디렉터리로 설정하세요.

**검사**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # CI와 동일한 Rust 린트
cd src-tauri && cargo nextest run --locked                           # 또는 cargo test --locked
```

## 기술 스택

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6, Tailwind v4. 워크스페이스 상태와 어시스턴트 런타임은 Rust가 담당합니다.

## 기여

Issue와 PR을 환영합니다! 문제를 보고하고 기능을 제안하거나 Pull Request를 제출하세요. 자세한 내용은 [CONTRIBUTING.md](../../CONTRIBUTING.md)와 [아키텍처 문서](../README.md)를 참조하세요.

## 코드 서명

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Windows 빌드는 [SignPath.io](https://signpath.io)가 제공하는 무료 코드 서명 인증서로 서명되며, 인증서는 [SignPath Foundation](https://signpath.org)의 것입니다.

<br clear="left" />

## 라이선스

Terax는 Apache-2.0 라이선스를 따릅니다. 종속성에 대한 자세한 내용은 [Apache License 2.0](../../LICENSE)을 참조하세요.
