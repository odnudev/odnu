<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Deshaz cualquier turno de un agente.</h3>

<p align="center">
  Un multiplexor de terminal para agentes de código en el que cada turno es un diff que puedes conservar o deshacer.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_WSL-555" alt="Runs on Linux, macOS and WSL">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">Web</a> ·
  <a href="https://odnu.dev/docs/">Documentación</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">Primeros pasos</a> ·
  <a href="https://odnu.dev/blog/">Blog</a> ·
  <a href="https://github.com/odnudev/odnu/releases">Versiones</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.hi.md">हिन्दी</a> ·
  Español ·
  <a href="README.pt-BR.md">Português (Brasil)</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## Por qué Odnu

**tmux mantiene tus agentes en marcha, pero no puede deshacer el turno que rompió algo. Odnu hace las dos cosas.**

Un agente de código hace bien unos cuantos turnos y, de pronto, uno rompe algo. Volver justo al momento anterior es engorroso: los agentes no hacen un commit después de cada turno, y los checkpoints de Claude Code no incluyen los archivos que solo cambiaron los comandos de shell, ni la mayoría de los cambios de los subagentes. Odnu registra cada turno en cuanto termina.

- **Deshaz un turno, no la sesión.** Cada turno es un diff, incluidos los cambios hechos desde la shell. Al deshacerlo solo se restauran los archivos de ese turno, y no se toca nada si has editado alguno después.
- **Una sola cola de revisión para todos los agentes.** Claude Code, Codex y Gemini CLI: cada turno con su prompt, su diff, lo que ejecutó y tu veredicto.
- **Agentes que siguen en marcha** cuando cierras la ventana, y también si Odnu se reinicia, se actualiza o falla.
- **El estado lo dan los propios agentes.** Claude Code y Codex informan del suyo por OSC 7501, y Odnu lo deduce para los que no lo hacen, así que ves cuál te necesita.
- **También en el móvil.** `odnu phone` te muestra en el móvil lo que te necesita, todas las terminales y los botones para conservar o deshacer cada turno, a través de una red privada tuya. Te avisa cuando un agente te necesita y no estás delante. [Cómo](https://odnu.dev/docs/phone.html).
- **¿Ya usas tmux o Herdr? Quédate con él.** `odnu wrap -- claude` en cualquier panel registra los turnos de ese agente sin alterar su pantalla. [Cómo](https://odnu.dev/docs/wrap.html).
- **Claude Code y Codex en cualquier ventana, con un plugin.** Registra los turnos dondequiera que los uses, también en T3 Code. Cada turno que cambió archivos termina en Claude Code con un Undo en el que hacer clic, y en Codex con el mensaje que lo deshace. Cómo: [Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html).
- **Un sandbox cuando lo quieras.** `odnu run --sandbox -- claude` ejecuta el agente en un [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) y registra sus turnos.
- **Tu repositorio, intacto.** Las instantáneas son árboles de git bajo una única ref propia de Odnu: tus ramas, el índice, HEAD y `git status` quedan como estaban.

## Undo, dentro de Claude Code y Codex

![Claude Code en una terminal. Tres turnos terminan cada uno con los archivos que cambiaron y un botón Undo, y un panel junto a la conversación muestra el diff del segundo.](../../docs/src/claude-code.png)

Con el [plugin de Odnu](https://odnu.dev/docs/claude-code.html), cada turno que cambió archivos termina con un Undo, en el mismo Claude Code que ya usas. Un clic deshace ese turno, también uno que detuviste a medias, y conserva todos los demás. [Instala Odnu](#instalación) y luego envía esto en Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

En [Codex](https://odnu.dev/docs/codex.html), cada uno de esos turnos termina con el mensaje que lo deshace, como `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## Instalación

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Para Linux en x86_64, incluido WSL, y macOS. El script comprueba la descarga con las sumas de verificación de la versión y deja `odnu` en `~/.local/bin`: [léelo antes](../../install.sh). O bien:

```sh
brew install odnudev/tap/odnu     # Homebrew en Linux y macOS
cargo install odnu --locked       # donde compile Rust
```

## Primeros pasos

```sh
cd ~/code/my-project              # un repositorio git
odnu run -- claude                # o codex, gemini
```

Pídele algo. Cuando termine el turno, pulsa Ctrl-b `v` para ver el diff y conservarlo o deshacerlo. Ejecuta `odnu` a secas para volver a todo lo que está en marcha.

| Teclas | |
|---|---|
| Ctrl-b `v` | La cola de revisión: `y` conserva un turno, `u` lo deshace |
| Ctrl-b `a` | Ir al siguiente agente que te necesita |
| Ctrl-b `b` | El tablero: todos los terminales y lo que necesita cada uno |
| Ctrl-b `c` | Una shell nueva |
| Ctrl-b `%` / `"` | Dividir en vertical u horizontal |
| Ctrl-b `d` | Salir: todo sigue en marcha |

## Más (en inglés)

- [Comparación con otras herramientas](../../README.md#how-it-compares)
- [Documentación](../../README.md#documentation)
- [Ayuda](../../README.md#help)

Traducción del [README en inglés](../../README.md), que es el que vale si hay diferencias. [Se agradecen las correcciones](https://github.com/odnudev/odnu/issues).
