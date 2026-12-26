<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>Environnement de développement agentique (ADE) rapide, axé sur le terminal.</strong></p>
  <p><a href="https://terax.app">Site web</a> · <a href="https://terax.app/docs">Documentation</a> · <a href="https://github.com/crynta/Terax-website">Code source du site</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="version" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="téléchargements" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="plateforme" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.ja.md">日本語</a> | <a href="README.ko.md">한국어</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.pl.md">Polski</a> | <a href="README.ru.md">Русский</a> | <a href="README.id.md">Bahasa Indonesia</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax est un terminal open source pour travailler avec plusieurs agents de programmation à la fois tout en sachant ce qui se passe dans votre code. Claude Code et Codex y tournent tels quels, peuvent se confier du travail, et leurs modifications se relisent juste à côté du terminal. Autour : un éditeur de code, un explorateur de fichiers, Git avec un graphe, les pull requests, un aperçu web et un assistant qui fonctionne avec vos propres clés ou des modèles locaux. Construit avec Tauri 2, Rust et Solid 2, avec un terminal Ghostty natif dessiné par WebGPU. Environ 25 Mo sur le disque. Aucune télémétrie. Aucun compte.

<p align="center">
  <img src="agents.png" alt="Claude Code au milieu, les agents qu'il a lancés à gauche, et ses modifications avec un commentaire sur une ligne à droite" />
</p>
<p align="center"><sub>Des agents qui travaillent ensemble, et leurs modifications à côté du terminal</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="Explorateur de fichiers, terminal et éditeur de code côte à côte" /><br/><sub>Fichiers, terminal et éditeur côte à côte</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code à côté de l'aperçu web d'un site local" /><br/><sub>Aperçu web de ce que l'agent construit</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="Une fenêtre Terax avec six de ses thèmes" />
</p>
<p align="center"><sub>16 thèmes, ou le vôtre</sub></p>

## Fonctionnalités

### Agents

- Toutes les sessions Claude Code et Codex dans une seule liste, par projet, avec recherche. Aussi celles démarrées ailleurs. Un clic les reprend.
- Claude Code et Codex se lancent l'un l'autre comme de vraies sessions, se transmettent du travail et rendent compte. Vous pouvez ouvrir n'importe laquelle et prendre la main. Un worker n'obtient jamais plus de droits que la session qui l'a lancé. (Pas encore sous Windows natif.)
- La cloche rassemble ce qui demande votre attention et ce qui s'est passé pendant votre absence.
- Le modèle, le contexte et les limites de votre abonnement en bas de la fenêtre.
- Un seul écran configure les deux, montre chaque ligne qu'il modifie et n'écrit que lorsque vous appuyez sur le bouton.

### Revue

- Voyez à côté du terminal ce qui a changé depuis votre dernier regard, sur un tour, dans le travail non commité ou sur toute la branche.
- Suivez un agent pendant qu'il travaille et lisez le code à mesure qu'il s'écrit.
- Commentez une ligne et envoyez-la à l'agent, annulez un morceau ou revenez à l'état d'avant un tour.

### Terminal

- libghostty-vt natif avec rendu WebGPU, repli sur WebGL et flux en arrière-plan
- Images dans le terminal, via le protocole graphique Kitty
- Dictée à l'invite. Dans Claude Code, c'est la fonction vocale propre à Claude.
- Blocs de commandes facultatifs avec une saisie proche d'un éditeur
- Backend PTY natif via `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Panneaux divisés (horizontalement et verticalement)
- Recherche intégrée, détection des liens et couleurs vraies
- Glissez des fichiers depuis l'explorateur ou le bureau dans un terminal sous forme de chemins protégés pour le shell
- Environnements de travail par onglet sous Windows (Local ou toute distribution WSL installée)
- Spaces restaure onglets, répertoires de travail et dispositions entre les lancements

### Éditeur de code

- CodeMirror 6 (compatible avec tous les langages courants : TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown, etc.)
- Autocomplétion IA intégrée avec modèles locaux
- Diffs de modifications IA à accepter ou refuser bloc par bloc
- Serveurs de langage facultatifs avec diagnostics, navigation, complétion, formatage et serveurs personnalisés
- Markdown rendu et affichage des images, vidéos, fichiers audio et PDF
- Mode Vim
- Thèmes d'éditeur intégrés dont Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub et Xcode

### Gestion de sources

- Indexer ou désindexer des blocs, valider (Cmd+Enter / Ctrl+Enter) et pousser avec gestion de l'amont
- Affichage des branches, y compris l'état HEAD détaché
- Créez, changez et supprimez branches et worktrees au même endroit. Un worktree qui contient son propre travail n'est jamais supprimé sans avertissement.
- Lisez, cherchez, relisez et fusionnez des pull requests, et lisez les issues, avec votre propre `gh`
- Panneau d'historique Git avec un véritable graphe de commits (couloirs pour les fusions et les branches)
- Recherche et filtrage des commits avec accès à leur page distante

### Explorateur de fichiers

- Thème d'icônes Catppuccin
- Recherche approximative, navigation au clavier, renommage intégré et actions contextuelles
- Mise à jour en direct lorsque les fichiers changent sur le disque
- Ajout direct de fichiers et sélections au panneau latéral IA

### Aperçu web

- Détecte les serveurs locaux et les ouvre dans un onglet d'aperçu
- Aperçu d'URL externes via une vue web enfant native

### Thèmes et personnalisation

- 16 thèmes intégrés, ou le vôtre, construit dans l'application
- Créez vos propres thèmes, partagez-les ou importez ceux de la communauté
- Images de fond avec opacité et flou réglables
- Le thème de l'éditeur est indépendant de celui de l'application

### IA

- **Fournisseurs avec vos propres clés :** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral et tout endpoint compatible OpenAI
- **Local / hors ligne :** LM Studio, MLX, Ollama
- **Flux agentique :** plans, sous-agents, mémoire du projet via `TERAX.md`, lecture / écriture / modification / modifications multiples de fichiers / grep / glob, bash soumis à approbation et processus en arrière-plan
- **Zone de saisie :** extraits de prompt avec `#handle`, fichiers avec `@path`, saisie vocale et envoi à l'agent depuis l'explorateur ou une sélection
- **Agents personnalisés** avec leur propre prompt système et sous-ensemble d'outils
- **Mode plan** pour les tâches en plusieurs étapes, qui génère un plan et demande confirmation avant d'agir

## Installation

Téléchargez Terax pour macOS, Windows et Linux sur [terax.app](https://terax.app/#download), ou prenez un fichier de la [dernière release](https://github.com/crynta/terax-ai/releases/latest). Les builds Linux sont pour x86_64 et arm64. Terax trouve les mises à jour tout seul et les installe quand vous le demandez.

### Notes Windows

- Détection du shell par défaut : `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL est un environnement de travail à part entière, pas un sous-processus encapsulé.

### Notes Linux

- **Arch / AUR :** `yay -S terax-bin` (ou `paru`, etc.). Suit la dernière version.
- **NixOS / Nix :** utilisez le flake officiel avec `nix profile install github:crynta/terax-ai` hors NixOS. Sous NixOS, importez le flake et ajoutez `inputs.terax.packages.${pkgs.system}.terax` à `environment.systemPackages`. La sortie `nixosModules.terax` offre aussi une configuration simplifiée.
- **AppImage :** nécessite FUSE. Sans FUSE : `./Terax_*.AppImage --appimage-extract-and-run`. En cas de défauts d'affichage sous Wayland, essayez `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Sinon, les paquets `.deb` / `.rpm` utilisent la pile GTK du système et sont souvent plus fluides.

## Configurer l'IA

1. Ouvrez **Settings > Models and keys**.
2. Choisissez un fournisseur et collez votre clé API. Pour une inférence locale, indiquez à Terax votre endpoint LM Studio / MLX / Ollama.
3. Les clés sont conservées dans le Keychain de macOS ou le Credential Manager de Windows. Sous Linux, elles sont dans un fichier que seul votre utilisateur peut lire.

## Compiler depuis les sources

**Prérequis**

- Rust (stable), https://rustup.rs
- Node 22+ et [pnpm](https://pnpm.io)
- Prérequis Tauri pour votre plateforme, https://tauri.app/start/prerequisites/
- Python 3.12+ et `minisign` dans le PATH pour le provisionnement du terminal natif.

**Exécution**

```bash
python3 scripts/provision-native-vt.py  # utilisez python sous Windows
pnpm install
pnpm tauri dev          # développement
pnpm tauri build        # paquet de production
```

Pour partager les entrées natives vérifiées entre plusieurs checkouts, définissez `TERAX_VT_TOOLS` sur le répertoire `.tools` provisionné.

**Vérifications**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # lint Rust identique à la CI
cd src-tauri && cargo nextest run --locked                           # ou : cargo test --locked
```

## Technologies

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 et Tailwind v4. Rust détient l'état de l'espace de travail et le runtime de l'assistant.

## Contribuer

Les issues et PR sont les bienvenues ! Signalez des problèmes, proposez des fonctionnalités ou envoyez une pull request. Consultez [CONTRIBUTING.md](../../CONTRIBUTING.md) et la [documentation d'architecture](../README.md) pour plus de détails.

## Signature du code

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Les builds Windows sont signés avec un certificat de signature de code gratuit fourni par [SignPath.io](https://signpath.io), certificat de la [SignPath Foundation](https://signpath.org).

<br clear="left" />

## Licence

Terax est distribué sous licence Apache-2.0. Pour plus d'informations sur nos dépendances, consultez l'[Apache License 2.0](../../LICENSE).
