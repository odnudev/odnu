<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">AI 코딩 에이전트를 위한 실행 인프라.</h3>

<p align="center">
  하나의 통합으로 에이전트 실행을 돌리고, 관찰하고, 리뷰하고, 복구합니다.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">웹사이트</a> ·
  <a href="https://odnu.dev/docs/">문서</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">빠른 시작</a> ·
  <a href="https://odnu.dev/blog/">블로그</a> ·
  <a href="https://github.com/odnudev/odnu/releases">릴리스</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  한국어 ·
  <a href="README.hi.md">हिन्दी</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## 왜 Odnu인가

**코딩 에이전트는 좋은 턴을 열 번 하고도 나쁜 턴을 한 번 할 수 있습니다. Odnu로는 열 번은 그대로 두고 그 한 번만 되돌릴 수 있습니다.**

- **모든 턴이 기록됩니다.** Odnu는 에이전트의 각 턴이 끝나는 즉시 그 턴을 기록합니다. 프롬프트, 파일 변경, 실행한 명령까지요. 셸로 한 편집도 포함되며, 일반적인 에이전트 체크포인트가 놓칠 수 있는 서브에이전트의 변경도 기록합니다.
- **세션이 아니라 턴 하나만 되돌리기.** 각 턴은 독립된 diff입니다. 되돌리기는 그 턴의 파일만 복원하고 다른 작업은 건드리지 않습니다. 그 뒤에 그중 하나라도 직접 수정했다면 Odnu는 아무것도 바꾸지 않습니다.
- **모든 에이전트를 위한 하나의 리뷰 큐.** Claude Code, Codex, Gemini CLI를 한곳에서. 각 턴에는 프롬프트, diff, 명령, 그리고 당신의 판정이 있습니다. 에이전트마다 기록을 오가지 않고 모든 작업을 리뷰할 수 있습니다.
- **에이전트는 계속 실행됩니다.** 터미널을 닫거나, Odnu를 재시작하거나 업그레이드하거나, 충돌에서 복구해도 실행 중인 에이전트와 그 세션은 그대로 유지됩니다.
- **어떤 에이전트가 당신을 기다리는지 알 수 있습니다.** 지원하는 에이전트는 OSC 7501로 자신의 상태를 보고하고, 그렇지 않은 에이전트의 상태는 Odnu가 추론합니다. 알림을 받고, `odnu phone`으로 휴대폰에서 리뷰하고 유지하거나 되돌릴 수 있습니다. 당신만의 사설 네트워크를 통해서요. [방법](https://odnu.dev/docs/phone.html).
- **지금 일하는 방식 그대로.** tmux나 Herdr를 계속 쓰세요. `odnu wrap -- claude`로 어떤 패널에서든 화면을 바꾸지 않고 턴을 기록할 수 있습니다([방법](https://odnu.dev/docs/wrap.html)). Claude Code와 Codex 플러그인으로 에이전트 안에서 바로 턴 단위 Undo를 쓸 수 있습니다([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)). 격리가 필요하면 [Docker Sandbox](https://odnu.dev/docs/sandboxes.html)에서 실행하세요.
- **저장소는 당신의 것입니다.** Odnu는 스냅샷을 자체 ref 아래 Git 트리로 저장합니다. 브랜치, HEAD, 인덱스, 작업 트리 상태는 그대로입니다.

## Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode, Droid 안에서 Undo

![터미널의 Claude Code. 세 턴이 각각 바꾼 파일과 Undo 버튼으로 끝나고, 대화 옆 창에 두 번째 턴의 diff가 보인다.](../../docs/src/claude-code.png)

[Odnu 플러그인](https://odnu.dev/docs/claude-code.html)을 쓰면, 이미 쓰고 있는 Claude Code에서 파일을 바꾼 턴이 모두 Undo로 끝납니다. 한 번 클릭하면 그 턴만 되돌리고 나머지는 모두 남습니다. 중간에 멈춘 턴도 마찬가지입니다. [Odnu를 설치](#설치)한 다음 Claude Code에 이렇게 보내세요:

```text
/plugin install odnu --marketplace odnudev/odnu
```

[Codex](https://odnu.dev/docs/codex.html)에서는 그런 턴이 되돌릴 때 보낼 메시지로 끝납니다. 예를 들면 `odnu undo 3`입니다:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

[Copilot CLI](https://odnu.dev/docs/copilot.html)에서는 `/odnu:undo`로 파일을 바꾼 마지막 턴을 되돌리고, `/odnu:turns`로 턴 목록을 볼 수 있습니다:

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

[Grok Build](https://odnu.dev/docs/grok.html)는 Claude Code용 플러그인도 그대로 읽습니다. `/odnu:undo`는 똑같이 쓰고, `/turns`로 턴 목록을 볼 수 있습니다:

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

[Antigravity CLI](https://odnu.dev/docs/antigravity.html)에서는 `/odnu:undo`로 파일을 바꾼 마지막 턴을 되돌리고, `/odnu:turns`로 턴 목록을 볼 수 있습니다:

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

[OpenCode](https://odnu.dev/docs/opencode.html)에서는 메뉴에서 `/odnu:undo`를 골라 파일을 바꾼 마지막 턴을 되돌리고, `/odnu:turns`로 턴을 고를 수 있습니다:

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

[Droid](https://odnu.dev/docs/droid.html)에서는 `/odnu-undo`로 파일을 바꾼 마지막 턴을 되돌리고, `/odnu-turns`로 턴 목록을 볼 수 있습니다:

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## 실제 실행에서 Undo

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

에이전트의 두 번째 턴이 테스트를 깨뜨렸고, 그 턴 하나만 되돌리자 테스트가 다시 통과했습니다. 중간에 멈춰 기다린 것은 없었습니다. 리뷰어를 설정하지 않으면 각 턴은 끝나는 즉시 자동으로 유지되고, 명령 하나로 언제든 되돌릴 수 있습니다. 이것은 [`scripts/demo/session.sh`](../../scripts/demo/session.sh)를 실제로 실행한 결과이며, 에이전트는 가짜입니다.

## 설치

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

x86_64 Linux(WSL 포함)와 macOS를 지원합니다. 스크립트는 다운로드한 파일을 릴리스 체크섬과 대조하고 `odnu`를 `~/.local/bin`에 넣습니다. [먼저 읽어 보세요](../../install.sh). Windows에서는 PowerShell에서 이 명령이 같은 일을 하고 `odnu`를 `PATH`에도 추가합니다. [먼저 읽어 보세요](../../install.ps1). [Windows에서 지금 Odnu가 하는 일](https://odnu.dev/docs/install.html#on-windows)도 참고하세요.

```powershell
irm https://odnu.dev/install.ps1 | iex
```

또는:

```sh
brew install odnudev/tap/odnu     # Linux와 macOS의 Homebrew
cargo install odnu --locked       # Rust가 빌드되는 곳 어디서나
```

## 빠른 시작

```sh
cd ~/code/my-project              # git 저장소
odnu run -- claude                # 또는 codex, gemini
```

무언가를 시켜 보세요. 턴이 끝나면 Ctrl-b `v`를 눌러 diff를 보고 유지하거나 되돌리세요. `odnu`만 실행하면 실행 중인 모든 것으로 돌아갑니다.

| 키 | |
|---|---|
| Ctrl-b `v` | 리뷰 대기열: `y`는 유지, `u`는 되돌리기 |
| Ctrl-b `a` | 나를 필요로 하는 다음 에이전트로 이동 |
| Ctrl-b `b` | 보드: 모든 터미널과 각각에 필요한 것 |
| Ctrl-b `c` | 새 셸 |
| Ctrl-b `%` / `"` | 좌우 분할 또는 상하 분할 |
| Ctrl-b `d` | 분리: 모두 계속 실행됩니다 |

나머지는 [빠른 시작](https://odnu.dev/docs/quick-start.html)에 있습니다.

## 더 보기 (영어)

- [다른 도구와 비교](../../README.md#how-it-compares)
- [문서](../../README.md#documentation)
- [도움말](../../README.md#help)

이 문서는 [영어 README](../../README.md)의 번역이며, 내용이 다르면 영어판이 우선합니다. [번역 수정을 환영합니다](https://github.com/odnudev/odnu/issues).
