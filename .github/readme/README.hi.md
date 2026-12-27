<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">एजेंट का हर टर्न वापस लिया जा सकता है।</h3>

<p align="center">
  कोडिंग एजेंटों के लिए टर्मिनल मल्टीप्लेक्सर, जिसमें हर टर्न एक diff है: उसे रखें या वापस लें।
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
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

**tmux आपके एजेंटों को चालू रखता है, पर काम बिगाड़ने वाला टर्न वापस नहीं ले सकता। Odnu दोनों करता है।**

कोडिंग एजेंट कुछ टर्न अच्छा काम करता है, फिर एक टर्न में कुछ बिगाड़ देता है। ठीक उससे पहले की स्थिति में लौटना झंझट है: एजेंट हर टर्न के बाद commit नहीं करते, और Claude Code के checkpoint में वे फ़ाइलें छूट जाती हैं जिन्हें सिर्फ़ shell कमांड ने बदला हो, और सबएजेंटों के ज़्यादातर बदलाव भी। Odnu हर टर्न को उसके ख़त्म होते ही दर्ज करता है।

- **पूरा सेशन नहीं, सिर्फ़ एक टर्न वापस लें।** हर टर्न एक diff है, shell से हुए बदलावों समेत। वापस लेने पर सिर्फ़ उसी टर्न की फ़ाइलें लौटती हैं, और अगर आपने उनमें से किसी को बाद में बदला हो तो कुछ भी नहीं छुआ जाता।
- **सभी एजेंटों के लिए एक ही रिव्यू कतार।** Claude Code, Codex और Gemini CLI का हर टर्न: उसका प्रॉम्प्ट, diff, उसने क्या चलाया और आपका फ़ैसला।
- **एजेंट चलते रहते हैं।** विंडो बंद करने पर भी, और Odnu के रीस्टार्ट, अपग्रेड या क्रैश होने पर भी।
- **स्थिति ख़ुद एजेंट बताते हैं।** Claude Code और Codex इसे OSC 7501 से बताते हैं, और जो नहीं बताता उसकी स्थिति का Odnu अनुमान लगाता है। आपको दिखता है कि किसे आपकी ज़रूरत है।
- **फ़ोन पर भी।** `odnu phone` आपके अपने निजी नेटवर्क से फ़ोन पर दिखाता है कि किसे आपकी ज़रूरत है, हर टर्मिनल, और हर टर्न को रखने या वापस लेने के बटन। आप दूर हों और किसी एजेंट को आपकी ज़रूरत पड़े, तो फ़ोन बता देता है। [कैसे](https://odnu.dev/docs/phone.html)।
- **tmux या Herdr इस्तेमाल करते हैं? करते रहिए।** किसी भी पेन में `odnu wrap -- claude` उस एजेंट के टर्न दर्ज करता है और स्क्रीन वैसी ही रहती है। [कैसे](https://odnu.dev/docs/wrap.html)।
- **Claude Code और Codex किसी भी विंडो में, एक प्लगइन के साथ।** आप इन्हें जहाँ भी चलाएँ, T3 Code में भी, इनके टर्न दर्ज होते हैं। फ़ाइलें बदलने वाला हर टर्न Claude Code में एक Undo बटन के साथ ख़त्म होता है, और Codex में उस संदेश के साथ जिसे भेजने पर वह टर्न वापस ले लिया जाता है। कैसे: [Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)।
- **चाहें तो सैंडबॉक्स में।** `odnu run --sandbox -- claude` एजेंट को [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) में चलाता है और उसके टर्न भी दर्ज करता है।
- **आपकी रिपॉज़िटरी जैसी की तैसी।** स्नैपशॉट Odnu के अपने एक ref के नीचे git tree हैं: ब्रांच, index, HEAD और `git status` नहीं बदलते।

## Undo, सीधे Claude Code और Codex में

![टर्मिनल में Claude Code। तीन टर्न, हर एक के अंत में उसकी बदली हुई फ़ाइलें और एक Undo बटन, और बातचीत के बगल के पैनल में दूसरे टर्न का diff।](../../docs/src/claude-code.png)

[Odnu के प्लगइन](https://odnu.dev/docs/claude-code.html) के साथ, फ़ाइलें बदलने वाला हर टर्न एक Undo के साथ ख़त्म होता है, उसी Claude Code में जिसे आप पहले से इस्तेमाल करते हैं। एक क्लिक सिर्फ़ वही टर्न वापस लेता है, बीच में रोका गया टर्न भी, और बाक़ी सब बने रहते हैं। [Odnu इंस्टॉल करें](#इंस्टॉल), फिर Claude Code में यह भेजें:

```text
/plugin install odnu --marketplace odnudev/odnu
```

[Codex](https://odnu.dev/docs/codex.html) में ऐसा हर टर्न उस संदेश के साथ ख़त्म होता है जो उसे वापस लेता है, जैसे `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## इंस्टॉल

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

x86_64 Linux (WSL समेत) और macOS के लिए। स्क्रिप्ट डाउनलोड को रिलीज़ के checksum से मिलाती है और `odnu` को `~/.local/bin` में रखती है: [पहले पढ़ लें](../../install.sh)। या:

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

## आगे (अंग्रेज़ी में)

- [दूसरे टूल से तुलना](../../README.md#how-it-compares)
- [दस्तावेज़](../../README.md#documentation)
- [मदद](../../README.md#help)

यह [अंग्रेज़ी README](../../README.md) का अनुवाद है। कहीं फ़र्क़ हो तो अंग्रेज़ी वाला सही माना जाए। [अनुवाद में सुधार का स्वागत है](https://github.com/odnudev/odnu/issues)।
