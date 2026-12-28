<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../site/logo-dark.svg">
    <img src="../../site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Infraestrutura de execução para agentes de código com IA.</h3>

<p align="center">
  Uma única integração para executar, observar, revisar e recuperar as execuções dos seus agentes.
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

**Um agente de código pode fazer dez turnos de bom trabalho e um ruim. Com o Odnu, você mantém os dez e desfaz esse um.**

- **Cada turno é registrado.** O Odnu captura cada turno de um agente assim que ele termina: o prompt, as mudanças nos arquivos e os comandos. Edições feitas pelo shell também contam, incluindo mudanças de subagentes que os checkpoints comuns dos agentes podem deixar passar.
- **Desfaça um turno, não a sessão.** Cada turno é o seu próprio diff. Desfazer restaura apenas os arquivos daquele turno, sem mexer no resto do trabalho. Se você editou algum deles desde então, o Odnu não toca em nada.
- **Uma única fila de revisão para todos os agentes.** Claude Code, Codex e Gemini CLI, juntos no mesmo lugar. Cada turno tem seu prompt, diff, comandos e o seu veredito. Revise o trabalho de todos os agentes sem alternar entre os históricos de cada um.
- **Seus agentes continuam rodando.** Feche o terminal, reinicie o Odnu, atualize-o ou recupere-o de uma falha: seus agentes em execução e as sessões deles continuam lá.
- **Saiba qual agente precisa de você.** Os agentes informam o próprio status por OSC 7501 quando têm suporte. O Odnu deduz o status dos que não informam. Receba notificações e revise, mantenha ou desfaça pelo celular com `odnu phone`, pela sua própria rede privada. [Como](https://odnu.dev/docs/phone.html).
- **Se encaixa no jeito como você já trabalha.** Continue com o tmux ou o Herdr. Use `odnu wrap -- claude` para registrar turnos em qualquer painel sem mudar a tela dele ([como](https://odnu.dev/docs/wrap.html)). Use os plugins para Claude Code e Codex para ter Desfazer por turno direto no seu agente ([Claude Code](https://odnu.dev/docs/claude-code.html), [Codex](https://odnu.dev/docs/codex.html)). Rode em um [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) quando precisar de isolamento.
- **Seu repositório continua sendo seu.** O Odnu guarda os snapshots como árvores do Git sob uma ref própria. Suas branches, o HEAD, o índice e o estado da árvore de trabalho ficam intactos.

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

Para Linux em x86_64, incluindo WSL, e macOS. O script confere o download com os checksums da versão e coloca o `odnu` em `~/.local/bin`: [leia antes](../../install.sh). No Windows, no PowerShell, este faz o mesmo e ainda coloca o `odnu` no seu `PATH`: [leia antes](../../install.ps1), e veja [o que o Odnu faz no Windows por enquanto](https://odnu.dev/docs/install.html#on-windows).

```powershell
irm https://odnu.dev/install.ps1 | iex
```

Ou:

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
