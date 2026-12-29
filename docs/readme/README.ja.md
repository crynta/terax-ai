<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>高速でターミナル中心のエージェント型開発環境（ADE）。</strong></p>
  <p><a href="https://terax.app">ウェブサイト</a> · <a href="https://terax.app/docs">ドキュメント</a> · <a href="https://github.com/crynta/Terax-website">ウェブサイトのソースコード</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="バージョン" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="ダウンロード" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="プラットフォーム" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ko.md">한국어</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.pl.md">Polski</a> | <a href="README.ru.md">Русский</a> | <a href="README.id.md">Bahasa Indonesia</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax は、複数のコーディングエージェントと同時に作業しながら、コードで何が起きているかを把握し続けるためのオープンソースのターミナルです。Claude Code と Codex はそのままの形で動作し、互いに作業を引き渡すことができ、その変更はターミナルのすぐ横でレビューできます。周辺には、コードエディター、ファイルエクスプローラー、グラフ付きの Git、Pull Request、ウェブプレビュー、自分のキーやローカルモデルで動くアシスタントがあります。Tauri 2、Rust、Solid 2 で構築され、WebGPU で描画するネイティブな Ghostty ターミナルを備えています。ディスク使用量は約 25 MB。テレメトリなし。アカウント不要。

<p align="center">
  <img src="agents.png" alt="中央に Claude Code、左にそれが起動したエージェント、右に行コメントの付いた変更内容" />
</p>
<p align="center"><sub>連携して働くエージェントと、ターミナル横に表示される変更内容</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="ファイルエクスプローラー、ターミナル、コードエディターを並べた画面" /><br/><sub>ファイル、ターミナル、エディターを並べて表示</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="ローカルサイトのウェブプレビューと並んだ Claude Code" /><br/><sub>エージェントが作るものをウェブプレビュー</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="6 種類のテーマを適用した 1 つの Terax ウィンドウ" />
</p>
<p align="center"><sub>16 種類のテーマ、または自作テーマ</sub></p>

## 機能

### エージェント

- すべての Claude Code と Codex のセッションを、プロジェクトごとに検索可能な 1 つの一覧に表示します。別の場所で開始したものも含まれます。ワンクリックで再開できます。
- Claude Code と Codex は互いを本物のセッションとして起動し、作業を引き渡して結果を報告します。どのセッションも開いて引き継げます。ワーカーが、起動元のセッションより多くの権限を持つことはありません。（ネイティブ Windows では未対応です。）
- ベルには、対応が必要なことと、離れている間に起きたことが集まります。
- ウィンドウ下部に、モデル、コンテキスト、プランの利用上限を表示します。
- 1 つの画面で両方をセットアップできます。変更するすべての行を表示し、ボタンを押したときにだけ書き込みます。

### レビュー

- 前回見てからの変更、1 ターン分の変更、未コミットの変更、ブランチ全体の変更を、ターミナルの横で確認できます。
- 作業中のエージェントを追いかけ、書かれていくコードを読めます。
- 行にコメントしてエージェントに送ったり、一部を取り消したり、あるターンの前の状態に戻したりできます。

### ターミナル

- ネイティブの libghostty-vt、WebGPU レンダリング、WebGL フォールバック、バックグラウンドストリーミング
- Kitty グラフィックスプロトコルによるターミナル内の画像表示
- プロンプトでの音声入力。Claude Code では Claude 自身の音声入力機能を使います。
- エディターのように入力できるコマンドブロック（任意）
- `portable-pty` によるネイティブ PTY バックエンド（zsh、bash、pwsh、fish、cmd）
- 分割パネル（水平および垂直）
- インライン検索、リンク検出、True Color
- エクスプローラーやデスクトップからファイルをターミナルへドラッグし、シェルで安全に引用されたパスとして入力
- Windows のタブごとのワークスペース環境（Local またはインストール済みの WSL ディストリビューション）
- Spaces がタブ、作業ディレクトリ、分割レイアウトを次回起動時に復元

### コードエディター

- CodeMirror 6（TS/JS、Rust、Python、Go、C/C++、Java、HTML/CSS、JSON、Markdown など主要言語すべてに対応）
- ローカルモデル対応のインライン AI 自動補完
- AI 編集差分をハンク単位で承認または拒否
- 診断、ナビゲーション、補完、フォーマット、カスタムサーバーに対応したオプトインの言語サーバー
- Markdown のレンダリングと画像、動画、音声、PDF の表示
- Vim モード
- Kanagawa、Catppuccin、Rosé Pine、Everforest、Dracula、Solarized、Nord、Tokyo Night、GitHub、Xcode などの内蔵エディターテーマ

### ソース管理

- ハンクのステージ / アンステージ、コミット（Cmd+Enter / Ctrl+Enter）、上流を認識したプッシュ
- Detached HEAD 状態を含むブランチ表示
- ブランチと worktree の作成、切り替え、削除を 1 か所で実行。独自の作業が残っている worktree が、黙って削除されることはありません。
- 自分の `gh` を通して、Pull Request の閲覧、検索、レビュー、マージと、Issue の閲覧
- 実際のコミットグラフ（マージとブランチのレーン描画）を備えた Git 履歴ペイン
- コミットの検索と絞り込み、リモートのコミットページへの移動

### ファイルエクスプローラー

- Catppuccin アイコンテーマ
- あいまい検索、キーボード操作、インライン名前変更、コンテキスト操作
- ディスク上のファイル変更をリアルタイムに反映
- ファイルや選択範囲を AI サイドパネルへ直接添付

### ウェブプレビュー

- ローカル開発サーバーを自動検出してプレビュータブで開く
- ネイティブ子 WebView による外部 URL のプレビュー

### テーマとカスタマイズ

- 16 種類の内蔵テーマ、またはアプリ内で作る自分のテーマ
- 独自のテーマを作成して共有、またはコミュニティからインポート
- 不透明度とぼかしを調整できる背景画像
- エディターテーマはアプリテーマから独立

### AI

- **BYOK プロバイダー:** OpenAI、Anthropic、Google（Gemini）、Groq、xAI（Grok）、Cerebras、OpenRouter、DeepSeek、Mistral、任意の OpenAI 互換エンドポイント
- **ローカル / オフライン:** LM Studio、MLX、Ollama
- **エージェント型ワークフロー:** 計画、サブエージェント、`TERAX.md` によるプロジェクトメモリ、ファイルの読み取り / 書き込み / 編集 / 複数編集 / grep / glob、承認付き bash、バックグラウンドプロセス
- **コンポーザー:** `#handle` のプロンプトスニペット、`@path` のファイル、音声入力、エクスプローラーや選択範囲からエージェントへの添付
- 独自のシステムプロンプトとツールセットを持つ**カスタムエージェント**
- 複数ステップの作業向けの**プランモード**。実行前に計画を生成して確認します

## インストール

macOS、Windows、Linux 版の Terax は [terax.app](https://terax.app/#download) から入手するか、[最新リリース](https://github.com/crynta/terax-ai/releases/latest)のファイルをダウンロードしてください。Linux ビルドは x86_64 と arm64 向けです。Terax は更新を自分で見つけ、指示があればインストールします。

### Windows の注意事項

- 既定のシェル検出: `pwsh.exe`（PowerShell 7+）-> `powershell.exe`（Windows PowerShell 5.1）-> `cmd.exe`。
- WSL はラップされた子プロセスではなく、第一級のワークスペース環境です。

### Linux の注意事項

- **Arch / AUR:** `yay -S terax-bin`（または `paru` など）。最新版を追跡します。
- **NixOS / Nix:** 公式 flake を使用します。NixOS 以外では `nix profile install github:crynta/terax-ai`、NixOS では flake をインポートし、`inputs.terax.packages.${pkgs.system}.terax` を `environment.systemPackages` に追加します。より簡単な設定には `nixosModules.terax` 出力も利用できます。
- **AppImage:** FUSE が必要です。ない場合は `./Terax_*.AppImage --appimage-extract-and-run` を実行してください。Wayland で描画に問題がある場合は `WEBKIT_DISABLE_DMABUF_RENDERER=1` を試してください。それ以外の場合は、システムの GTK スタックを使う `.deb` / `.rpm` パッケージのほうが、通常は滑らかに動作します。

## AI の設定

1. **Settings > Models and keys** を開きます。
2. プロバイダーを選び API キーを貼り付けます。ローカル推論では LM Studio / MLX / Ollama のエンドポイントを指定します。
3. キーは macOS Keychain または Windows Credential Manager に保管されます。Linux では、自分のユーザーだけが読めるファイルに保存されます。

## ソースからビルド

**前提条件**

- Rust（stable）、https://rustup.rs
- Node 22+ と [pnpm](https://pnpm.io)
- プラットフォームごとの Tauri 前提条件、https://tauri.app/start/prerequisites/
- ネイティブターミナルのプロビジョニング用に、PATH 上の Python 3.12+ と `minisign`。

**実行**

```bash
python3 scripts/provision-native-vt.py  # Windows では python を使用
pnpm install
pnpm tauri dev          # 開発
pnpm tauri build        # 本番バンドル
```

検証済みのネイティブ入力を複数のチェックアウトで共有するには、`TERAX_VT_TOOLS` にプロビジョニング済みの `.tools` ディレクトリを指定します。

**チェック**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # CI と同じ Rust lint
cd src-tauri && cargo nextest run --locked                           # または cargo test --locked
```

## 技術スタック

Tauri 2、Rust、`portable-pty`、Solid 2、TypeScript、Vite、libghostty-vt、CodeMirror 6、Tailwind v4。ワークスペースの状態とアシスタントのランタイムは Rust 側が管理します。

## コントリビューション

Issue と PR を歓迎します！問題の報告、機能提案、Pull Request の送信をお気軽にどうぞ。詳しくは [CONTRIBUTING.md](../../CONTRIBUTING.md) と[アーキテクチャ文書](../README.md)を参照してください。

## コード署名

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Windows ビルドは、[SignPath.io](https://signpath.io) が提供する無料のコード署名証明書で署名されています。証明書は [SignPath Foundation](https://signpath.org) によるものです。

<br clear="left" />

## ライセンス

Terax は Apache-2.0 ライセンスです。依存関係については [Apache License 2.0](../../LICENSE) を参照してください。
