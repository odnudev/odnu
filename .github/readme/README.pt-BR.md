<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Infraestrutura de execução para agentes de programação com IA.</h3>

<p align="center">
  Uma só integração para executar, observar, revisar e recuperar execuções de agentes.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Versão no crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI na main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Documentação em odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Roda em Linux, macOS e Windows">
  <a href="../../README.md#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="Licença: MIT ou Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">Site</a> ·
  <a href="https://odnu.dev/docs/">Documentação</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">Início rápido</a> ·
  <a href="https://odnu.dev/blog/">Blog</a> ·
  <a href="https://github.com/odnudev/odnu/releases">Lançamentos</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.hi.md">हिन्दी</a> ·
  <a href="README.es.md">Español</a> ·
  Português (Brasil) ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## Por que o Odnu

**Um agente de programação pode fazer dez turnos de bom trabalho e um ruim. Com o Odnu, você fica com os dez e desfaz só o ruim.**

- **Cada turno é registrado.** O Odnu registra cada turno ao terminar: o prompt, as alterações nos arquivos e os comandos. Alterações feitas via shell também entram, inclusive as de subagentes, que os checkpoints usuais dos agentes podem não capturar.
- **Desfaça um turno, não a sessão.** Cada turno tem seu próprio diff. O undo restaura só os arquivos daquele turno, sem afetar o restante do trabalho. Se você tiver editado algum deles depois, o Odnu não altera nada.
- **Uma única fila de revisão para todos os agentes.** Claude Code, Codex e Gemini CLI, todos num só lugar. Cada turno tem seu prompt, diff, comandos e a sua decisão. Revise o trabalho de todos os agentes sem ficar alternando entre os históricos deles.
- **Seus agentes continuam rodando.** Feche o terminal, reinicie o Odnu, atualize-o, ou mesmo se ele travar: os agentes em execução e suas sessões continuam ativos.
- **Saiba qual agente precisa de você.** Os agentes informam o próprio status via OSC 7501, quando o suportam. Nos demais, o Odnu infere o status. Seja avisado e, pelo celular, revise e escolha manter ou desfazer com `odnu phone`, na sua rede privada. [Como](https://odnu.dev/docs/phone.html).
- **Cabe no fluxo que você já usa.** Continue com o tmux ou o Herdr. Use `odnu wrap -- claude` para registrar turnos em qualquer painel sem alterar o que aparece na tela ([como](https://odnu.dev/docs/wrap.html)). Use os plugins para Claude Code e Codex para desfazer por turno direto no agente ([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)). Use um [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) quando precisar de isolamento.
- **Seu repositório continua sendo seu.** O Odnu guarda os snapshots como trees do Git, numa ref própria dele. Suas branches, o HEAD, o índice e o estado da working tree permanecem intocados.

## Undo, dentro do Claude Code, do Codex, do Copilot CLI, do Grok Build, do Antigravity CLI, do OpenCode e do Droid

![O Claude Code em um terminal. Três turnos, cada um terminando com os arquivos alterados e um botão Undo; um painel ao lado da conversa mostra o diff do segundo.](../../docs/src/claude-code.png)

Com o [plugin do Odnu](https://odnu.dev/docs/claude-code.html), cada turno que alterou arquivos termina com um Undo, no mesmo Claude Code que você já usa. Um clique desfaz esse turno — inclusive um interrompido no meio — e preserva os demais. [Instale o Odnu](#instalação) e depois envie o comando abaixo no Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

No [Codex](https://odnu.dev/docs/codex.html), cada turno desses termina com o comando para desfazê-lo, como `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

No [Copilot CLI](https://odnu.dev/docs/copilot.html), `/odnu:undo` desfaz o último turno que alterou arquivos, e `/odnu:turns` lista os turnos:

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

No [Grok Build](https://odnu.dev/docs/grok.html), que também usa o plugin do Claude Code, `/odnu:undo` funciona do mesmo jeito, e `/turns` lista os turnos:

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

No [Antigravity CLI](https://odnu.dev/docs/antigravity.html), `/odnu:undo` desfaz o último turno que alterou arquivos, e `/odnu:turns` lista os turnos:

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

No [OpenCode](https://odnu.dev/docs/opencode.html), escolha `/odnu:undo` no menu para desfazer o último turno que alterou arquivos, ou `/odnu:turns` para escolher um:

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

No [Droid](https://odnu.dev/docs/droid.html), `/odnu-undo` desfaz o último turno que alterou arquivos, e `/odnu-turns` lista os turnos:

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## Undo numa execução real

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

O segundo turno do agente quebrou os testes, e desfazer só esse turno os fez passar de novo. Nada ficou esperando no caminho: sem um revisor configurado, cada turno se mantém ao terminar e continua a um comando de distância do undo. Esta é uma execução real de [`scripts/demo/session.sh`](../../scripts/demo/session.sh), com um agente de mentira.

## Instalação

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Linux x86_64 (incluindo WSL) e macOS. O script verifica o download pelos checksums da release e instala o `odnu` em `~/.local/bin`: [leia antes](../../install.sh). No Windows, no PowerShell, o comando abaixo faz o mesmo e ainda adiciona o `odnu` ao seu `PATH`: [leia antes](../../install.ps1), e veja [o que o Odnu faz no Windows por enquanto](https://odnu.dev/docs/install.html#on-windows).

```powershell
irm https://odnu.dev/install.ps1 | iex
```

Ou:

```sh
brew install odnudev/tap/odnu     # Homebrew no Linux e no macOS
cargo install odnu --locked       # em qualquer lugar onde o Rust compile
```

## Início rápido

```sh
cd ~/code/my-project              # um repositório git
odnu run -- claude                # ou codex, gemini
```

Peça uma tarefa. Quando o turno terminar, aperte Ctrl-b `v` para ver o diff e manter ou desfazer. Execute apenas `odnu` para voltar a tudo o que está rodando.

| Teclas | |
|---|---|
| Ctrl-b `v` | A fila de revisão: `y` mantém um turno, `u` desfaz |
| Ctrl-b `a` | Pula para o próximo agente que precisa de você |
| Ctrl-b `b` | A visão geral: todos os terminais e o que cada um precisa |
| Ctrl-b `c` | Um novo shell |
| Ctrl-b `%` / `"` | Divide em painéis lado a lado, ou um sobre o outro |
| Ctrl-b `d` | Desanexa (detach): tudo continua rodando |

O [início rápido](https://odnu.dev/docs/quick-start.html) traz o restante.

## Restante (em inglês)

- [Comparação com outras ferramentas](../../README.md#how-it-compares)
- [Documentação](../../README.md#documentation)
- [Ajuda](../../README.md#help)

Tradução do [README em inglês](../../README.md), que vale em caso de divergência. [Correções são bem-vindas](https://github.com/odnudev/odnu/issues/85).
