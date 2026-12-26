<div align="center">
  <img src="../../public/logo.png" width="144" height="144" alt="Terax" />
  <h1>Terax</h1>
  <p><strong>तेज़, टर्मिनल-केंद्रित एजेंटिक डेवलपमेंट एनवायरनमेंट (ADE)।</strong></p>
  <p><a href="https://terax.app">वेबसाइट</a> · <a href="https://terax.app/docs">दस्तावेज़</a> · <a href="https://github.com/crynta/Terax-website">वेबसाइट का सोर्स कोड</a></p>

  <p>
    <img src="https://img.shields.io/github/v/release/crynta/terax-ai?label=version&color=blue" alt="संस्करण" />
    <img src="https://img.shields.io/github/downloads/crynta/terax-ai/total?label=downloads&color=blue" alt="डाउनलोड" />
    <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="प्लेटफ़ॉर्म" />
    <a href="https://discord.gg/tyveTUyEp7"><img src="https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
    <a href="https://www.youtube.com/@crynta"><img src="https://img.shields.io/badge/Youtube-FF0000?logo=youtube&logoColor=white" alt="YouTube" /></a>
  </p>
</div>

<p align="center">
  <a href="../../README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.es.md">Español</a> | <a href="README.de.md">Deutsch</a> | <a href="README.fr.md">Français</a> | <a href="README.ja.md">日本語</a> | <a href="README.ko.md">한국어</a> | <a href="README.pt-BR.md">Português</a> | <a href="README.pl.md">Polski</a> | <a href="README.ru.md">Русский</a> | <a href="README.id.md">Bahasa Indonesia</a>
</p>

---

Terax एक ओपन-सोर्स टर्मिनल है, जिसमें आप एक साथ कई कोडिंग एजेंटों के साथ काम कर सकते हैं और फिर भी जानते रहते हैं कि आपके कोड में क्या हो रहा है। Claude Code और Codex इसमें जैसे हैं वैसे ही चलते हैं, एक-दूसरे को काम सौंप सकते हैं, और उनके बदलावों की समीक्षा टर्मिनल के ठीक बगल में होती है। इसके साथ हैं: कोड एडिटर, फ़ाइल एक्सप्लोरर, ग्राफ़ वाला Git, pull request, वेब प्रीव्यू, और एक असिस्टेंट जो आपकी अपनी कुंजियों या स्थानीय मॉडल पर चलता है। यह Tauri 2, Rust और Solid 2 पर बना है, और इसमें WebGPU से ड्रॉ होने वाला नेटिव Ghostty टर्मिनल है। डिस्क पर लगभग 25 MB। कोई टेलीमेट्री नहीं। कोई खाता नहीं।

<p align="center">
  <img src="agents.png" alt="बीच में Claude Code, बाईं ओर उसके शुरू किए हुए एजेंट और दाईं ओर उसके बदलाव, जिनमें एक लाइन पर कमेंट है" />
</p>
<p align="center"><sub>साथ काम करने वाले एजेंट, और टर्मिनल के बगल में उनके बदलाव</sub></p>

<table>
  <tr>
    <td align="center" width="50%"><img src="editor.png" alt="फ़ाइल एक्सप्लोरर, टर्मिनल और कोड एडिटर साथ-साथ" /><br/><sub>फ़ाइलें, टर्मिनल और एडिटर साथ-साथ</sub></td>
    <td align="center" width="50%"><img src="preview.png" alt="एक स्थानीय साइट के वेब प्रीव्यू के बगल में Claude Code" /><br/><sub>एजेंट जो बना रहा है, उसका वेब प्रीव्यू</sub></td>
  </tr>
</table>

<p align="center">
  <img src="themes.png" alt="अपनी छह थीम में एक Terax विंडो" />
</p>
<p align="center"><sub>16 थीम, या आपकी अपनी</sub></p>

## सुविधाएँ

### एजेंट

- सभी Claude Code और Codex सेशन एक ही सूची में, प्रोजेक्ट के हिसाब से, खोज के साथ। वे भी जो कहीं और शुरू किए गए थे। एक क्लिक से वे आगे जारी हो जाते हैं।
- Claude Code और Codex एक-दूसरे को असली सेशन के रूप में शुरू करते हैं, काम सौंपते हैं और वापस रिपोर्ट करते हैं। आप इनमें से किसी को भी खोलकर अपने हाथ में ले सकते हैं। किसी worker को उसे शुरू करने वाले सेशन से ज़्यादा अधिकार कभी नहीं मिलते। (नेटिव Windows पर अभी उपलब्ध नहीं।)
- घंटी वह सब इकट्ठा करती है जिसे आपके ध्यान की ज़रूरत है और जो आपकी गैर-मौजूदगी में हुआ।
- विंडो के निचले हिस्से में मॉडल, कॉन्टेक्स्ट और आपके प्लान की सीमाएँ।
- एक ही स्क्रीन दोनों को सेट अप करती है, बदली जाने वाली हर लाइन दिखाती है, और बटन दबाने पर ही लिखती है।

### समीक्षा

- टर्मिनल के बगल में देखें कि पिछली बार देखने के बाद से, किसी एक turn में, बिना commit के, या पूरी ब्रांच पर क्या बदला है।
- एजेंट के काम करते समय उसके साथ-साथ चलें और कोड को लिखे जाते हुए पढ़ें।
- किसी लाइन पर कमेंट करें और उसे एजेंट को भेजें, किसी हिस्से को पूर्ववत करें, या किसी turn से पहले की स्थिति पर लौटें।

### टर्मिनल

- WebGPU रेंडरिंग, WebGL फ़ॉलबैक और बैकग्राउंड स्ट्रीमिंग वाला नेटिव libghostty-vt
- Kitty ग्राफ़िक्स प्रोटोकॉल के ज़रिए टर्मिनल में तस्वीरें
- प्रॉम्प्ट पर बोलकर लिखना। Claude Code में यह Claude की अपनी वॉइस सुविधा है।
- एडिटर जैसे इनपुट वाले वैकल्पिक कमांड ब्लॉक
- `portable-pty` के माध्यम से नेटिव PTY बैकएंड (zsh, bash, pwsh, fish, cmd)
- स्प्लिट पैनल (क्षैतिज और लंबवत)
- इनलाइन खोज, लिंक पहचान और ट्रू कलर
- एक्सप्लोरर या डेस्कटॉप से फ़ाइलों को शेल-सुरक्षित उद्धृत पाथ के रूप में टर्मिनल में खींचें
- Windows पर प्रति-टैब वर्कस्पेस एनवायरनमेंट (Local या कोई स्थापित WSL डिस्ट्रो)
- Spaces अगली बार शुरू होने पर टैब, कार्य निर्देशिका और स्प्लिट लेआउट पुनर्स्थापित करता है

### कोड एडिटर

- CodeMirror 6 (सभी लोकप्रिय भाषाओं का समर्थन: TS/JS, Rust, Python, Go, C/C++, Java, HTML/CSS, JSON, Markdown आदि)
- स्थानीय मॉडल समर्थन के साथ इनलाइन AI ऑटोकम्प्लीट
- AI एडिट डिफ़, जिन्हें हर हंक पर स्वीकार या अस्वीकार किया जा सकता है
- डायग्नोस्टिक्स, नेविगेशन, कम्प्लीशन, फ़ॉर्मेटिंग और कस्टम सर्वर के साथ वैकल्पिक लैंग्वेज सर्वर समर्थन
- रेंडर्ड Markdown और इमेज, वीडियो, ऑडियो तथा PDF देखना
- Vim मोड
- Kanagawa, Catppuccin, Rosé Pine, Everforest, Dracula, Solarized, Nord, Tokyo Night, GitHub और Xcode सहित बिल्ट-इन एडिटर थीम

### सोर्स कंट्रोल

- हंक को stage / unstage करें, commit (Cmd+Enter / Ctrl+Enter) करें और upstream की जानकारी के साथ push करें
- detached HEAD स्थिति सहित ब्रांच प्रदर्शन
- ब्रांच और worktree एक ही जगह बनाएँ, बदलें और हटाएँ। जिस worktree में उसका अपना काम है, उसे कभी चुपचाप नहीं हटाया जाता।
- अपने `gh` के ज़रिए pull request पढ़ें, खोजें, उनकी समीक्षा करें और merge करें, और issue पढ़ें
- असली commit ग्राफ़ वाला Git इतिहास पैनल (merge और ब्रांच के लिए लेन)
- commit खोजें और फ़िल्टर करें, और क्लिक करके remote commit पेज पर जाएँ

### फ़ाइल एक्सप्लोरर

- Catppuccin आइकन थीम
- फ़ज़ी खोज, कीबोर्ड नेविगेशन, इनलाइन नाम बदलना और संदर्भ क्रियाएँ
- डिस्क पर फ़ाइल बदलने पर लाइव अपडेट
- फ़ाइलों और चयन को सीधे AI साइड पैनल में संलग्न करें

### वेब प्रीव्यू

- स्थानीय डेवलपमेंट सर्वर अपने आप पहचानकर प्रीव्यू टैब में खोलता है
- नेटिव चाइल्ड WebView के माध्यम से बाहरी URL का प्रीव्यू

### थीम और कस्टमाइज़ेशन

- 16 बिल्ट-इन थीम, या आपकी अपनी, जिसे ऐप में ही बनाया जाता है
- अपनी थीम बनाएँ, उन्हें साझा करें या समुदाय से आयात करें
- समायोज्य अपारदर्शिता और ब्लर वाली बैकग्राउंड इमेज
- एडिटर थीम ऐप थीम से स्वतंत्र है

### AI

- **अपनी कुंजी वाले प्रदाता:** OpenAI, Anthropic, Google (Gemini), Groq, xAI (Grok), Cerebras, OpenRouter, DeepSeek, Mistral और कोई भी OpenAI-संगत endpoint
- **स्थानीय / ऑफ़लाइन:** LM Studio, MLX, Ollama
- **एजेंटिक वर्कफ़्लो:** योजनाएँ, सब-एजेंट, `TERAX.md` के माध्यम से प्रोजेक्ट मेमोरी, फ़ाइल पढ़ना / लिखना / एडिट / मल्टी-एडिट / grep / glob, अनुमोदन वाला bash और बैकग्राउंड प्रोसेस
- **कम्पोज़र:** `#handle` से प्रॉम्प्ट स्निपेट, `@path` से फ़ाइलें, वॉइस इनपुट और एक्सप्लोरर या चयन से एजेंट में अटैच करना
- अपने सिस्टम प्रॉम्प्ट और टूल सबसेट वाले **कस्टम एजेंट**
- कई चरणों वाले काम के लिए **प्लान मोड**, जो कार्य से पहले योजना बनाता है और पुष्टि माँगता है

## इंस्टॉल करें

macOS, Windows और Linux के लिए Terax [terax.app](https://terax.app/#download) से लें, या [नवीनतम रिलीज़](https://github.com/crynta/terax-ai/releases/latest) से कोई फ़ाइल डाउनलोड करें। Linux बिल्ड x86_64 और arm64 के लिए हैं। Terax अपडेट खुद ढूँढ लेता है और आपके कहने पर उन्हें इंस्टॉल करता है।

### Windows नोट्स

- डिफ़ॉल्ट शेल पहचान: `pwsh.exe` (PowerShell 7+) -> `powershell.exe` (Windows PowerShell 5.1) -> `cmd.exe`।
- WSL एक पूर्ण वर्कस्पेस एनवायरनमेंट है, केवल लिपटा हुआ सबप्रोसेस नहीं।

### Linux नोट्स

- **Arch / AUR:** `yay -S terax-bin` (या `paru` आदि)। यह नवीनतम रिलीज़ का अनुसरण करता है।
- **NixOS / Nix:** आधिकारिक flake का उपयोग करें। NixOS के बाहर `nix profile install github:crynta/terax-ai` चलाएँ। NixOS में flake आयात करें और `inputs.terax.packages.${pkgs.system}.terax` को `environment.systemPackages` में जोड़ें। आसान सेटअप के लिए `nixosModules.terax` आउटपुट भी उपलब्ध है।
- **AppImage:** FUSE आवश्यक है। इसके बिना `./Terax_*.AppImage --appimage-extract-and-run` चलाएँ। Wayland पर रेंडरिंग समस्या हो तो `WEBKIT_DISABLE_DMABUF_RENDERER=1` आज़माएँ। अन्यथा `.deb` / `.rpm` पैकेज सिस्टम GTK स्टैक से जुड़ते हैं और आम तौर पर अधिक सुचारु चलते हैं।

## AI कॉन्फ़िगर करें

1. **Settings > Models and keys** खोलें।
2. प्रदाता चुनें और API कुंजी पेस्ट करें। स्थानीय इन्फ़रेंस के लिए Terax को LM Studio / MLX / Ollama endpoint पर निर्देशित करें।
3. कुंजियाँ macOS Keychain या Windows Credential Manager में रखी जाती हैं। Linux पर वे एक ऐसी फ़ाइल में होती हैं जिसे केवल आपका यूज़र पढ़ सकता है।

## सोर्स से बिल्ड करें

**आवश्यकताएँ**

- Rust (stable), https://rustup.rs
- Node 22+ और [pnpm](https://pnpm.io)
- आपके प्लेटफ़ॉर्म के लिए Tauri आवश्यकताएँ, https://tauri.app/start/prerequisites/
- नेटिव टर्मिनल की प्रोविज़निंग के लिए PATH में Python 3.12+ और `minisign`।

**चलाएँ**

```bash
python3 scripts/provision-native-vt.py  # Windows पर python इस्तेमाल करें
pnpm install
pnpm tauri dev          # डेवलपमेंट
pnpm tauri build        # प्रोडक्शन बंडल
```

सत्यापित नेटिव इनपुट को कई checkout के बीच साझा करने के लिए `TERAX_VT_TOOLS` को प्रोविज़न की हुई `.tools` डायरेक्टरी पर सेट करें।

**जाँच**

```bash
pnpm lint
pnpm check-types
pnpm test
cd src-tauri && cargo clippy --all-targets --locked -- -D warnings   # CI के समान Rust lint
cd src-tauri && cargo nextest run --locked                           # या cargo test --locked
```

## टेक स्टैक

Tauri 2, Rust, `portable-pty`, Solid 2, TypeScript, Vite, libghostty-vt, CodeMirror 6 और Tailwind v4। वर्कस्पेस की स्थिति और असिस्टेंट का रनटाइम Rust के पास है।

## योगदान

Issues और PR का स्वागत है! समस्याएँ रिपोर्ट करें, सुविधाएँ सुझाएँ या pull request भेजें। अधिक जानकारी के लिए [CONTRIBUTING.md](../../CONTRIBUTING.md) और [आर्किटेक्चर दस्तावेज़](../README.md) देखें।

## कोड साइनिंग

<a href="https://signpath.org"><img src="https://avatars.githubusercontent.com/u/34448643?s=200&v=4" width="80" alt="SignPath" align="left" /></a>

Windows बिल्ड [SignPath.io](https://signpath.io) द्वारा दिए गए मुफ़्त कोड-साइनिंग प्रमाणपत्र से साइन किए जाते हैं, प्रमाणपत्र [SignPath Foundation](https://signpath.org) का है।

<br clear="left" />

## लाइसेंस

Terax Apache-2.0 लाइसेंस के अंतर्गत है। हमारी निर्भरताओं की जानकारी के लिए [Apache License 2.0](../../LICENSE) देखें।
