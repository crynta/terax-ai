<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>Ambiente de desenvolvimento com agentes (ADE) rápido e focado no terminal.</strong></p>
  <p><a href="https://terax.app">Site</a> · <a href="https://terax.app/docs">Documentação</a> · <a href="https://github.com/crynta/Terax-website">Código-fonte do site</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="versão" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="downloads" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="plataforma" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ja.md">日本語</a> | <a href="README.ko.md">한국어</a> | <a href="README.pl.md">Polski</a> | <a href="README.ru.md">Русский</a> | <a href="README.id.md">Bahasa Indonesia</a> | <a href="README.hi.md">हिन्दी</a>
</p>

---

Terax é um terminal de código aberto para trabalhar com vários agentes de programação ao mesmo tempo e ainda saber o que acontece no seu código. Claude Code e Codex rodam nele como são, podem passar trabalho um ao outro, e suas alterações são revisadas bem ao lado do terminal. Ao redor: um editor de código, um explorador de arquivos, Git com gráfico, pull requests, uma visualização web e um assistente que funciona com suas próprias chaves ou modelos locais. Criado com Tauri 2, Rust e Solid 2, com um terminal Ghostty nativo desenhado com WebGPU. Cerca de 25 MB em disco. Sem telemetria. Sem conta.

<p align="center">
  <img src="agents.png" alt="Claude Code no meio, os agentes que ele iniciou à esquerda e suas alterações com um comentário em uma linha à direita" />
</p>
<p align="center"><sub>Agentes que trabalham juntos, e suas alterações ao lado do terminal</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="Explorador de arquivos, terminal e editor de código lado a lado" /><br/><sub>Arquivos, terminal e editor lado a lado</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="Claude Code ao lado da visualização web de um site local" /><br/><sub>Visualização web do que o agente constrói</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="Uma janela do Terax em seis de seus temas" />
</p>
<p align="center"><sub>16 temas, ou o seu</sub></p>

## Recursos

### Agentes

- Todas as sessões do Claude Code e do Codex em uma lista, por projeto, com busca. Também as iniciadas em outro lugar. Um clique as retoma.
- Claude Code e Codex iniciam um ao outro como sessões reais, passam trabalho e reportam o resultado. Você pode abrir qualquer uma delas e assumir o controle. Um worker nunca recebe mais permissões do que a sessão que o iniciou. (Ainda não no Windows nativo.)
- O sino reúne o que precisa de você e o que aconteceu enquanto você estava fora.
- Modelo, contexto e os limites do seu plano na parte inferior da janela.
- Uma única tela configura os dois, mostra cada linha que altera e só grava quando você aperta o botão.

### Revisão

- Veja ao lado do terminal o que mudou desde a última vez que você olhou, em um turno, sem commit ou na branch inteira.
- Acompanhe um agente enquanto ele trabalha e leia o código à medida que é escrito.
- Comente uma linha e envie ao agente, desfaça um trecho ou volte ao estado anterior a um turno.

### Terminal

- libghostty-vt nativo com renderização WebGPU, WebGL como alternativa e transmissão em segundo plano
- Imagens no terminal, pelo protocolo gráfico do Kitty
- Ditado no prompt. No Claude Code, é o recurso de voz do próprio Claude.
- Blocos de comando opcionais com uma entrada semelhante a um editor
- Backend PTY nativo via `portable-pty` (zsh, bash, pwsh, fish, cmd)
- Painéis divididos (horizontal e vertical)
- Busca integrada, detecção de links e cores reais
- Arraste arquivos do explorador ou da área de trabalho para um terminal como caminhos com escape seguro para o shell
- Ambientes de workspace por aba no Windows (Local ou qualquer distribuição WSL instalada)
- Spaces restaura abas, diretórios de trabalho e layouts divididos entre inicializações

### Editor de código

- CodeMirror 6 (compatível com todas as linguagens populares: TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown etc.)
- Autocompletar por IA com suporte a modelos locais
- Diffs de edição por IA aceitos ou rejeitados bloco por bloco
- Servidores de linguagem opcionais com diagnósticos, navegação, conclusão, formatação e servidores personalizados
- Markdown renderizado e visualização de imagens, vídeos, áudio e PDF
- Modo Vim
- Temas de editor integrados como Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub e Xcode

### Controle de versão

- Adicionar ou remover blocos do stage, fazer commit (Cmd+Enter / Ctrl+Enter) e push com reconhecimento do upstream
- Exibição de branches, incluindo HEAD destacado
- Crie, troque e remova branches e worktrees em um só lugar. Um worktree com trabalho próprio nunca é removido sem aviso.
- Leia, busque, revise e faça merge de pull requests, e leia issues, pelo seu próprio `gh`
- Painel de histórico Git com um gráfico real de commits (trilhas para merges e branches)
- Busca e filtro de commits com acesso à página remota do commit

### Explorador de arquivos

- Tema de ícones Catppuccin
- Busca aproximada, navegação por teclado, renomeação integrada e ações de contexto
- Atualizações ao vivo quando arquivos mudam no disco
- Anexe arquivos e seleções diretamente ao painel de IA

### Visualização web

- Detecta servidores locais e os abre em uma aba de visualização
- Visualiza URLs externas por uma webview filha nativa

### Temas e personalização

- 16 temas integrados, ou o seu, criado no aplicativo
- Crie seus próprios temas, compartilhe-os ou importe da comunidade
- Imagens de fundo com opacidade e desfoque ajustáveis
- O tema do editor é independente do tema do aplicativo

### IA

- **Provedores com sua própria chave:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral e qualquer endpoint compatível com OpenAI
- **Local / offline:** LM Studio, MLX, Ollama
- **Fluxo com agentes:** planos, subagentes, memória do projeto via `TERAX.md`, leitura / escrita / edição / multiedição de arquivos / grep / glob, bash com aprovação e processos em segundo plano
- **Compositor:** trechos de prompt com `#handle`, arquivos com `@path`, entrada de voz e anexos ao agente a partir do explorador ou da seleção
- **Agentes personalizados** com prompt de sistema e subconjunto de ferramentas próprios
- **Modo de planejamento** para tarefas de várias etapas, que gera um plano e pede confirmação antes de agir

## Instalação

Baixe o Terax para macOS, Windows e Linux em [terax.app](https://terax.app/#download), ou pegue um arquivo da [versão mais recente](https://github.com/crynta/terax-ai/releases/latest). As builds para Linux são para x86_64 e arm64. O Terax encontra as atualizações sozinho e as instala quando você mandar.

### Notas para Windows

- Detecção do shell padrão: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`.
- WSL é um ambiente de workspace de primeira classe, não um subprocesso encapsulado.

### Notas para Linux

- **Arch / AUR:** `yay -S terax-bin` (ou `paru` etc.). Acompanha a versão mais recente.
- **NixOS / Nix:** use o flake oficial com `nix profile install github:crynta/terax-ai` fora do NixOS. No NixOS, importe o flake e adicione `inputs.terax.packages.${pkgs.system}.terax` a `environment.systemPackages`. A saída `nixosModules.terax` também oferece uma configuração simplificada.
- **AppImage:** requer FUSE. Sem ele: `./Terax_*.AppImage --appimage-extract-and-run`. Em caso de falhas de renderização no Wayland, tente `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Caso contrário, os pacotes `.deb` / `.rpm` usam a pilha GTK do sistema e costumam ser mais suaves.

## Configurar a IA

1. Abra **Settings > Models and keys**.
2. Escolha um provedor e cole sua chave de API. Para inferência local, aponte o Terax para o endpoint do LM Studio / MLX / Ollama.
3. As chaves ficam no Keychain do macOS ou no Credential Manager do Windows. No Linux, ficam em um arquivo que só o seu usuário pode ler.

## Compilar do código-fonte

**Pré-requisitos**

- Rust (stable), https://rustup.rs
- Node 22+ e [pnpm](https://pnpm.io)
- Pré-requisitos do Tauri para sua plataforma, https://tauri.app/start/prerequisites/
- Python 3.12+ e `minisign` no PATH para o provisionamento do terminal nativo.

**Executar**

```bash
python3 scripts/provision-native-vt.py  # use python no Windows
pnpm install
pnpm tauri dev          # desenvolvimento
pnpm tauri build        # pacote de produção
```

Para compartilhar as entradas nativas verificadas entre vários checkouts, defina `TERAX_VT_TOOLS` como o diretório `.tools` provisionado.

**Verificações**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # lint Rust igual ao CI
cd src-tauri && cargo nextest run --locked                           # ou: cargo test --locked
```

## Tecnologias

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 e Tailwind v4. O Rust controla o estado do workspace e o runtime do assistente.

## Como contribuir

Issues e PRs são bem-vindos! Relate problemas, sugira recursos ou envie pull requests. Consulte [CONTRIBUTING.md](../../CONTRIBUTING.md) e a [documentação de arquitetura](../README.md) para mais detalhes.

## Assinatura de código

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

As builds para Windows são assinadas com um certificado gratuito de assinatura de código fornecido pela [SignPath.io](https://signpath.io), certificado da [SignPath Foundation](https://signpath.org).

<br clear="left" />

## Licença

Terax é licenciado sob a Apache-2.0. Para mais informações sobre nossas dependências, consulte a [Apache License 2.0](../../LICENSE).
