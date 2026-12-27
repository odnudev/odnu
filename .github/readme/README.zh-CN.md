<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">智能体的每一轮，都能撤销。</h3>

<p align="center">
  面向编程智能体的终端复用器：每一轮都是一份 diff，可以保留，也可以撤销。
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">官网</a> ·
  <a href="https://odnu.dev/docs/">文档</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">快速上手</a> ·
  <a href="https://odnu.dev/blog/">博客</a> ·
  <a href="https://github.com/odnudev/odnu/releases">版本发布</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  简体中文 ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.hi.md">हिन्दी</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## 为什么用 Odnu

**tmux 能让智能体一直运行，但撤销不了搞坏代码的那一轮。Odnu 两样都行。**

编程智能体顺利完成几轮工作后，某一轮把东西弄坏了。要回到那一轮之前很麻烦：智能体不会每轮都提交，而 Claude Code 的检查点不包含只由 shell 命令修改的文件，也不包含子智能体的大部分修改。Odnu 会在每一轮结束时把它记录下来。

- **撤销一轮，而不是整个会话。** 每一轮都是一份 diff，包括通过 shell 做的修改。撤销只还原这一轮改过的文件；如果之后你改过其中某个文件，它什么都不会动。
- **所有智能体共用一个审查队列。** Claude Code、Codex 和 Gemini CLI 的每一轮，都带有提示词、diff、执行过的命令和你的结论。
- **智能体持续运行。** 关闭窗口后不会停，Odnu 自身重启、升级或崩溃时也不会停。
- **状态来自智能体自己。** Claude Code 和 Codex 通过 OSC 7501 报告状态；对不报告的智能体，Odnu 会推断。谁在等你，一眼就能看到。
- **手机上也能用。** `odnu phone` 通过你自己的私有网络，把等你处理的事、每个终端，以及每一轮的保留和撤销都放到手机上。你不在电脑前时，有智能体需要你，手机就会提醒你。[用法](https://odnu.dev/docs/phone.html)。
- **已经在用 tmux 或 Herdr？继续用。** 在任意窗格中运行 `odnu wrap -- claude`，就会记录该智能体的每一轮，屏幕显示保持原样。[用法](https://odnu.dev/docs/wrap.html)。
- **任意窗口里的 Claude Code 和 Codex，装个插件就行。** 无论在哪里运行它们，包括 T3 Code，插件都会记录每一轮。凡是改动过文件的轮次，在 Claude Code 里末尾有一个 Undo 按钮，点一下就能撤销；在 Codex 里末尾会写明撤销它要发送的消息。用法：[Claude Code](https://odnu.dev/docs/claude-code.html)、[Codex](https://odnu.dev/docs/codex.html)。
- **需要时可以用沙箱。** `odnu run --sandbox -- claude` 在 [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) 中运行智能体，并照样记录每一轮。
- **不动你的仓库。** 快照是 git tree，保存在 Odnu 自己的一个 ref 下：分支、索引、HEAD 和 `git status` 都保持原样。

## 在 Claude Code 和 Codex 里直接 Undo

![终端里的 Claude Code。三轮的末尾各有改动过的文件和一个 Undo 按钮，对话旁边的面板显示第二轮的 diff。](../../docs/src/claude-code.png)

装上 [Odnu 的插件](https://odnu.dev/docs/claude-code.html)，在你已经在用的 Claude Code 里，每个改动过文件的轮次末尾都有一个 Undo。点一下只撤销这一轮，其他轮次都保留；中途停下的轮次也一样。先[安装 Odnu](#安装)，然后在 Claude Code 中发送：

```text
/plugin install odnu --marketplace odnudev/odnu
```

在 [Codex](https://odnu.dev/docs/codex.html) 里，这样的轮次末尾会写明撤销它要发送的消息，比如 `odnu undo 3`：

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## 安装

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

支持 x86_64 的 Linux（包括 WSL）和 macOS。脚本会用发布版的校验和核对下载内容，并把 `odnu` 放到 `~/.local/bin`：[可以先读一遍脚本](../../install.sh)。或者：

```sh
brew install odnudev/tap/odnu     # Linux 和 macOS 上的 Homebrew
cargo install odnu --locked       # 任何能编译 Rust 的地方
```

## 快速上手

```sh
cd ~/code/my-project              # 一个 git 仓库
odnu run -- claude                # 或 codex、gemini
```

给它一个任务。这一轮结束后，按 Ctrl-b `v` 查看 diff，然后保留或撤销。单独运行 `odnu`，就能回到所有正在运行的终端。

| 按键 | |
|---|---|
| Ctrl-b `v` | 审查队列：`y` 保留，`u` 撤销 |
| Ctrl-b `a` | 跳到下一个需要你的智能体 |
| Ctrl-b `b` | 看板：所有终端，以及它们各自需要什么 |
| Ctrl-b `c` | 新建 shell |
| Ctrl-b `%` / `"` | 左右分屏，或上下分屏 |
| Ctrl-b `d` | 脱离：一切继续运行 |

## 更多内容（英文）

- [对比其他工具](../../README.md#how-it-compares)
- [文档](../../README.md#documentation)
- [帮助](../../README.md#help)

本文译自[英文 README](../../README.md)，如有出入，以英文为准。[欢迎指正翻译](https://github.com/odnudev/odnu/issues)。
