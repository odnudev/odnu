<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">AIコーディングエージェントのための実行基盤。</h3>

<p align="center">
  ひとつの統合で、エージェントの実行を動かし、観測し、レビューし、復旧できます。
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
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

**コーディングエージェントは、10 ターンの良い仕事のあとに 1 ターンの失敗をすることがあります。Odnu なら、10 ターンを残したまま、その 1 ターンだけを元に戻せます。**

- **すべてのターンを記録。** Odnu は、エージェントの各ターンを終わった時点で記録します。プロンプト、ファイルの変更、実行したコマンドです。シェルによる編集も含まれ、通常のエージェントのチェックポイントが取りこぼしがちなサブエージェントの変更も記録します。
- **セッション全体ではなく、1 ターンだけ元に戻す。** 各ターンはそれぞれ独立した diff です。元に戻すのはそのターンのファイルだけで、ほかの作業には影響しません。そのあとに自分でそのファイルを 1 つでも編集していれば、Odnu は何も変更しません。
- **すべてのエージェントに 1 つのレビューキュー。** Claude Code、Codex、Gemini CLI をひとつの場所に。各ターンには、プロンプト、diff、コマンド、あなたの判定があります。エージェントごとの履歴を行き来せずに、すべての作業をレビューできます。
- **エージェントは動き続けます。** ターミナルを閉じても、Odnu を再起動・アップグレードしても、クラッシュから復旧しても、実行中のエージェントとそのセッションはそのまま残ります。
- **どのエージェントがあなたを待っているかがわかる。** 対応しているエージェントは OSC 7501 で自身の状態を報告し、報告しないエージェントの状態は Odnu が推定します。通知を受け取り、`odnu phone` でスマートフォンからレビューし、残すか元に戻すかを選べます。通信は自分だけのプライベートネットワーク経由です。[使い方](https://odnu.dev/docs/phone.html)。
- **今のやり方のままで。** tmux や Herdr はそのままで構いません。`odnu wrap -- claude` を使えば、どのペインでも画面を変えずにターンを記録できます（[使い方](https://odnu.dev/docs/wrap.html)）。Claude Code と Codex のプラグインを使えば、ターン単位の Undo をエージェントの中で直接使えます（[Claude Code](https://odnu.dev/docs/claude-code.html)、[Codex](https://odnu.dev/docs/codex.html)）。分離が必要なときは [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) で動かせます。
- **リポジトリはあなたのもの。** Odnu はスナップショットを、専用の ref の下に Git の tree として保存します。ブランチ、HEAD、インデックス、作業ツリーの状態には一切手を触れません。

## Claude Code、Codex、Copilot CLI、Grok Build、Antigravity CLI、OpenCode、Droid の中で Undo

![ターミナルで動く Claude Code。3 つのターンのそれぞれの終わりに、変更したファイルと Undo ボタンが付き、会話の横のペインに 2 つ目のターンの diff が表示されている。](../../docs/src/claude-code.png)

[Odnu のプラグイン](https://odnu.dev/docs/claude-code.html)を入れると、いつもの Claude Code で、ファイルを変更したターンの終わりに Undo が付きます。クリックひとつでそのターンだけを元に戻し、ほかのターンは残します。途中で止めたターンにも付きます。[Odnu をインストール](#インストール)したら、Claude Code で次を送信してください：

```text
/plugin install odnu --marketplace odnudev/odnu
```

[Codex](https://odnu.dev/docs/codex.html) では、ファイルを変更したターンの終わりに、それを元に戻すために送るメッセージ（`odnu undo 3` など）が表示されます：

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

[Copilot CLI](https://odnu.dev/docs/copilot.html) では、`/odnu:undo` でファイルを変更した最後のターンを元に戻し、`/odnu:turns` でターンを一覧できます：

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

[Grok Build](https://odnu.dev/docs/grok.html) は Claude Code 用のプラグインもそのまま読み込みます。`/odnu:undo` は同じように使え、`/turns` でターンを一覧できます：

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

[Antigravity CLI](https://odnu.dev/docs/antigravity.html) では、`/odnu:undo` でファイルを変更した最後のターンを元に戻し、`/odnu:turns` でターンを一覧できます：

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

[OpenCode](https://odnu.dev/docs/opencode.html) では、メニューで `/odnu:undo` を選ぶとファイルを変更した最後のターンを元に戻し、`/odnu:turns` でターンを選べます：

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

[Droid](https://odnu.dev/docs/droid.html) では、`/odnu-undo` でファイルを変更した最後のターンを元に戻し、`/odnu-turns` でターンを一覧できます：

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## 実際の実行で Undo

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

エージェントの 2 ターン目がテストを壊しましたが、そのターンだけを元に戻すと、テストはまた通りました。途中で何かを待つことはありませんでした。レビュアーを設定していなければ、各ターンは終わった時点で自動的に残され、コマンドひとつで元に戻せる状態のままになります。これは [`scripts/demo/session.sh`](../../scripts/demo/session.sh) を実際に動かしたもので、エージェントにはダミーを使っています。

## インストール

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

x86_64 の Linux（WSL を含む）と macOS に対応しています。スクリプトはダウンロードをリリースのチェックサムと照合し、`odnu` を `~/.local/bin` に置きます。[先に中身を読めます](../../install.sh)。Windows では、PowerShell でこちらを実行すると同じことをし、`odnu` を `PATH` にも追加します。[先に中身を読めます](../../install.ps1)。[Windows で Odnu が今できること](https://odnu.dev/docs/install.html#on-windows)もご覧ください。

```powershell
irm https://odnu.dev/install.ps1 | iex
```

または：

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

続きは[クイックスタート](https://odnu.dev/docs/quick-start.html)にあります。

## 続き（英語）

- [他のツールとの比較](../../README.md#how-it-compares)
- [ドキュメント](../../README.md#documentation)
- [ヘルプ](../../README.md#help)

これは[英語版 README](../../README.md) の翻訳です。内容が異なる場合は英語版が優先します。[翻訳の修正を歓迎します](https://github.com/odnudev/odnu/issues)。
