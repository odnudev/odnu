<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">에이전트의 모든 턴을 되돌릴 수 있습니다.</h3>

<p align="center">
  코딩 에이전트를 위한 터미널 멀티플렉서. 모든 턴이 유지하거나 되돌릴 수 있는 diff가 됩니다.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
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

**tmux는 에이전트를 계속 실행하지만, 문제를 일으킨 턴을 되돌리지는 못합니다. Odnu는 둘 다 합니다.**

코딩 에이전트가 몇 턴을 잘 해내다가 어느 한 턴에서 무언가를 망가뜨립니다. 그 직전으로 돌아가기는 번거롭습니다. 에이전트는 매 턴 커밋하지 않고, Claude Code의 체크포인트에는 셸 명령으로만 바뀐 파일과 서브에이전트가 한 수정 대부분이 빠집니다. Odnu는 턴이 끝날 때마다 기록합니다.

- **세션이 아니라 한 턴만 되돌립니다.** 각 턴은 셸로 한 수정까지 포함한 diff입니다. 되돌리기는 그 턴의 파일만 복원하며, 이후 직접 수정한 파일이 하나라도 있으면 아무것도 건드리지 않습니다.
- **모든 에이전트를 위한 하나의 리뷰 대기열.** Claude Code, Codex, Gemini CLI의 각 턴을 프롬프트, diff, 실행한 내용, 내 판정과 함께 보여 줍니다.
- **계속 실행되는 에이전트.** 창을 닫아도, Odnu 자체가 재시작되거나 업그레이드되거나 충돌해도 멈추지 않습니다.
- **상태는 에이전트가 직접 알립니다.** Claude Code와 Codex는 OSC 7501로 상태를 보고하고, 보고하지 않는 에이전트는 Odnu가 추정합니다. 누가 나를 기다리는지 알 수 있습니다.
- **휴대폰에서도.** `odnu phone`은 나를 기다리는 것, 모든 터미널, 각 턴을 유지하거나 되돌리는 버튼을 나만의 사설 네트워크로 휴대폰에 보여 줍니다. 자리를 비운 사이 에이전트가 나를 필요로 하면 알림이 옵니다. [방법](https://odnu.dev/docs/phone.html).
- **이미 tmux나 Herdr를 쓴다면 그대로 쓰세요.** 어느 창에서든 `odnu wrap -- claude`로 그 에이전트의 턴을 기록하며, 화면은 그대로입니다. [방법](https://odnu.dev/docs/wrap.html).
- **Claude Code도 Codex도, 플러그인으로 어느 창에서나.** T3 Code를 포함해 어디서 실행하든 턴을 기록합니다. 파일을 바꾼 턴은 Claude Code에서는 바로 누를 수 있는 Undo로, Codex에서는 그 턴을 되돌릴 때 보낼 메시지로 끝납니다. 방법: [Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html).
- **원하면 샌드박스에서.** `odnu run --sandbox -- claude`는 에이전트를 [Docker Sandbox](https://odnu.dev/docs/sandboxes.html)에서 실행하고 턴도 기록합니다.
- **저장소는 그대로입니다.** 스냅샷은 Odnu 전용 ref 하나 아래의 git tree입니다. 브랜치, 인덱스, HEAD, `git status`는 바뀌지 않습니다.

## Claude Code와 Codex 안에서 Undo

![터미널의 Claude Code. 세 턴이 각각 바꾼 파일과 Undo 버튼으로 끝나고, 대화 옆 창에 두 번째 턴의 diff가 보인다.](../../docs/src/claude-code.png)

[Odnu 플러그인](https://odnu.dev/docs/claude-code.html)을 쓰면, 이미 쓰고 있는 Claude Code에서 파일을 바꾼 턴이 모두 Undo로 끝납니다. 한 번 클릭하면 그 턴만 되돌리고 나머지는 모두 남습니다. 중간에 멈춘 턴도 마찬가지입니다. [Odnu를 설치](#설치)한 다음 Claude Code에 이렇게 보내세요:

```text
/plugin install odnu --marketplace odnudev/odnu
```

[Codex](https://odnu.dev/docs/codex.html)에서는 그런 턴이 되돌릴 때 보낼 메시지로 끝납니다. 예를 들면 `odnu undo 3`입니다:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## 설치

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

x86_64 Linux(WSL 포함)와 macOS를 지원합니다. 스크립트는 다운로드한 파일을 릴리스 체크섬과 대조하고 `odnu`를 `~/.local/bin`에 넣습니다. [먼저 읽어 보세요](../../install.sh). 또는:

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

## 더 보기 (영어)

- [다른 도구와 비교](../../README.md#how-it-compares)
- [문서](../../README.md#documentation)
- [도움말](../../README.md#help)

이 문서는 [영어 README](../../README.md)의 번역이며, 내용이 다르면 영어판이 우선합니다. [번역 수정을 환영합니다](https://github.com/odnudev/odnu/issues).
