<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>Szybkie, terminalowe środowisko programistyczne do pracy z agentami (ADE).</strong></p>
  <p><a href="https://terax.app">Strona</a> · <a href="https://terax.app/docs">Dokumentacja</a> · <a href="https://github.com/crynta/Terax-website">Kod źródłowy strony</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="wersja" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="pobrania" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="platforma" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ja.md">日本語</a> | <a href="README.ko.md">한국어</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.ru.md">Русский</a> | <a href="README.id.md">Bahasa Indonesia</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax to otwartoźródłowy terminal do pracy z kilkoma agentami programistycznymi naraz, w którym nadal wiesz, co dzieje się w Twoim kodzie. Claude Code i Codex działają w nim tak, jak są, mogą przekazywać sobie pracę, a ich zmiany przeglądasz tuż obok terminala. Do tego: edytor kodu, eksplorator plików, Git z grafem, pull requesty, podgląd stron i asystent działający na własnych kluczach lub modelach lokalnych. Zbudowany na Tauri 2, Rust i Solid 2, z natywnym terminalem Ghostty rysowanym przez WebGPU. Około 25 MB na dysku. Bez telemetrii. Bez konta.

<p align="center">
  <img src="agents.png" alt="Claude Code pośrodku, po lewej uruchomione przez niego agenty, a po prawej jego zmiany z komentarzem przy wierszu" />
</p>
<p align="center"><sub>Agenty, które pracują razem, i ich zmiany obok terminala</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="Eksplorator plików, terminal i edytor kodu obok siebie" /><br/><sub>Pliki, terminal i edytor obok siebie</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code obok podglądu lokalnej strony" /><br/><sub>Podgląd tego, co buduje agent</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="Jedno okno Terax w sześciu jego motywach" />
</p>
<p align="center"><sub>16 motywów albo własny</sub></p>

## Funkcje

### Agenty

- Wszystkie sesje Claude Code i Codex na jednej liście, według projektów, z wyszukiwaniem. Także te uruchomione gdzie indziej. Jedno kliknięcie je wznawia.
- Claude Code i Codex uruchamiają się nawzajem jako prawdziwe sesje, przekazują sobie pracę i zdają z niej raport. Każdą z nich możesz otworzyć i przejąć. Worker nigdy nie dostaje większych uprawnień niż sesja, która go uruchomiła. (Jeszcze nie w natywnym Windows.)
- Dzwonek zbiera to, co wymaga Twojej uwagi, i to, co wydarzyło się pod Twoją nieobecność.
- Model, kontekst i limity Twojego planu na dole okna.
- Jeden ekran konfiguruje oba, pokazuje każdy wiersz, który zmienia, i zapisuje dopiero po naciśnięciu przycisku.

### Przegląd zmian

- Zobacz obok terminala, co zmieniło się od ostatniego razu, w jednej turze, w niezacommitowanych zmianach lub na całej gałęzi.
- Śledź agenta podczas pracy i czytaj kod w miarę jego powstawania.
- Skomentuj wiersz i wyślij go agentowi, cofnij fragment albo wróć do stanu sprzed tury.

### Terminal

- Natywne libghostty-vt z renderowaniem WebGPU, zapasowym WebGL i strumieniowaniem w tle
- Obrazy w terminalu przez protokół graficzny Kitty
- Dyktowanie w wierszu poleceń. W Claude Code to własna obsługa głosu Claude.
- Opcjonalne bloki poleceń z wprowadzaniem jak w edytorze
- Natywny backend PTY przez `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Dzielone panele (poziomo i pionowo)
- Wyszukiwanie w wierszu, wykrywanie linków i pełna paleta kolorów
- Przeciąganie plików z eksploratora lub pulpitu do terminala jako bezpiecznie cytowanych ścieżek powłoki
- Środowiska obszaru roboczego na kartę w Windows (Local lub dowolna zainstalowana dystrybucja WSL)
- Spaces przywraca karty, katalogi robocze i układy paneli między uruchomieniami

### Edytor kodu

- CodeMirror 6 (obsługuje wszystkie popularne języki: TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown itd.)
- Uzupełnianie kodu przez AI z obsługą modeli lokalnych
- Różnice zmian AI akceptowane lub odrzucane fragment po fragmencie
- Opcjonalne serwery językowe z diagnostyką, nawigacją, uzupełnianiem, formatowaniem i własnymi serwerami
- Renderowany Markdown oraz podgląd obrazów, wideo, audio i PDF
- Tryb Vim
- Wbudowane motywy edytora, między innymi Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub i Xcode

### Kontrola źródeł

- Dodawanie i usuwanie fragmentów ze stage, commit (Cmd+Enter / Ctrl+Enter) i push ze świadomością upstreamu
- Widok gałęzi, także w stanie detached HEAD
- Tworzenie, przełączanie i usuwanie gałęzi i worktree w jednym miejscu. Worktree z własną pracą nigdy nie jest usuwany po cichu.
- Czytanie, wyszukiwanie, przegląd i scalanie pull requestów oraz czytanie issues przez Twoje własne `gh`
- Panel historii Git z prawdziwym grafem commitów (tory dla scaleń i gałęzi)
- Wyszukiwanie i filtrowanie commitów oraz przejście do ich stron zdalnych

### Eksplorator plików

- Motyw ikon Catppuccin
- Wyszukiwanie rozmyte, nawigacja klawiaturą, zmiana nazwy w miejscu i akcje kontekstowe
- Aktualizacja na żywo po zmianie plików na dysku
- Dołączanie plików i zaznaczeń bezpośrednio do panelu AI

### Podgląd stron

- Automatyczne wykrywanie lokalnych serwerów i otwieranie ich na karcie podglądu
- Podgląd zewnętrznych URL w natywnym podrzędnym WebView

### Motywy i personalizacja

- 16 wbudowanych motywów albo własny, stworzony w aplikacji
- Twórz własne motywy, udostępniaj je lub importuj od społeczności
- Obrazy tła z regulowaną przezroczystością i rozmyciem
- Motyw edytora jest niezależny od motywu aplikacji

### AI

- **Dostawcy z własnym kluczem:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral i dowolny endpoint zgodny z OpenAI
- **Lokalnie / offline:** LM Studio, MLX, Ollama
- **Agentowy przepływ pracy:** plany, podagenci, pamięć projektu przez `TERAX.md`, odczyt / zapis / edycja / wielokrotna edycja plików / grep / glob, bash wymagający zgody i procesy w tle
- **Pole wprowadzania:** fragmenty promptów przez `#handle`, pliki przez `@path`, wejście głosowe i dołączanie do agenta z eksploratora lub zaznaczenia
- **Własne agenty** z osobnym promptem systemowym i zestawem narzędzi
- **Tryb planowania** do zadań wieloetapowych, który tworzy plan i prosi o potwierdzenie przed działaniem

## Instalacja

Pobierz Terax dla macOS, Windows i Linux ze strony [terax.app](https://terax.app/#download) albo weź plik z [najnowszego wydania](https://github.com/crynta/terax-ai/releases/latest). Wersje dla Linux są na x86_64 i arm64. Terax sam znajduje aktualizacje i instaluje je, gdy mu na to pozwolisz.

### Uwagi dla Windows

- Domyślne wykrywanie powłoki: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL jest pełnoprawnym środowiskiem obszaru roboczego, a nie opakowanym podprocesem.

### Uwagi dla Linux

- **Arch / AUR:** `yay -S terax-bin` (lub `paru` itp.). Pakiet śledzi najnowsze wydanie.
- **NixOS / Nix:** użyj oficjalnego flake. Poza NixOS uruchom `nix profile install github:crynta/terax-ai`. W NixOS zaimportuj flake i dodaj `inputs.terax.packages.${pkgs.system}.terax` do `environment.systemPackages`. Dostępne jest też wyjście `nixosModules.terax` dla prostszej konfiguracji.
- **AppImage:** wymaga FUSE. Bez niego uruchom `./Terax_*.AppImage --appimage-extract-and-run`. Przy błędach renderowania w Wayland spróbuj `WEBKIT_DISABLE_DMABUF_RENDERER=1`. W przeciwnym razie pakiety `.deb` / `.rpm` korzystają z systemowego GTK i zwykle działają płynniej.

## Konfiguracja AI

1. Otwórz **Settings > Models and keys**.
2. Wybierz dostawcę i wklej klucz API. Dla lokalnego wnioskowania wskaż w Terax endpoint LM Studio / MLX / Ollama.
3. Klucze są przechowywane w macOS Keychain lub Windows Credential Manager. W Linux znajdują się w pliku, który może odczytać tylko Twój użytkownik.

## Budowanie ze źródeł

**Wymagania**

- Rust (stable), https://rustup.rs
- Node 22+ i [pnpm](https://pnpm.io)
- Wymagania Tauri dla platformy, https://tauri.app/start/prerequisites/
- Python 3.12+ i `minisign` w PATH do przygotowania natywnego terminala.

**Uruchamianie**

```bash
python3 scripts/provision-native-vt.py  # w Windows użyj python
pnpm install
pnpm tauri dev          # środowisko deweloperskie
pnpm tauri build        # pakiet produkcyjny
```

Aby współdzielić zweryfikowane natywne pliki wejściowe między checkoutami, ustaw `TERAX_VT_TOOLS` na przygotowany katalog `.tools`.

**Kontrole**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # lint Rust zgodny z CI
cd src-tauri && cargo nextest run --locked                           # lub cargo test --locked
```

## Stos technologiczny

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 i Tailwind v4. Stan obszaru roboczego i środowisko uruchomieniowe asystenta należą do części w Rust.

## Współtworzenie

Zgłoszenia i PR są mile widziane! Zgłaszaj problemy, proponuj funkcje lub wysyłaj pull requesty. Więcej informacji zawierają [CONTRIBUTING.md](../../CONTRIBUTING.md) i [dokumentacja architektury](../README.md).

## Podpisywanie kodu

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Wersje dla Windows są podpisane bezpłatnym certyfikatem do podpisywania kodu dostarczanym przez [SignPath.io](https://signpath.io), certyfikat od [SignPath Foundation](https://signpath.org).

<br clear="left" />

## Licencja

Terax jest objęty licencją Apache-2.0. Więcej informacji o naszych zależnościach znajdziesz w [Apache License 2.0](../../LICENSE).
