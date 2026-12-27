<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Desfaça qualquer turno de um agente.</h3>

<p align="center">
  Um multiplexador de terminal para agentes de código em que cada turno é um diff que você pode manter ou desfazer.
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
  <a href="https://odnu.dev/docs/">Documentação</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">Início rápido</a> ·
  <a href="https://odnu.dev/blog/">Blog</a> ·
  <a href="https://github.com/odnudev/odnu/releases">Versões</a> ·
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

**O tmux mantém seus agentes rodando, mas não consegue desfazer o turno que quebrou algo. O Odnu faz as duas coisas.**

Um agente de código acerta alguns turnos e então um deles quebra alguma coisa. Voltar para logo antes dele dá trabalho: os agentes não fazem commit depois de cada turno, e os checkpoints do Claude Code deixam de fora os arquivos alterados só por comandos de shell e a maioria das edições dos subagentes. O Odnu registra cada turno assim que ele termina.

- **Desfaça um turno, não a sessão.** Cada turno é um diff, incluindo as edições feitas pelo shell. Desfazer restaura só os arquivos daquele turno e não mexe em nada se você editou algum deles depois.
- **Uma única fila de revisão para todos os agentes.** Claude Code, Codex e Gemini CLI: cada turno com o prompt, o diff, o que ele executou e o seu veredito.
- **Agentes que continuam rodando** depois que você fecha a janela e mesmo que o próprio Odnu reinicie, seja atualizado ou trave.
- **O status vem dos próprios agentes.** O Claude Code e o Codex informam o deles por OSC 7501, e o Odnu deduz o de quem não informa. Assim você vê qual precisa de você.
- **No celular também.** `odnu phone` mostra no seu celular o que precisa de você, todos os terminais e os botões para manter ou desfazer cada turno, por uma rede privada só sua. Ele avisa quando um agente precisa de você e você está longe. [Como](https://odnu.dev/docs/phone.html).
- **Já usa tmux ou Herdr? Continue com ele.** `odnu wrap -- claude` em qualquer painel registra os turnos daquele agente e não altera a tela dele. [Como](https://odnu.dev/docs/wrap.html).
- **Claude Code e Codex em qualquer janela, com um plugin.** Ele registra os turnos onde quer que você os use, também no T3 Code. Cada turno que mudou arquivos termina, no Claude Code, com um Undo para clicar e, no Codex, com a mensagem que o desfaz. Como: [Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html).
- **Um sandbox quando você quiser.** `odnu run --sandbox -- claude` roda o agente em um [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) e registra os turnos dele.
- **Seu repositório intacto.** Os snapshots são árvores do git em uma única ref do próprio Odnu: seus branches, o índice, o HEAD e o `git status` ficam como estavam.

## Undo, dentro do Claude Code e do Codex

![O Claude Code em um terminal. Três turnos terminam cada um com os arquivos que mudaram e um botão Undo, e um painel ao lado da conversa mostra o diff do segundo.](../../docs/src/claude-code.png)

Com o [plugin do Odnu](https://odnu.dev/docs/claude-code.html), cada turno que mudou arquivos termina com um Undo, no mesmo Claude Code que você já usa. Um clique desfaz esse turno, mesmo um que você interrompeu no meio, e mantém todos os outros. [Instale o Odnu](#instalação) e depois envie isto no Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

No [Codex](https://odnu.dev/docs/codex.html), cada turno desses termina com a mensagem que o desfaz, como `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

## Instalação

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

Para Linux em x86_64, incluindo WSL, e macOS. O script confere o download com os checksums da versão e coloca o `odnu` em `~/.local/bin`: [leia antes](../../install.sh). Ou:

```sh
brew install odnudev/tap/odnu     # Homebrew no Linux e no macOS
cargo install odnu --locked       # onde o Rust compilar
```

## Início rápido

```sh
cd ~/code/my-project              # um repositório git
odnu run -- claude                # ou codex, gemini
```

Peça alguma coisa. Quando o turno terminar, pressione Ctrl-b `v` para ver o diff e manter ou desfazer. Rode só `odnu` para voltar a tudo o que está rodando.

| Teclas | |
|---|---|
| Ctrl-b `v` | A fila de revisão: `y` mantém um turno, `u` desfaz |
| Ctrl-b `a` | Ir para o próximo agente que precisa de você |
| Ctrl-b `b` | O quadro: todos os terminais e o que cada um precisa |
| Ctrl-b `c` | Um novo shell |
| Ctrl-b `%` / `"` | Dividir lado a lado ou em cima e embaixo |
| Ctrl-b `d` | Sair: tudo continua rodando |

## Mais (em inglês)

- [Comparação com outras ferramentas](../../README.md#how-it-compares)
- [Documentação](../../README.md#documentation)
- [Ajuda](../../README.md#help)

Tradução do [README em inglês](../../README.md), que prevalece se houver diferenças. [Correções são bem-vindas](https://github.com/odnudev/odnu/issues).
