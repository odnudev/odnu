<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">エージェントの全ターンを、元に戻せる。</h3>

<p align="center">
  コーディングエージェントのためのターミナルマルチプレクサ。すべてのターンが、残すか元に戻すかを選べる diff になります。
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">サイト</a> ·
  <a href="https://odnu.dev/docs/">ドキュメント</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">クイックスタート</a> ·
  <a href="https://odnu.dev/blog/">ブログ</a> ·
  <a href="https://github.com/odnudev/odnu/releases">リリース</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  日本語 ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.hi.md">हिन्दी</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## なぜ Odnu なのか

**tmux はエージェントを動かし続けますが、壊したターンを元に戻すことはできません。Odnu なら両方できます。**

コーディングエージェントが何ターンか順調に進めたあと、あるターンで何かを壊してしまう。その直前に戻るのは面倒です。エージェントは毎ターンコミットするわけではなく、Claude Code のチェックポイントには、シェルコマンドだけが変更したファイルも、サブエージェントによる編集の多くも含まれません。Odnu は、ターンが終わるたびにそれを記録します。

- **セッション全体ではなく、1 ターンだけ元に戻す。** 各ターンは、シェルによる編集も含めた diff です。元に戻すのはそのターンのファイルだけで、あとから自分で編集したファイルが 1 つでもあれば、何も変更しません。
- **すべてのエージェントに 1 つのレビューキュー。** Claude Code、Codex、Gemini CLI の各ターンを、プロンプト、diff、実行内容、あなたの判定とともに表示します。
- **動き続けるエージェント。** ウィンドウを閉じても、Odnu 自体が再起動、アップグレード、クラッシュしても止まりません。
- **状態はエージェント自身から。** Claude Code と Codex は OSC 7501 で状態を報告し、報告しないエージェントの状態は Odnu が推定します。どれがあなたを待っているかがわかります。
- **スマートフォンでも。** `odnu phone` は、あなたを待っているもの、すべてのターミナル、各ターンを残すか元に戻すかのボタンを、自分だけのプライベートネットワーク経由でスマートフォンに表示します。離席中にエージェントがあなたを必要とすると、通知が届きます。[使い方](https://odnu.dev/docs/phone.html)。
- **tmux や Herdr を使っているなら、そのままで。** どのペインでも `odnu wrap -- claude` でそのエージェントのターンを記録でき、画面はそのままです。[使い方](https://odnu.dev/docs/wrap.html)。
- **Claude Code も Codex も、プラグインでどのウィンドウでも。** T3 Code を含め、どこで動かしてもターンを記録します。ファイルを変更したターンの終わりには、Claude Code ではクリックできる Undo が、Codex ではそのターンを元に戻すために送るメッセージが表示されます。使い方：[Claude Code](https://odnu.dev/docs/claude-code.html)、[Codex](https://odnu.dev/docs/codex.html)。
- **必要ならサンドボックスで。** `odnu run --sandbox -- claude` は、エージェントを [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) で動かし、ターンも記録します。
- **リポジトリには手を触れません。** スナップショットは Odnu 専用の 1 つの ref の下にある git tree です。ブランチ、インデックス、HEAD、`git status` は元のままです。

## Claude Code と Codex の中で Undo

![ターミナルで動く Claude Code。3 つのターンのそれぞれの終わりに、変更したファイルと Undo ボタンが付き、会話の横のペインに 2 つ目のターンの diff が表示されている。](../../docs/src/claude-code.png)

[Odnu のプラグイン](https://odnu.dev/docs/claude-code.html)を入れると、いつもの Claude Code で、ファイルを変更したターンの終わりに Undo が付きます。クリックひとつでそのターンだけを元に戻し、ほかのターンは残します。途中で止めたターンにも付きます。[Odnu をインストール](#インストール)したら、Claude Code で次を送信してください：

```text
/plugin install odnu --marketplace odnudev/odnu
```

[Codex](https://odnu.dev/docs/codex.html) では、ファイルを変更したターンの終わりに、それを元に戻すために送るメッセージ（`odnu undo 3` など）が表示されます：

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## インストール

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

x86_64 の Linux（WSL を含む）と macOS に対応しています。スクリプトはダウンロードをリリースのチェックサムと照合し、`odnu` を `~/.local/bin` に置きます。[先に中身を読めます](../../install.sh)。または：

```sh
brew install odnudev/tap/odnu     # Linux と macOS の Homebrew
cargo install odnu --locked       # Rust がビルドできる環境ならどこでも
```

## クイックスタート

```sh
cd ~/code/my-project              # git リポジトリ
odnu run -- claude                # codex、gemini も可
```

何か頼んでみてください。ターンが終わったら Ctrl-b `v` で diff を確認し、残すか元に戻します。`odnu` だけを実行すると、動いているすべてのものに戻れます。

| キー | |
|---|---|
| Ctrl-b `v` | レビューキュー：`y` で残す、`u` で元に戻す |
| Ctrl-b `a` | あなたを必要としている次のエージェントへ移動 |
| Ctrl-b `b` | ボード：すべてのターミナルと、それぞれが必要としていること |
| Ctrl-b `c` | 新しいシェル |
| Ctrl-b `%` / `"` | 左右に分割、または上下に分割 |
| Ctrl-b `d` | デタッチ：すべて動き続けます |

## 続き（英語）

- [他のツールとの比較](../../README.md#how-it-compares)
- [ドキュメント](../../README.md#documentation)
- [ヘルプ](../../README.md#help)

これは[英語版 README](../../README.md) の翻訳です。内容が異なる場合は英語版が優先します。[翻訳の修正を歓迎します](https://github.com/odnudev/odnu/issues)。
