<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>Быстрая агентная среда разработки (ADE) с упором на терминал.</strong></p>
  <p><a href="https://terax.app">Сайт</a> · <a href="https://terax.app/docs">Документация</a> · <a href="https://github.com/crynta/Terax-website">Исходный код сайта</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="версия" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="загрузки" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="платформа" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ja.md">日本語</a> | <a href="README.ko.md">한국어</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.pl.md">Polski</a> | <a href="README.id.md">Bahasa Indonesia</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax - это терминал с открытым исходным кодом для работы сразу с несколькими агентами программирования, в котором вы по-прежнему знаете, что происходит с вашим кодом. Claude Code и Codex работают в нём как есть, могут передавать друг другу задачи, а их изменения проверяются прямо рядом с терминалом. Вокруг: редактор кода, файловый проводник, Git с графом, pull request, веб-предпросмотр и ассистент, работающий с вашими ключами или локальными моделями. Построен на Tauri 2, Rust и Solid 2, с нативным терминалом Ghostty, который отрисовывается через WebGPU. Около 25 МБ на диске. Без телеметрии. Без учётной записи.

<p align="center">
  <img src="agents.png" alt="Claude Code посередине, слева запущенные им агенты, справа его изменения с комментарием к строке" />
</p>
<p align="center"><sub>Агенты, работающие вместе, и их изменения рядом с терминалом</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="Файловый проводник, терминал и редактор кода рядом" /><br/><sub>Файлы, терминал и редактор рядом</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code рядом с веб-предпросмотром локального сайта" /><br/><sub>Веб-предпросмотр того, что создаёт агент</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="Одно окно Terax в шести его темах" />
</p>
<p align="center"><sub>16 тем или ваша собственная</sub></p>

## Возможности

### Агенты

- Все сессии Claude Code и Codex в одном списке, по проектам, с поиском. В том числе запущенные в другом месте. Один клик продолжает их.
- Claude Code и Codex запускают друг друга как настоящие сессии, передают работу и отчитываются. Любую из них можно открыть и взять управление на себя. Worker никогда не получает больше прав, чем сессия, которая его запустила. (Пока не работает в нативной Windows.)
- Колокольчик собирает то, что требует вашего внимания, и то, что произошло, пока вас не было.
- Модель, контекст и лимиты вашего тарифа в нижней части окна.
- Один экран настраивает обоих, показывает каждую изменяемую строку и записывает только после нажатия кнопки.

### Ревью

- Смотрите рядом с терминалом, что изменилось с прошлого просмотра, за один ход, в незакоммиченных изменениях или во всей ветке.
- Следите за агентом во время работы и читайте код по мере его написания.
- Прокомментируйте строку и отправьте агенту, отмените фрагмент или вернитесь к состоянию до хода.

### Терминал

- Нативный libghostty-vt с рендерингом через WebGPU, запасным вариантом на WebGL и фоновой передачей данных
- Изображения в терминале через графический протокол Kitty
- Диктовка в строке ввода. В Claude Code это собственный голосовой ввод Claude.
- Опциональные блоки команд с вводом как в редакторе
- Нативный PTY-бэкенд через `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Разделение панелей (горизонтальное и вертикальное)
- Встроенный поиск, распознавание ссылок и True Color
- Перетаскивание файлов из проводника или с рабочего стола в терминал как безопасно заключённых в кавычки путей
- Отдельная среда для каждой вкладки в Windows (Local или любой установленный дистрибутив WSL)
- Spaces восстанавливает вкладки, рабочие каталоги и раскладку панелей между запусками

### Редактор кода

- CodeMirror 6 (поддерживает все популярные языки: TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown и другие)
- Встроенное автодополнение ИИ с поддержкой локальных моделей
- Различия правок ИИ с принятием или отклонением по отдельным блокам
- Опциональные языковые серверы с диагностикой, навигацией, дополнением, форматированием и пользовательскими серверами
- Рендеринг Markdown и просмотр изображений, видео, аудио и PDF
- Режим Vim
- Встроенные темы редактора: Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub, Xcode и другие

### Управление исходным кодом

- Индексация и снятие индексации блоков, commit (Cmd+Enter / Ctrl+Enter) и push с учётом upstream
- Отображение веток, включая состояние detached HEAD
- Создание, переключение и удаление веток и worktree в одном месте. Worktree с собственной работой никогда не удаляется без предупреждения.
- Чтение, поиск, ревью и слияние pull request, а также чтение issues через ваш собственный `gh`
- Панель истории Git с настоящим графом коммитов (дорожки слияний и веток)
- Поиск и фильтрация коммитов с переходом на удалённую страницу коммита

### Файловый проводник

- Тема значков Catppuccin
- Нечёткий поиск, навигация с клавиатуры, переименование на месте и контекстные действия
- Обновление в реальном времени при изменении файлов на диске
- Прикрепление файлов и выделений прямо к панели ИИ

### Веб-предпросмотр

- Автоматически находит локальные серверы и открывает их во вкладке предпросмотра
- Показывает внешние URL через нативный дочерний WebView

### Темы и настройка

- 16 встроенных тем или ваша собственная, созданная в приложении
- Создавайте свои темы, делитесь ими или импортируйте из сообщества
- Фоновые изображения с регулируемой прозрачностью и размытием
- Тема редактора не зависит от темы приложения

### ИИ

- **Провайдеры с собственным ключом:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral и любой OpenAI-совместимый endpoint
- **Локально / офлайн:** LM Studio, MLX, Ollama
- **Агентный процесс:** планы, субагенты, память проекта через `TERAX.md`, чтение / запись / правка / множественная правка файлов / grep / glob, bash с подтверждением и фоновые процессы
- **Поле ввода:** фрагменты промптов через `#handle`, файлы через `@path`, голосовой ввод и прикрепление к агенту из проводника или выделения
- **Пользовательские агенты** со своим системным промптом и набором инструментов
- **Режим планирования** для многошаговых задач, который создаёт план и просит подтверждение перед выполнением

## Установка

Скачайте Terax для macOS, Windows и Linux на [terax.app](https://terax.app/#download) или возьмите файл из [последнего релиза](https://github.com/crynta/terax-ai/releases/latest). Сборки для Linux есть под x86_64 и arm64. Terax сам находит обновления и устанавливает их, когда вы разрешите.

### Примечания для Windows

- Определение shell по умолчанию: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL является полноценной рабочей средой, а не обёрнутым подпроцессом.

### Примечания для Linux

- **Arch / AUR:** `yay -S terax-bin` (или `paru` и т. п.). Пакет следует за последним выпуском.
- **NixOS / Nix:** используйте официальный flake. Вне NixOS выполните `nix profile install github:crynta/terax-ai`. В NixOS импортируйте flake и добавьте `inputs.terax.packages.${pkgs.system}.terax` в `environment.systemPackages`. Для более простой настройки доступен также output `nixosModules.terax`.
- **AppImage:** требует FUSE. Без него выполните `./Terax_*.AppImage --appimage-extract-and-run`. При проблемах рендеринга в Wayland попробуйте `WEBKIT_DISABLE_DMABUF_RENDERER=1`. В остальных случаях пакеты `.deb` / `.rpm` используют системный стек GTK и обычно работают плавнее.

## Настройка ИИ

1. Откройте **Settings > Models and keys**.
2. Выберите провайдера и вставьте ключ API. Для локального инференса укажите в Terax endpoint LM Studio / MLX / Ollama.
3. Ключи хранятся в macOS Keychain или Windows Credential Manager. В Linux они лежат в файле, который может прочитать только ваш пользователь.

## Сборка из исходного кода

**Требования**

- Rust (stable), https://rustup.rs
- Node 22+ и [pnpm](https://pnpm.io)
- Требования Tauri для вашей платформы, https://tauri.app/start/prerequisites/
- Python 3.12+ и `minisign` в PATH для подготовки нативного терминала.

**Запуск**

```bash
python3 scripts/provision-native-vt.py  # в Windows используйте python
pnpm install
pnpm tauri dev          # разработка
pnpm tauri build        # производственный пакет
```

Чтобы использовать проверенные нативные входные файлы в нескольких рабочих копиях, укажите в `TERAX_VT_TOOLS` подготовленный каталог `.tools`.

**Проверки**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # Rust lint как в CI
cd src-tauri && cargo nextest run --locked                           # или cargo test --locked
```

## Стек технологий

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 и Tailwind v4. Состоянием рабочего пространства и средой выполнения ассистента управляет Rust.

## Участие в разработке

Issues и PR приветствуются! Сообщайте о проблемах, предлагайте возможности или отправляйте pull request. Подробности находятся в [CONTRIBUTING.md](../../CONTRIBUTING.md) и [документации по архитектуре](../README.md).

## Подпись кода

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Сборки Windows подписываются бесплатным сертификатом подписи кода, предоставленным [SignPath.io](https://signpath.io), сертификат от [SignPath Foundation](https://signpath.org).

<br clear="left" />

## Лицензия

Terax распространяется по лицензии Apache-2.0. Подробнее о наших зависимостях см. в [Apache License 2.0](../../LICENSE).
