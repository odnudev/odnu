<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">AI कोडिंग एजेंटों के लिए एक्ज़ीक्यूशन इन्फ्रास्ट्रक्चर।</h3>

<p align="center">
  एजेंट एक्ज़ीक्यूशन को चलाने, देखने, रिव्यू करने और रिकवर करने के लिए एक ही इंटीग्रेशन।
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">वेबसाइट</a> ·
  <a href="https://odnu.dev/docs/">दस्तावेज़</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">शुरुआत</a> ·
  <a href="https://odnu.dev/blog/">ब्लॉग</a> ·
  <a href="https://github.com/odnudev/odnu/releases">रिलीज़</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  हिन्दी ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## Odnu क्यों

**एक कोडिंग एजेंट दस टर्न अच्छा काम कर सकता है और एक टर्न खराब। Odnu से आप वे दस रखते हैं और वह एक वापस लेते हैं।**

- **हर टर्न रिकॉर्ड होता है।** Odnu एजेंट का हर टर्न खत्म होते ही उसे दर्ज करता है: उसका प्रॉम्प्ट, फ़ाइलों में बदलाव और चलाए गए कमांड। शेल से किए गए बदलाव भी गिने जाते हैं, सबएजेंटों के वे बदलाव भी जो आम एजेंट चेकपॉइंट से छूट सकते हैं।
- **पूरा सेशन नहीं, एक टर्न वापस लें।** हर टर्न अपना अलग diff है। Undo सिर्फ़ उस टर्न की फ़ाइलें वापस लाता है, बाकी काम को छेड़े बिना। अगर आपने उसके बाद उनमें से कोई फ़ाइल बदली है, तो Odnu कुछ नहीं छूता।
- **सभी एजेंटों के लिए एक रिव्यू कतार।** Claude Code, Codex और Gemini CLI, सब एक जगह। हर टर्न के साथ उसका प्रॉम्प्ट, diff, कमांड और आपका फ़ैसला। अलग-अलग इतिहास के बीच घूमे बिना सभी एजेंटों का काम रिव्यू करें।
- **आपके एजेंट चलते रहते हैं।** टर्मिनल बंद करें, Odnu रीस्टार्ट या अपग्रेड करें, या क्रैश से उबरें: चल रहे एजेंट और उनके सेशन बने रहते हैं।
- **जानें कि किस एजेंट को आपकी ज़रूरत है।** जहाँ समर्थन है, एजेंट OSC 7501 से अपनी स्थिति खुद बताते हैं। जो नहीं बताते, उनकी स्थिति Odnu अनुमान से बताता है। सूचना पाएँ, और `odnu phone` से अपने फ़ोन पर रिव्यू करें, रखें या वापस लें, अपने निजी नेटवर्क पर। [कैसे](https://odnu.dev/docs/phone.html)।
- **आपके काम करने के तरीके में फिट।** tmux या Herdr बनाए रखें। `odnu wrap -- claude` से किसी भी पेन में उसकी स्क्रीन बदले बिना टर्न रिकॉर्ड करें ([कैसे](https://odnu.dev/docs/wrap.html))। Claude Code और Codex के प्लगइन से टर्न-स्तर का Undo सीधे अपने एजेंट में पाएँ ([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html))। अलगाव चाहिए, तो [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) में चलाएँ।
- **आपकी रिपॉज़िटरी आपकी ही रहती है।** Odnu स्नैपशॉट को अपने ref के नीचे Git tree के रूप में रखता है। आपकी branches, HEAD, index और working tree की स्थिति जस की तस रहती है।

## Undo, सीधे Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode और Droid में

![टर्मिनल में Claude Code। तीन टर्न, हर एक के अंत में उसकी बदली हुई फ़ाइलें और एक Undo बटन, और बातचीत के बगल के पैनल में दूसरे टर्न का diff।](../../docs/src/claude-code.png)

[Odnu के प्लगइन](https://odnu.dev/docs/claude-code.html) के साथ, फ़ाइलें बदलने वाला हर टर्न एक Undo के साथ ख़त्म होता है, उसी Claude Code में जिसे आप पहले से इस्तेमाल करते हैं। एक क्लिक सिर्फ़ वही टर्न वापस लेता है, बीच में रोका गया टर्न भी, और बाक़ी सब बने रहते हैं। [Odnu इंस्टॉल करें](#इंस्टॉल), फिर Claude Code में यह भेजें:

```text
/plugin install odnu --marketplace odnudev/odnu
```

[Codex](https://odnu.dev/docs/codex.html) में ऐसा हर टर्न उस संदेश के साथ ख़त्म होता है जो उसे वापस लेता है, जैसे `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

[Copilot CLI](https://odnu.dev/docs/copilot.html) में `/odnu:undo` फ़ाइलें बदलने वाला आख़िरी टर्न वापस लेता है, और `/odnu:turns` सारे टर्न दिखाता है:

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

[Grok Build](https://odnu.dev/docs/grok.html) में, जो Claude Code वाला प्लगइन भी ले लेता है, `/odnu:undo` वैसे ही काम करता है, और `/turns` सारे टर्न दिखाता है:

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

[Antigravity CLI](https://odnu.dev/docs/antigravity.html) में `/odnu:undo` फ़ाइलें बदलने वाला आख़िरी टर्न वापस लेता है, और `/odnu:turns` सारे टर्न दिखाता है:

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

[OpenCode](https://odnu.dev/docs/opencode.html) में मेन्यू से `/odnu:undo` चुनने पर फ़ाइलें बदलने वाला आख़िरी टर्न वापस हो जाता है, और `/odnu:turns` से कोई भी टर्न चुन सकते हैं:

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

[Droid](https://odnu.dev/docs/droid.html) में `/odnu-undo` फ़ाइलें बदलने वाला आख़िरी टर्न वापस लेता है, और `/odnu-turns` सारे टर्न दिखाता है:

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## Undo, एक असली रन में

```console
$ pytest
FF
2 failed in 0.01s
$ odnu turns
t1   agent          turn 1   auto-kept   2 files  +13   -0    Added --json, with a test
t1   agent          turn 2   auto-kept   2 files  +0    -10   Removed the config module
$ odnu undo agent 2
t1 turn 2 undone: restored [tasks/config.py, tasks/store.py] deleted []
backup of the files as they were: git restore --source=bb5c9f70f1… -- <path>
$ pytest
..
2 passed in 0.01s
```

एक एजेंट के दूसरे टर्न ने टेस्ट तोड़ दिए, और सिर्फ़ उसी टर्न को वापस लेने से वे फिर से पास हो गए। रास्ते में कुछ भी रुका नहीं: कोई रिव्यूअर सेट न हो, तो हर टर्न ख़त्म होते ही अपने-आप रख लिया जाता है, और उसे वापस लेना बस एक कमांड दूर रहता है। यह [`scripts/demo/session.sh`](../../scripts/demo/session.sh) का एक असली रन है, एक नकली एजेंट के साथ।

## इंस्टॉल

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

x86_64 Linux (WSL समेत) और macOS के लिए। स्क्रिप्ट डाउनलोड को रिलीज़ के checksum से मिलाती है और `odnu` को `~/.local/bin` में रखती है: [पहले पढ़ लें](../../install.sh)। Windows पर, PowerShell में, यह वही करता है और `odnu` को आपके `PATH` में भी जोड़ देता है: [पहले पढ़ लें](../../install.ps1), और [Windows पर Odnu अभी क्या करता है](https://odnu.dev/docs/install.html#on-windows)।

```powershell
irm https://odnu.dev/install.ps1 | iex
```

या:

```sh
brew install odnudev/tap/odnu     # Linux और macOS पर Homebrew
cargo install odnu --locked       # जहाँ भी Rust बिल्ड होता हो
```

## शुरुआत

```sh
cd ~/code/my-project              # कोई git रिपॉज़िटरी
odnu run -- claude                # या codex, gemini
```

कोई काम दें। टर्न ख़त्म होने पर Ctrl-b `v` दबाकर diff देखें, फिर उसे रखें या वापस लें। जो कुछ चल रहा है उस पर लौटने के लिए सिर्फ़ `odnu` चलाएँ।

| कुंजियाँ | |
|---|---|
| Ctrl-b `v` | रिव्यू कतार: `y` से रखें, `u` से वापस लें |
| Ctrl-b `a` | उस अगले एजेंट पर जाएँ जिसे आपकी ज़रूरत है |
| Ctrl-b `b` | बोर्ड: हर टर्मिनल और उसे क्या चाहिए |
| Ctrl-b `c` | नया shell |
| Ctrl-b `%` / `"` | दाएँ-बाएँ या ऊपर-नीचे बाँटें |
| Ctrl-b `d` | अलग हों: सब कुछ चलता रहता है |

बाक़ी सब [शुरुआत](https://odnu.dev/docs/quick-start.html) गाइड में है।

## आगे (अंग्रेज़ी में)

- [दूसरे टूल से तुलना](../../README.md#how-it-compares)
- [दस्तावेज़](../../README.md#documentation)
- [मदद](../../README.md#help)

यह [अंग्रेज़ी README](../../README.md) का अनुवाद है। कहीं फ़र्क़ हो तो अंग्रेज़ी वाला सही माना जाए। [अनुवाद में सुधार का स्वागत है](https://github.com/odnudev/odnu/issues)।
