<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Ausführungsinfrastruktur für KI-Coding-Agenten.</h3>

<p align="center">
  Eine Integration, um Agentenläufe zu starten, zu beobachten, zu prüfen und wiederherzustellen.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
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

**Ein Coding-Agent kann zehn Turns gute Arbeit leisten und einen schlechten. Mit Odnu behältst du die zehn und machst den einen rückgängig.**

- **Jeder Turn wird aufgezeichnet.** Odnu hält jeden Turn eines Agenten fest, sobald er endet: seinen Prompt, die Dateiänderungen und die Befehle. Änderungen über die Shell zählen auch, einschließlich solcher von Subagenten, die gewöhnliche Agenten-Checkpoints übersehen können.
- **Einen Turn rückgängig machen, nicht die Sitzung.** Jeder Turn ist ein eigener Diff. Undo setzt nur die Dateien dieses Turns zurück, ohne andere Arbeit zu stören. Hast du eine davon seitdem bearbeitet, rührt Odnu nichts an.
- **Eine Review-Warteschlange für alle Agenten.** Claude Code, Codex und Gemini CLI an einem Ort. Jeder Turn hat seinen Prompt, seinen Diff, seine Befehle und dein Urteil. Prüfe die Arbeit aller Agenten, ohne zwischen ihren Verläufen zu wechseln.
- **Deine Agenten laufen weiter.** Schließ das Terminal, starte Odnu neu, aktualisiere es, oder es stürzt ab: Deine laufenden Agenten und ihre Sitzungen bleiben erhalten.
- **Sieh, welcher Agent dich braucht.** Agenten melden ihren Status selbst über OSC 7501, wo sie es unterstützen. Bei Agenten, die das nicht tun, leitet Odnu ihn ab. Lass dich benachrichtigen, und prüfe Turns auf dem Handy, behalte sie oder mach sie rückgängig, mit `odnu phone` über dein eigenes privates Netz. [So geht’s](https://odnu.dev/docs/phone.html).
- **Passt dazu, wie du schon arbeitest.** Bleib bei tmux oder Herdr. Mit `odnu wrap -- claude` zeichnest du in jedem Pane Turns auf, ohne seinen Bildschirm zu verändern ([so geht’s](https://odnu.dev/docs/wrap.html)). Mit den Plugins für Claude Code und Codex bekommst du Undo für einzelne Turns direkt in deinem Agenten ([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)). Starte ihn in einer [Docker Sandbox](https://odnu.dev/docs/sandboxes.html), wenn du Isolation brauchst.
- **Dein Repository bleibt deins.** Odnu speichert Snapshots als Git-Trees unter einer eigenen Ref. Deine Branches, HEAD, der Index und der Zustand des Arbeitsverzeichnisses bleiben unberührt.

## Undo, direkt in Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode und Droid

![Claude Code in einem Terminal. Drei Turns enden jeweils mit den geänderten Dateien und einem Undo-Knopf, und ein Bereich daneben zeigt den Diff des zweiten.](../../docs/src/claude-code.png)

Mit dem [Plugin von Odnu](https://odnu.dev/docs/claude-code.html) endet jeder Turn, der Dateien geändert hat, mit einem Undo, in dem Claude Code, das du schon benutzt. Ein Klick macht diesen Turn rückgängig, auch einen, den du mittendrin gestoppt hast, und alle anderen bleiben. [Installiere Odnu](#installation) und schicke dann in Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

In [Codex](https://odnu.dev/docs/codex.html) endet jeder solche Turn mit der Nachricht, die ihn rückgängig macht, etwa `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

In [Copilot CLI](https://odnu.dev/docs/copilot.html) macht `/odnu:undo` den letzten Turn rückgängig, der Dateien geändert hat, und `/odnu:turns` listet die Turns auf:

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

In [Grok Build](https://odnu.dev/docs/grok.html), das auch das Plugin für Claude Code nimmt, funktioniert `/odnu:undo` genauso, und `/turns` listet die Turns auf:

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

In [Antigravity CLI](https://odnu.dev/docs/antigravity.html) macht `/odnu:undo` den letzten Turn rückgängig, der Dateien geändert hat, und `/odnu:turns` listet die Turns auf:

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

In [OpenCode](https://odnu.dev/docs/opencode.html) wählst du im Menü `/odnu:undo`, um den letzten Turn rückgängig zu machen, der Dateien geändert hat, oder `/odnu:turns`, um einen auszuwählen:

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

In [Droid](https://odnu.dev/docs/droid.html) macht `/odnu-undo` den letzten Turn rückgängig, der Dateien geändert hat, und `/odnu-turns` listet die Turns auf:

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## Undo, in einem echten Lauf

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

Der zweite Turn eines Agenten hat die Tests kaputtgemacht, und als nur dieser Turn rückgängig gemacht wurde, liefen sie wieder durch. Unterwegs hat nichts gewartet: Ohne eingerichteten Reviewer wird jeder Turn automatisch behalten, sobald er endet, und bleibt nur einen Befehl vom Undo entfernt. Das ist ein echter Lauf von [`scripts/demo/session.sh`](../../scripts/demo/session.sh), mit einem simulierten Agenten.

## Installation

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Für Linux auf x86_64, auch unter WSL, und macOS. Das Skript prüft den Download gegen die Prüfsummen des Releases und legt `odnu` in `~/.local/bin` ab: [vorher lesen](../../install.sh). Unter Windows macht das hier in PowerShell dasselbe und legt `odnu` auch in deinen `PATH`: [vorher lesen](../../install.ps1), und [was Odnu unter Windows bisher kann](https://odnu.dev/docs/install.html#on-windows).

```powershell
irm https://odnu.dev/install.ps1 | iex
```

Oder:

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

Den Rest findest du im [Schnellstart](https://odnu.dev/docs/quick-start.html).

## Mehr (auf Englisch)

- [Vergleich mit anderen Tools](../../README.md#how-it-compares)
- [Dokumentation](../../README.md#documentation)
- [Hilfe](../../README.md#help)

Übersetzung des [englischen README](../../README.md); bei Abweichungen gilt das englische. [Korrekturen sind willkommen](https://github.com/odnudev/odnu/issues).
