<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Annulez n’importe quel tour d’un agent.</h3>

<p align="center">
  Un multiplexeur de terminal pour agents de code, où chaque tour est un diff que vous gardez ou annulez.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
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

**tmux garde vos agents en marche, mais ne peut pas annuler le tour qui a tout cassé. Odnu fait les deux.**

Un agent de code enchaîne quelques bons tours, puis l’un d’eux casse quelque chose. Revenir juste avant est pénible : les agents ne font pas de commit après chaque tour, et les checkpoints de Claude Code laissent de côté les fichiers que seules des commandes shell ont modifiés, et la plupart des modifications des sous-agents. Odnu enregistre chaque tour dès qu’il se termine.

- **Annulez un tour, pas la session.** Chaque tour est un diff, modifications faites par le shell comprises. L’annulation ne rétablit que les fichiers de ce tour, et ne touche à rien si vous en avez modifié un depuis.
- **Une seule file de revue pour tous les agents.** Claude Code, Codex et Gemini CLI : chaque tour avec son prompt, son diff, ce qu’il a exécuté et votre verdict.
- **Des agents qui continuent de tourner** quand vous fermez la fenêtre, et même si Odnu redémarre, est mis à jour ou plante.
- **L’état vient des agents eux-mêmes.** Claude Code et Codex signalent le leur par OSC 7501, et Odnu le déduit pour les autres : vous voyez lequel a besoin de vous.
- **Sur votre téléphone aussi.** `odnu phone` y affiche ce qui a besoin de vous, tous les terminaux et les boutons pour garder ou annuler chaque tour, par un réseau privé à vous. Il vous prévient quand un agent a besoin de vous en votre absence. [Comment](https://odnu.dev/docs/phone.html).
- **Vous utilisez déjà tmux ou Herdr ? Gardez-le.** `odnu wrap -- claude` dans n’importe quel panneau enregistre les tours de cet agent sans toucher à son écran. [Comment](https://odnu.dev/docs/wrap.html).
- **Claude Code et Codex dans n’importe quelle fenêtre, avec un plugin.** Il enregistre les tours où que vous les utilisiez, y compris dans T3 Code. Chaque tour qui a modifié des fichiers se termine, dans Claude Code, par un Undo à cliquer et, dans Codex, par le message qui l’annule. Comment : [Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html).
- **Un bac à sable si vous le voulez.** `odnu run --sandbox -- claude` lance l’agent dans une [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) et enregistre ses tours.
- **Votre dépôt reste intact.** Les instantanés sont des arbres git sous une seule ref propre à Odnu : vos branches, l’index, HEAD et `git status` ne changent pas.

## Undo, dans Claude Code et Codex

![Claude Code dans un terminal. Trois tours se terminent chacun par les fichiers modifiés et un bouton Undo, et un volet à côté de la conversation montre le diff du deuxième.](../../docs/src/claude-code.png)

Avec le [plugin d’Odnu](https://odnu.dev/docs/claude-code.html), chaque tour qui a modifié des fichiers se termine par un Undo, dans le Claude Code que vous utilisez déjà. Un clic annule ce tour, même un tour arrêté en cours de route, et garde tous les autres. [Installez Odnu](#installation), puis envoyez ceci dans Claude Code :

```text
/plugin install odnu --marketplace odnudev/odnu
```

Dans [Codex](https://odnu.dev/docs/codex.html), chacun de ces tours se termine par le message qui l’annule, par exemple `odnu undo 3` :

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## Installation

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Pour Linux sur x86_64, WSL compris, et macOS. Le script vérifie le téléchargement avec les sommes de contrôle de la version et place `odnu` dans `~/.local/bin` : [lisez-le d’abord](../../install.sh). Ou bien :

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

## La suite (en anglais)

- [Comparaison avec d’autres outils](../../README.md#how-it-compares)
- [Documentation](../../README.md#documentation)
- [Aide](../../README.md#help)

Traduction du [README anglais](../../README.md), qui fait foi en cas de différence. [Les corrections sont les bienvenues](https://github.com/odnudev/odnu/issues).
