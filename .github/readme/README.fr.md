<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Infrastructure d’exécution pour agents de code IA.</h3>

<p align="center">
  Une seule intégration pour lancer, observer, relire et restaurer les exécutions de vos agents.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">Site</a> ·
  <a href="https://odnu.dev/docs/">Documentation</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">Prise en main</a> ·
  <a href="https://odnu.dev/blog/">Blog</a> ·
  <a href="https://github.com/odnudev/odnu/releases">Versions</a> ·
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
  <a href="README.de.md">Deutsch</a> ·
  Français
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## Pourquoi Odnu

**Un agent de code peut faire dix tours de bon travail et un mauvais. Odnu vous permet de garder les dix et d’annuler celui-là.**

- **Chaque tour est enregistré.** Odnu capture chaque tour d’un agent dès qu’il se termine : son prompt, ses modifications de fichiers et ses commandes. Les modifications faites dans le shell comptent aussi, y compris celles des sous-agents que les points de contrôle habituels des agents peuvent manquer.
- **Annulez un tour, pas la session.** Chaque tour est son propre diff. L’annulation restaure uniquement les fichiers de ce tour, sans toucher au reste du travail. Si vous avez modifié l’un d’eux depuis, Odnu ne touche à rien.
- **Une seule file de revue pour tous les agents.** Claude Code, Codex et Gemini CLI, réunis au même endroit. Chaque tour a son prompt, son diff, ses commandes et votre verdict. Relisez le travail de tous vos agents sans passer d’un historique à l’autre.
- **Vos agents continuent de tourner.** Fermez le terminal, redémarrez Odnu, mettez-le à jour ou relancez-le après un plantage : vos agents en cours et leurs sessions sont toujours là.
- **Sachez quel agent a besoin de vous.** Les agents signalent eux-mêmes leur état via OSC 7501 quand ils le prennent en charge. Odnu le déduit pour ceux qui ne le font pas. Recevez une notification, puis relisez, gardez ou annulez depuis votre téléphone avec `odnu phone`, via votre propre réseau privé. [Comment](https://odnu.dev/docs/phone.html).
- **S’intègre à votre façon de travailler.** Gardez tmux ou Herdr. Utilisez `odnu wrap -- claude` pour enregistrer les tours dans n’importe quel panneau sans changer son écran ([comment](https://odnu.dev/docs/wrap.html)). Utilisez les plugins Claude Code et Codex pour annuler tour par tour directement dans votre agent ([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)). Lancez-le dans une [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) quand vous avez besoin d’isolation.
- **Votre dépôt reste le vôtre.** Odnu stocke les instantanés sous forme d’arbres Git sous sa propre ref. Vos branches, HEAD, l’index et l’état du répertoire de travail restent intacts.

## Undo, dans Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode et Droid

![Claude Code dans un terminal. Trois tours se terminent chacun par les fichiers modifiés et un bouton Undo, et un volet à côté de la conversation montre le diff du deuxième.](../../docs/src/claude-code.png)

Avec le [plugin d’Odnu](https://odnu.dev/docs/claude-code.html), chaque tour qui a modifié des fichiers se termine par un Undo, dans le Claude Code que vous utilisez déjà. Un clic annule ce tour, même un tour arrêté en cours de route, et garde tous les autres. [Installez Odnu](#installation), puis envoyez ceci dans Claude Code :

```text
/plugin install odnu --marketplace odnudev/odnu
```

Dans [Codex](https://odnu.dev/docs/codex.html), chacun de ces tours se termine par le message qui l’annule, par exemple `odnu undo 3` :

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

Dans [Copilot CLI](https://odnu.dev/docs/copilot.html), `/odnu:undo` annule le dernier tour qui a modifié des fichiers, et `/odnu:turns` les liste :

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

Dans [Grok Build](https://odnu.dev/docs/grok.html), qui prend aussi le plugin de Claude Code, `/odnu:undo` fonctionne de la même façon, et `/turns` liste les tours :

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

Dans [Antigravity CLI](https://odnu.dev/docs/antigravity.html), `/odnu:undo` annule le dernier tour qui a modifié des fichiers, et `/odnu:turns` les liste :

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

Dans [OpenCode](https://odnu.dev/docs/opencode.html), choisissez `/odnu:undo` dans son menu pour annuler le dernier tour qui a modifié des fichiers, ou `/odnu:turns` pour en choisir un :

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

Dans [Droid](https://odnu.dev/docs/droid.html), `/odnu-undo` annule le dernier tour qui a modifié des fichiers, et `/odnu-turns` les liste :

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## Undo, dans une exécution réelle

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

Le deuxième tour d’un agent a cassé les tests, et annuler ce seul tour les a fait repasser. Rien n’a attendu en chemin : sans relecteur configuré, chaque tour est gardé automatiquement dès qu’il se termine, et reste annulable d’une seule commande. Voici une vraie exécution de [`scripts/demo/session.sh`](../../scripts/demo/session.sh), avec un agent factice.

## Installation

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Pour Linux sur x86_64, WSL compris, et macOS. Le script vérifie le téléchargement avec les sommes de contrôle de la version et place `odnu` dans `~/.local/bin` : [lisez-le d’abord](../../install.sh). Sous Windows, dans PowerShell, celui-ci fait de même et met aussi `odnu` dans votre `PATH` : [lisez-le d’abord](../../install.ps1), et [ce qu’Odnu fait sous Windows pour l’instant](https://odnu.dev/docs/install.html#on-windows).

```powershell
irm https://odnu.dev/install.ps1 | iex
```

Ou bien :

```sh
brew install odnudev/tap/odnu     # Homebrew sous Linux et macOS
cargo install odnu --locked       # partout où Rust compile
```

## Prise en main

```sh
cd ~/code/my-project              # un dépôt git
odnu run -- claude                # ou codex, gemini
```

Demandez-lui quelque chose. À la fin du tour, appuyez sur Ctrl-b `v` pour voir le diff, puis gardez-le ou annulez-le. Lancez `odnu` seul pour retrouver tout ce qui tourne.

| Touches | |
|---|---|
| Ctrl-b `v` | La file de revue : `y` garde un tour, `u` l’annule |
| Ctrl-b `a` | Aller au prochain agent qui a besoin de vous |
| Ctrl-b `b` | Le tableau : tous les terminaux et ce qu’il leur faut |
| Ctrl-b `c` | Un nouveau shell |
| Ctrl-b `%` / `"` | Diviser côte à côte, ou l’un au-dessus de l’autre |
| Ctrl-b `d` | Se détacher : tout continue de tourner |

Le reste est dans la [prise en main](https://odnu.dev/docs/quick-start.html).

## La suite (en anglais)

- [Comparaison avec d’autres outils](../../README.md#how-it-compares)
- [Documentation](../../README.md#documentation)
- [Aide](../../README.md#help)

Traduction du [README anglais](../../README.md), qui fait foi en cas de différence. [Les corrections sont les bienvenues](https://github.com/odnudev/odnu/issues).
