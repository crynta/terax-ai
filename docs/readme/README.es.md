<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>

  <p><strong>Entorno de desarrollo con agentes (ADE) rápido y centrado en la terminal.</strong></p>

  <p>
    <a href="https://terax.app">Sitio web</a> ·
    <a href="https://terax.app/docs">Documentación</a> ·
    <a href="https://github.com/crynta/Terax-website">Código fuente del sitio web</a>
  </p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="versión" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="descargas" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="plataforma" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> |
  <a href="README.zh-CN.md">简体中文</a> |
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

Terax es una terminal de código abierto para trabajar con varios agentes de programación a la vez sin dejar de saber qué pasa en tu código. Claude Code y Codex se ejecutan en ella tal como son, pueden pasarse trabajo entre sí y sus cambios se revisan justo al lado de la terminal. A su alrededor: un editor de código, un explorador de archivos, Git con gráfico, pull requests, una vista previa web y un asistente que funciona con tus propias claves o con modelos locales. Construida sobre Tauri 2, Rust y Solid 2, con una terminal Ghostty nativa dibujada con WebGPU. Ocupa unos 25 MB en disco. Sin telemetría. Sin cuenta.

<p align="center">
  <img src="agents.png" alt="Claude Code en el centro, los agentes que inició a la izquierda y sus cambios con un comentario en una línea a la derecha" />
</p>
<p align="center"><sub>Agentes que trabajan juntos, y sus cambios junto a la terminal</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="Explorador de archivos, terminal y editor de código lado a lado" /><br/><sub>Archivos, terminal y editor lado a lado</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code junto a la vista previa web de un sitio local" /><br/><sub>Vista previa web de lo que construye el agente</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="Una ventana de Terax en seis de sus temas" />
</p>
<p align="center"><sub>16 temas, o el tuyo</sub></p>

## Funciones

### Agentes

- Todas las sesiones de Claude Code y Codex en una sola lista, por proyecto, con búsqueda. También las iniciadas en otro lugar. Un clic las reanuda.
- Claude Code y Codex se inician entre sí como sesiones reales, se pasan trabajo e informan del resultado. Puedes abrir cualquiera de ellas y tomar el control. Un worker nunca recibe más permisos que la sesión que lo inició. (Todavía no en Windows nativo.)
- La campana reúne lo que requiere tu atención y lo que pasó mientras no estabas.
- Modelo, contexto y los límites de tu plan en la parte inferior de la ventana.
- Una sola pantalla configura ambos, muestra cada línea que cambia y solo escribe cuando pulsas el botón.

### Revisión

- Mira junto a la terminal qué ha cambiado desde la última vez que miraste, en un turno, sin commit o en toda la rama.
- Sigue a un agente mientras trabaja y lee el código a medida que se escribe.
- Comenta una línea y envíasela al agente, deshaz un fragmento o vuelve al estado anterior a un turno.

### Terminal

- libghostty-vt nativo con renderizado WebGPU, WebGL como alternativa y transmisión en segundo plano
- Imágenes en la terminal mediante el protocolo gráfico de Kitty
- Dictado en el prompt. En Claude Code se usa la función de voz propia de Claude.
- Bloques de comandos opcionales con una entrada similar a un editor
- Backend PTY nativo mediante `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Paneles divididos (horizontal y vertical)
- Búsqueda integrada, detección de enlaces y color verdadero
- Arrastra archivos desde el explorador o el escritorio a una terminal como rutas entrecomilladas seguras para el shell
- Entornos de espacio de trabajo por pestaña en Windows (Local o cualquier distribución WSL instalada)
- Spaces restaura pestañas, directorios de trabajo y diseños divididos entre sesiones

### Editor de código

- CodeMirror 6 (compatible con todos los lenguajes populares: TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown, etc.)
- Autocompletado de IA integrado con soporte para modelos locales
- Diferencias de edición de IA, aceptables o rechazables bloque por bloque
- Compatibilidad opcional con servidores de lenguaje, diagnósticos, navegación, autocompletado, formato y servidores personalizados
- Markdown renderizado y visualización de imágenes, vídeo, audio y PDF
- Modo Vim
- Temas de editor integrados como Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub y Xcode

### Control de código fuente

- Preparar o retirar bloques, confirmar (Cmd+Enter / Ctrl+Enter) y enviar con conocimiento de la rama remota
- Visualización de ramas, incluido el estado HEAD separado
- Crea, cambia y elimina ramas y worktrees en un solo lugar. Un worktree con trabajo propio nunca se elimina sin avisar.
- Lee, busca, revisa y fusiona pull requests, y lee issues, a través de tu propio `gh`
- Panel de historial de Git con un gráfico real de commits (carriles para fusiones y ramas)
- Búsqueda y filtro de commits, con acceso a la página del commit remoto

### Explorador de archivos

- Tema de iconos Catppuccin
- Búsqueda difusa, navegación por teclado, cambio de nombre integrado y acciones contextuales
- Actualizaciones en directo cuando cambian los archivos en disco
- Adjunta archivos y selecciones directamente al panel lateral de IA

### Vista previa web

- Detecta servidores de desarrollo locales y los abre en una pestaña de vista previa
- Vista previa de URL externas mediante una vista web secundaria nativa

### Temas y personalización

- 16 temas integrados, o el tuyo, creado en la aplicación
- Crea tus propios temas, compártelos o importa los de la comunidad
- Imágenes de fondo con opacidad y desenfoque ajustables
- El tema del editor es independiente del tema de la aplicación

### IA

- **Proveedores con tu propia clave:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral y cualquier endpoint compatible con OpenAI
- **Local / sin conexión:** LM Studio, MLX, Ollama
- **Flujo con agentes:** planes, subagentes, memoria de proyecto mediante `TERAX.md`, lectura / escritura / edición / edición múltiple de archivos / grep / glob, bash con aprobación y procesos en segundo plano
- **Compositor:** fragmentos de prompt con `#handle`, archivos con `@path`, entrada de voz y adjuntos al agente desde el explorador o una selección
- **Agentes personalizados** con su propio prompt de sistema y subconjunto de herramientas
- **Modo de planificación** para trabajo de varios pasos, que genera un plan y pide confirmación antes de actuar

## Instalación

Consigue Terax para macOS, Windows y Linux en [terax.app](https://terax.app/#download), o descarga un archivo de la [última versión](https://github.com/crynta/terax-ai/releases/latest). Las compilaciones de Linux son para x86_64 y arm64. Terax busca las actualizaciones por sí mismo y las instala cuando tú lo indicas.

### Notas para Windows

- Detección predeterminada del shell: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL es un entorno de espacio de trabajo de primera clase, no un subproceso encapsulado.

### Notas para Linux

- **Arch / AUR:** `yay -S terax-bin` (o `paru`, etc.). Sigue la versión más reciente.
- **NixOS / Nix:** usa el flake oficial: `nix profile install github:crynta/terax-ai` en sistemas que no sean NixOS, o importa el flake y añade `inputs.terax.packages.${pkgs.system}.terax` a `environment.systemPackages` en NixOS. También está disponible la salida `nixosModules.terax` para una configuración más sencilla.
- **AppImage:** requiere FUSE. Sin FUSE: `./Terax_*.AppImage --appimage-extract-and-run`. Si hay problemas de renderizado en Wayland, prueba `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Por lo demás, los paquetes `.deb` / `.rpm` enlazan con la pila GTK del sistema y suelen funcionar con mayor fluidez.

## Configurar la IA

1. Abre **Settings > Models and keys**.
2. Elige un proveedor y pega tu clave API. Para inferencia local, apunta Terax a tu endpoint de LM Studio / MLX / Ollama.
3. Las claves se guardan en el Keychain de macOS o en el Credential Manager de Windows. En Linux están en un archivo que solo tu usuario puede leer.

## Compilar desde el código fuente

**Requisitos previos**

- Rust (stable), https://rustup.rs
- Node 22+ y [pnpm](https://pnpm.io)
- Requisitos previos de Tauri para tu plataforma, https://tauri.app/start/prerequisites/
- Python 3.12+ y `minisign` en el PATH para el aprovisionamiento de la terminal nativa.

**Ejecutar**

```bash
python3 scripts/provision-native-vt.py  # usa python en Windows
pnpm install
pnpm tauri dev          # desarrollo
pnpm tauri build        # paquete de producción
```

Para compartir las entradas nativas verificadas entre varios checkouts, define `TERAX_VT_TOOLS` con la ruta del directorio `.tools` aprovisionado.

**Comprobaciones**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # lint de Rust (igual que CI)
cd src-tauri && cargo nextest run --locked                           # o: cargo test --locked
```

## Tecnologías

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 y Tailwind v4. Rust gestiona el estado del espacio de trabajo y el runtime del asistente.

## Contribuir

¡Se aceptan issues y PR! Puedes informar de problemas, sugerir funciones o enviar pull requests. Consulta [CONTRIBUTING.md](../../CONTRIBUTING.md) y la [documentación de arquitectura](../README.md) para obtener más información.

## Firma de código

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Las compilaciones de Windows se firman con un certificado gratuito de firma de código proporcionado por [SignPath.io](https://signpath.io), certificado de la [SignPath Foundation](https://signpath.org).

<br clear="left" />

## Licencia

Terax se distribuye bajo la licencia Apache-2.0. Para más información sobre nuestras dependencias, consulta [Apache License 2.0](../../LICENSE).
