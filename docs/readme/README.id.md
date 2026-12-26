<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>Lingkungan pengembangan berbasis agen (ADE) yang cepat dan mengutamakan terminal.</strong></p>
  <p><a href="https://terax.app">Situs web</a> · <a href="https://terax.app/docs">Dokumentasi</a> · <a href="https://github.com/crynta/Terax-website">Kode sumber situs web</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="versi" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="unduhan" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="platform" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ja.md">日本語</a> | <a href="README.ko.md">한국어</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.pl.md">Polski</a> | <a href="README.ru.md">Русский</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax adalah terminal sumber terbuka untuk bekerja dengan beberapa agen pemrograman sekaligus dan tetap tahu apa yang terjadi pada kode Anda. Claude Code dan Codex berjalan di dalamnya apa adanya, dapat saling menyerahkan pekerjaan, dan perubahannya ditinjau tepat di samping terminal. Di sekitarnya: editor kode, penjelajah berkas, Git dengan grafik, pull request, pratinjau web, dan asisten yang berjalan dengan kunci Anda sendiri atau model lokal. Dibangun dengan Tauri 2, Rust, dan Solid 2, dengan terminal Ghostty native yang digambar oleh WebGPU. Sekitar 25 MB di disk. Tanpa telemetri. Tanpa akun.

<p align="center">
  <img src="agents.png" alt="Claude Code di tengah, agen yang dijalankannya di kiri, dan perubahannya dengan komentar pada sebuah baris di kanan" />
</p>
<p align="center"><sub>Agen yang bekerja bersama, dan perubahan mereka di samping terminal</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="Penjelajah berkas, terminal, dan editor kode berdampingan" /><br/><sub>Berkas, terminal, dan editor berdampingan</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code di samping pratinjau web sebuah situs lokal" /><br/><sub>Pratinjau web dari apa yang dibangun agen</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="Satu jendela Terax dalam enam temanya" />
</p>
<p align="center"><sub>16 tema, atau tema Anda sendiri</sub></p>

## Fitur

### Agen

- Semua sesi Claude Code dan Codex dalam satu daftar, per proyek, dengan pencarian. Termasuk yang dimulai di tempat lain. Satu klik melanjutkannya.
- Claude Code dan Codex saling menjalankan sebagai sesi sungguhan, menyerahkan pekerjaan, dan melapor balik. Anda dapat membuka dan mengambil alih sesi mana pun. Sebuah worker tidak pernah mendapat hak lebih dari sesi yang menjalankannya. (Belum tersedia di Windows native.)
- Lonceng mengumpulkan hal yang memerlukan Anda dan apa yang terjadi selama Anda pergi.
- Model, konteks, dan batas paket langganan Anda di bagian bawah jendela.
- Satu layar menyiapkan keduanya, menampilkan setiap baris yang diubahnya, dan baru menulis saat Anda menekan tombol.

### Peninjauan

- Lihat di samping terminal apa yang berubah sejak terakhir Anda melihat, dalam satu giliran, yang belum di-commit, atau di seluruh branch.
- Ikuti agen saat ia bekerja dan baca kode saat sedang ditulis.
- Beri komentar pada sebuah baris dan kirim ke agen, batalkan sebagian, atau kembali ke keadaan sebelum suatu giliran.

### Terminal

- libghostty-vt native dengan perenderan WebGPU, cadangan WebGL, dan streaming latar belakang
- Gambar di terminal, melalui protokol grafis Kitty
- Dikte di prompt. Di Claude Code, ini adalah fitur suara milik Claude sendiri.
- Blok perintah opsional dengan masukan seperti editor
- Backend PTY native melalui `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Panel terbagi (horizontal dan vertikal)
- Pencarian inline, deteksi tautan, dan true color
- Seret berkas dari penjelajah atau desktop ke terminal sebagai path yang dikutip secara aman untuk shell
- Lingkungan ruang kerja per tab di Windows (Local atau distribusi WSL apa pun yang terpasang)
- Spaces memulihkan tab, direktori kerja, dan tata letak terbagi pada peluncuran berikutnya

### Editor kode

- CodeMirror 6 (mendukung semua bahasa populer: TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown, dan lainnya)
- Pelengkapan otomatis AI inline dengan dukungan model lokal
- Diff penyuntingan AI yang dapat diterima atau ditolak per bagian
- Dukungan server bahasa opsional dengan diagnostik, navigasi, pelengkapan, pemformatan, dan server kustom
- Markdown terender serta tampilan gambar, video, audio, dan PDF
- Mode Vim
- Tema editor bawaan termasuk Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub, dan Xcode

### Kontrol sumber

- Stage / unstage bagian, commit (Cmd+Enter / Ctrl+Enter), dan push dengan kesadaran upstream
- Tampilan branch termasuk status detached HEAD
- Buat, pindah, dan hapus branch serta worktree di satu tempat. Worktree yang berisi pekerjaannya sendiri tidak pernah dihapus diam-diam.
- Baca, cari, tinjau, dan merge pull request, serta baca issue, melalui `gh` Anda sendiri
- Panel riwayat Git dengan grafik commit nyata (jalur untuk merge dan branch)
- Cari dan filter commit, lalu buka halaman commit remote

### Penjelajah berkas

- Tema ikon Catppuccin
- Pencarian fuzzy, navigasi keyboard, ganti nama inline, dan tindakan kontekstual
- Pembaruan langsung saat berkas berubah di disk
- Lampirkan berkas dan pilihan langsung ke panel samping AI

### Pratinjau web

- Mendeteksi server pengembangan lokal dan membukanya di tab pratinjau
- Pratinjau URL eksternal melalui WebView anak native

### Tema dan kustomisasi

- 16 tema bawaan, atau tema Anda sendiri, yang dibuat di aplikasi
- Buat tema Anda sendiri, bagikan, atau impor dari komunitas
- Gambar latar dengan opasitas dan blur yang dapat disesuaikan
- Tema editor terpisah dari tema aplikasi

### AI

- **Penyedia dengan kunci Anda sendiri:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral, dan endpoint apa pun yang kompatibel dengan OpenAI
- **Lokal / offline:** LM Studio, MLX, Ollama
- **Alur kerja berbasis agen:** rencana, subagen, memori proyek melalui `TERAX.md`, baca / tulis / sunting / multisunting berkas / grep / glob, bash dengan persetujuan, dan proses latar belakang
- **Komposer:** cuplikan prompt melalui `#handle`, berkas melalui `@path`, masukan suara, serta lampirkan ke agen dari penjelajah atau pilihan
- **Agen kustom** dengan prompt sistem dan subset alat sendiri
- **Mode rencana** untuk pekerjaan banyak langkah, yang membuat rencana dan meminta konfirmasi sebelum bertindak

## Instalasi

Dapatkan Terax untuk macOS, Windows, dan Linux di [terax.app](https://terax.app/#download), atau ambil berkas dari [rilis terbaru](https://github.com/crynta/terax-ai/releases/latest). Build Linux tersedia untuk x86_64 dan arm64. Terax menemukan pembaruan sendiri dan memasangnya saat Anda memintanya.

### Catatan Windows

- Deteksi shell default: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL adalah lingkungan ruang kerja kelas utama, bukan subproses yang dibungkus.

### Catatan Linux

- **Arch / AUR:** `yay -S terax-bin` (atau `paru`, dll.). Paket mengikuti rilis terbaru.
- **NixOS / Nix:** gunakan flake resmi. Di luar NixOS, jalankan `nix profile install github:crynta/terax-ai`. Di NixOS, impor flake dan tambahkan `inputs.terax.packages.${pkgs.system}.terax` ke `environment.systemPackages`. Output `nixosModules.terax` juga tersedia untuk pengaturan yang lebih sederhana.
- **AppImage:** memerlukan FUSE. Tanpanya, jalankan `./Terax_*.AppImage --appimage-extract-and-run`. Jika ada masalah perenderan di Wayland, coba `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Selain itu, paket `.deb` / `.rpm` menggunakan stack GTK sistem dan biasanya lebih lancar.

## Konfigurasi AI

1. Buka **Settings > Models and keys**.
2. Pilih penyedia dan tempel kunci API. Untuk inferensi lokal, arahkan Terax ke endpoint LM Studio / MLX / Ollama.
3. Kunci disimpan di macOS Keychain atau Windows Credential Manager. Di Linux, kunci berada dalam berkas yang hanya dapat dibaca oleh pengguna Anda.

## Build dari sumber

**Prasyarat**

- Rust (stable), https://rustup.rs
- Node 22+ dan [pnpm](https://pnpm.io)
- Prasyarat Tauri untuk platform Anda, https://tauri.app/start/prerequisites/
- Python 3.12+ dan `minisign` di PATH untuk penyiapan terminal native.

**Jalankan**

```bash
python3 scripts/provision-native-vt.py  # gunakan python di Windows
pnpm install
pnpm tauri dev          # pengembangan
pnpm tauri build        # paket produksi
```

Untuk berbagi input native terverifikasi antar-checkout, atur `TERAX_VT_TOOLS` ke direktori `.tools` yang sudah disiapkan.

**Pemeriksaan**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # lint Rust seperti CI
cd src-tauri && cargo nextest run --locked                           # atau cargo test --locked
```

## Stack teknologi

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6, dan Tailwind v4. Rust memegang state ruang kerja dan runtime asisten.

## Berkontribusi

Issue dan PR dipersilakan! Laporkan masalah, sarankan fitur, atau kirim pull request. Lihat [CONTRIBUTING.md](../../CONTRIBUTING.md) dan [dokumentasi arsitektur](../README.md) untuk informasi lebih lanjut.

## Penandatanganan kode

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Build Windows ditandatangani dengan sertifikat penandatanganan kode gratis yang disediakan oleh [SignPath.io](https://signpath.io), sertifikat dari [SignPath Foundation](https://signpath.org).

<br clear="left" />

## Lisensi

Terax dilisensikan di bawah Apache-2.0. Untuk informasi tentang dependensi kami, lihat [Apache License 2.0](../../LICENSE).
