<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">面向 AI 编程智能体的执行基础设施。</h3>

<p align="center">
  只需一次集成，即可运行、观测、审查并恢复智能体的每一次执行。
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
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

**编程智能体可能做了十轮好工作，却有一轮做坏了。Odnu 让你保留那十轮，只撤销那一轮。**

- **每一轮都有记录。** 智能体的每一轮一结束，Odnu 就会记录下来：它的提示、文件改动和执行的命令。通过 shell 做的修改也算在内，包括普通智能体检查点可能漏掉的子智能体改动。
- **撤销一轮，而不是整个会话。** 每一轮都是独立的 diff。撤销只还原这一轮的文件，不影响其他工作。如果此后你编辑过其中任何一个文件，Odnu 不会做任何更改。
- **所有智能体共用一个审查队列。** Claude Code、Codex 和 Gemini CLI 集中在一处。每一轮都包含提示词、diff、命令和你的判定。审查所有智能体的工作，无需在它们各自的历史之间来回切换。
- **你的智能体会一直运行。** 关闭终端、重启或升级 Odnu，或从崩溃中恢复，正在运行的智能体和它们的会话都会保留。
- **知道哪个智能体需要你。** 支持的智能体会通过 OSC 7501 报告自己的状态，不支持的由 Odnu 推断。收到通知后，用 `odnu phone` 在手机上审查、保留或撤销，全程走你自己的私有网络。[用法](https://odnu.dev/docs/phone.html)。
- **契合你现有的工作方式。** 继续用 tmux 或 Herdr。用 `odnu wrap -- claude` 就能在任意窗格里记录每一轮，而不改变它的画面（[用法](https://odnu.dev/docs/wrap.html)）。用 Claude Code 和 Codex 的插件，直接在智能体里按轮撤销（[Claude Code](https://odnu.dev/docs/claude-code.html)、[Codex](https://odnu.dev/docs/codex.html)）。需要隔离时，可以在 [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) 中运行。
- **仓库仍然是你的。** Odnu 把快照存为 Git 树，放在它自己的 ref 下。你的分支、HEAD、索引和工作区状态都不会被改动。

## 在 Claude Code、Codex、Copilot CLI、Grok Build、Antigravity CLI、OpenCode 和 Droid 里直接 Undo

![终端里的 Claude Code。三轮的末尾各有改动过的文件和一个 Undo 按钮，对话旁边的面板显示第二轮的 diff。](../../docs/src/claude-code.png)

装上 [Odnu 的插件](https://odnu.dev/docs/claude-code.html)，在你已经在用的 Claude Code 里，每个改动过文件的轮次末尾都有一个 Undo。点一下只撤销这一轮，其他轮次都保留；中途停下的轮次也一样。先[安装 Odnu](#安装)，然后在 Claude Code 中发送：

```text
/plugin install odnu --marketplace odnudev/odnu
```

在 [Codex](https://odnu.dev/docs/codex.html) 里，这样的轮次末尾会写明撤销它要发送的消息，比如 `odnu undo 3`：

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

在 [Copilot CLI](https://odnu.dev/docs/copilot.html) 里，`/odnu:undo` 撤销最近一次改动过文件的那一轮，`/odnu:turns` 列出所有轮次：

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

[Grok Build](https://odnu.dev/docs/grok.html) 也会读取 Claude Code 的插件，`/odnu:undo` 用法相同，`/turns` 列出所有轮次：

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

在 [Antigravity CLI](https://odnu.dev/docs/antigravity.html) 里，`/odnu:undo` 撤销最近一次改动过文件的那一轮，`/odnu:turns` 列出所有轮次：

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

在 [OpenCode](https://odnu.dev/docs/opencode.html) 里，在菜单中选 `/odnu:undo` 撤销最近一次改动过文件的那一轮，选 `/odnu:turns` 挑出某一轮：

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

在 [Droid](https://odnu.dev/docs/droid.html) 里，`/odnu-undo` 撤销最近一次改动过文件的那一轮，`/odnu-turns` 列出所有轮次：

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## 在真实运行中 Undo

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

智能体的第二轮把测试弄坏了，只撤销这一轮，测试就又通过了。中途没有任何等待：没有设置审查者时，每一轮一结束就自动保留，而撤销始终只差一条命令。这是 [`scripts/demo/session.sh`](../../scripts/demo/session.sh) 的一次真实运行，用的是模拟的智能体。

## 安装

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

支持 x86_64 的 Linux（包括 WSL）和 macOS。脚本会用发布版的校验和核对下载内容，并把 `odnu` 放到 `~/.local/bin`：[可以先读一遍脚本](../../install.sh)。在 Windows 上，在 PowerShell 中运行这一行效果相同，还会把 `odnu` 加入你的 `PATH`：[可以先读一遍脚本](../../install.ps1)，另见 [Odnu 目前在 Windows 上能做什么](https://odnu.dev/docs/install.html#on-windows)。

```powershell
irm https://odnu.dev/install.ps1 | iex
```

或者：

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

其余内容见[快速上手](https://odnu.dev/docs/quick-start.html)。

## 更多内容（英文）

- [对比其他工具](../../README.md#how-it-compares)
- [文档](../../README.md#documentation)
- [帮助](../../README.md#help)

本文译自[英文 README](../../README.md)，如有出入，以英文为准。[欢迎指正翻译](https://github.com/odnudev/odnu/issues)。
