<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Infraestructura de ejecución para agentes de código con IA.</h3>

<p align="center">
  Una sola integración para ejecutar, observar, revisar y recuperar las ejecuciones de tus agentes.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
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

**Un agente de código puede hacer diez turnos de buen trabajo y uno malo. Odnu te deja conservar los diez y deshacer ese uno.**

- **Cada turno queda registrado.** Odnu guarda cada turno de un agente en cuanto termina: su prompt, los cambios en los archivos y los comandos. También cuentan los cambios hechos desde la shell, incluidos los de subagentes que los puntos de control habituales de los agentes pueden pasar por alto.
- **Deshaz un turno, no la sesión.** Cada turno es su propio diff. Deshacer restaura solo los archivos de ese turno, sin tocar el resto del trabajo. Si has editado alguno de ellos desde entonces, Odnu no toca nada.
- **Una sola cola de revisión para todos los agentes.** Claude Code, Codex y Gemini CLI, juntos en un mismo lugar. Cada turno tiene su prompt, su diff, sus comandos y tu veredicto. Revisa el trabajo de todos tus agentes sin saltar entre sus historiales.
- **Tus agentes siguen funcionando.** Cierra la terminal, reinicia Odnu, actualízalo o recupéralo de un fallo: tus agentes en marcha y sus sesiones siguen ahí.
- **Sabe qué agente te necesita.** Los agentes informan de su propio estado mediante OSC 7501 cuando lo admiten. Odnu deduce el estado de los que no. Recibe avisos y revisa, conserva o deshaz desde tu teléfono con `odnu phone`, a través de tu propia red privada. [Cómo](https://odnu.dev/docs/phone.html).
- **Se adapta a tu forma de trabajar.** Sigue con tmux o Herdr. Usa `odnu wrap -- claude` para registrar turnos dentro de cualquier panel sin cambiar su pantalla ([cómo](https://odnu.dev/docs/wrap.html)). Usa los plugins de Claude Code y Codex para tener Deshacer por turno directamente en tu agente ([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)). Ejecútalo en un [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) cuando necesites aislamiento.
- **Tu repositorio sigue siendo tuyo.** Odnu guarda las instantáneas como árboles de Git bajo una ref propia. Tus ramas, HEAD, el índice y el estado del directorio de trabajo no se tocan.

## Undo, dentro de Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode y Droid

![Claude Code en una terminal. Tres turnos terminan cada uno con los archivos que cambiaron y un botón Undo, y un panel junto a la conversación muestra el diff del segundo.](../../docs/src/claude-code.png)

Con el [plugin de Odnu](https://odnu.dev/docs/claude-code.html), cada turno que cambió archivos termina con un Undo, en el mismo Claude Code que ya usas. Un clic deshace ese turno, también uno que detuviste a medias, y conserva todos los demás. [Instala Odnu](#instalación) y luego envía esto en Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

En [Codex](https://odnu.dev/docs/codex.html), cada uno de esos turnos termina con el mensaje que lo deshace, como `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

En [Copilot CLI](https://odnu.dev/docs/copilot.html), `/odnu:undo` deshace el último turno que cambió archivos, y `/odnu:turns` los lista:

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

En [Grok Build](https://odnu.dev/docs/grok.html), que también toma el plugin de Claude Code, `/odnu:undo` funciona igual, y `/turns` lista los turnos:

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

En [Antigravity CLI](https://odnu.dev/docs/antigravity.html), `/odnu:undo` deshace el último turno que cambió archivos, y `/odnu:turns` los lista:

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

En [OpenCode](https://odnu.dev/docs/opencode.html), elige `/odnu:undo` en su menú para deshacer el último turno que cambió archivos, o `/odnu:turns` para elegir uno:

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

En [Droid](https://odnu.dev/docs/droid.html), `/odnu-undo` deshace el último turno que cambió archivos, y `/odnu-turns` los lista:

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## Undo, en una ejecución real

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

El segundo turno de un agente rompió las pruebas, y deshacer solo ese turno hizo que volvieran a pasar. Nada se quedó esperando por el camino: sin un revisor configurado, cada turno se conserva automáticamente al terminar, y deshacerlo sigue estando a un comando de distancia. Esta es una ejecución real de [`scripts/demo/session.sh`](../../scripts/demo/session.sh), con un agente simulado.

## Instalación

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Para Linux en x86_64, incluido WSL, y macOS. El script comprueba la descarga con las sumas de verificación de la versión y deja `odnu` en `~/.local/bin`: [léelo antes](../../install.sh). En Windows, en PowerShell, este hace lo mismo y además pone `odnu` en tu `PATH`: [léelo antes](../../install.ps1), y [lo que Odnu hace en Windows por ahora](https://odnu.dev/docs/install.html#on-windows).

```powershell
irm https://odnu.dev/install.ps1 | iex
```

O bien:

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

El resto está en [Primeros pasos](https://odnu.dev/docs/quick-start.html).

## Más (en inglés)

- [Comparación con otras herramientas](../../README.md#how-it-compares)
- [Documentación](../../README.md#documentation)
- [Ayuda](../../README.md#help)

Traducción del [README en inglés](../../README.md), que es el que vale si hay diferencias. [Se agradecen las correcciones](https://github.com/odnudev/odnu/issues).
