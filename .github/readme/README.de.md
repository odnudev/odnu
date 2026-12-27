<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Jeder Agenten-Turn lässt sich rückgängig machen.</h3>

<p align="center">
  Ein Terminal-Multiplexer für Coding-Agenten, der jeden Turn zu einem Diff macht, den du behältst oder rückgängig machst.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">Website</a> ·
  <a href="https://odnu.dev/docs/">Doku</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">Schnellstart</a> ·
  <a href="https://odnu.dev/blog/">Blog</a> ·
  <a href="https://github.com/odnudev/odnu/releases">Releases</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.hi.md">हिन्दी</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  Deutsch ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## Warum Odnu

**tmux hält deine Agenten am Laufen, kann aber den Turn nicht rückgängig machen, der etwas kaputt gemacht hat. Odnu kann beides.**

Ein Coding-Agent arbeitet ein paar Turns lang gut, dann macht einer etwas kaputt. Genau zum Stand davor zurückzukommen ist mühsam: Agenten committen nicht nach jedem Turn, und in den Checkpoints von Claude Code fehlen Dateien, die nur Shell-Befehle geändert haben, und die meisten Änderungen von Subagenten. Odnu zeichnet jeden Turn auf, sobald er endet.

- **Einen Turn rückgängig machen, nicht die Sitzung.** Jeder Turn ist ein Diff, auch mit Änderungen über die Shell. Nur die Dateien dieses Turns werden zurückgesetzt, und gar nichts, wenn du eine davon seitdem bearbeitet hast.
- **Eine Review-Warteschlange für alle Agenten.** Claude Code, Codex und Gemini CLI: jeder Turn mit Prompt, Diff, ausgeführten Befehlen und deinem Urteil.
- **Agenten, die weiterlaufen,** wenn du das Fenster schließt, und auch, wenn Odnu selbst neu startet, aktualisiert wird oder abstürzt.
- **Der Status kommt von den Agenten selbst.** Claude Code und Codex melden ihren über OSC 7501, bei allen anderen leitet Odnu ihn ab. So siehst du, wer dich braucht.
- **Auch auf dem Handy.** `odnu phone` zeigt dir auf dem Handy, was dich braucht, jedes Terminal und die Knöpfe, mit denen du jeden Turn behältst oder rückgängig machst, über dein eigenes privates Netz. Es meldet sich, wenn ein Agent dich braucht und du nicht am Rechner bist. [So geht’s](https://odnu.dev/docs/phone.html).
- **Du nutzt schon tmux oder Herdr? Bleib dabei.** `odnu wrap -- claude` zeichnet in jedem Pane die Turns dieses Agenten auf und lässt seinen Bildschirm unverändert. [So geht’s](https://odnu.dev/docs/wrap.html).
- **Claude Code und Codex in jedem Fenster, mit einem Plugin.** Es zeichnet die Turns auf, wo immer du die beiden benutzt, auch in T3 Code. Jeder, der Dateien geändert hat, endet in Claude Code mit einem Undo zum Anklicken und in Codex mit der Nachricht, die ihn rückgängig macht. So geht’s: [Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html).
- **Eine Sandbox, wenn du sie willst.** `odnu run --sandbox -- claude` startet den Agenten in einer [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) und zeichnet seine Turns auf.
- **Dein Repository bleibt unberührt.** Snapshots sind Git-Trees unter einer einzigen, Odnu eigenen Ref: Branches, Index, HEAD und `git status` bleiben, wie sie waren.

## Undo, direkt in Claude Code und Codex

![Claude Code in einem Terminal. Drei Turns enden jeweils mit den geänderten Dateien und einem Undo-Knopf, und ein Bereich daneben zeigt den Diff des zweiten.](../../docs/src/claude-code.png)

Mit dem [Plugin von Odnu](https://odnu.dev/docs/claude-code.html) endet jeder Turn, der Dateien geändert hat, mit einem Undo, in dem Claude Code, das du schon benutzt. Ein Klick macht diesen Turn rückgängig, auch einen, den du mittendrin gestoppt hast, und alle anderen bleiben. [Installiere Odnu](#installation) und schicke dann in Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

In [Codex](https://odnu.dev/docs/codex.html) endet jeder solche Turn mit der Nachricht, die ihn rückgängig macht, etwa `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## Installation

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Für Linux auf x86_64, auch unter WSL, und macOS. Das Skript prüft den Download gegen die Prüfsummen des Releases und legt `odnu` in `~/.local/bin` ab: [vorher lesen](../../install.sh). Oder:

```sh
brew install odnudev/tap/odnu     # Homebrew unter Linux und macOS
cargo install odnu --locked       # überall, wo Rust baut
```

## Schnellstart

```sh
cd ~/code/my-project              # ein Git-Repository
odnu run -- claude                # oder codex, gemini
```

Gib ihm eine Aufgabe. Wenn der Turn endet, siehst du mit Ctrl-b `v` den Diff und behältst ihn oder machst ihn rückgängig. Mit `odnu` allein kommst du zu allem zurück, was läuft.

| Tasten | |
|---|---|
| Ctrl-b `v` | Die Review-Warteschlange: `y` behält einen Turn, `u` macht ihn rückgängig |
| Ctrl-b `a` | Zum nächsten Agenten, der dich braucht |
| Ctrl-b `b` | Das Board: alle Terminals und was sie brauchen |
| Ctrl-b `c` | Eine neue Shell |
| Ctrl-b `%` / `"` | Nebeneinander oder übereinander teilen |
| Ctrl-b `d` | Trennen: alles läuft weiter |

## Mehr (auf Englisch)

- [Vergleich mit anderen Tools](../../README.md#how-it-compares)
- [Dokumentation](../../README.md#documentation)
- [Hilfe](../../README.md#help)

Übersetzung des [englischen README](../../README.md); bei Abweichungen gilt das englische. [Korrekturen sind willkommen](https://github.com/odnudev/odnu/issues).
