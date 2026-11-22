<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/pado-mark-dark.svg">
    <img src="brand/pado-mark-light.svg" width="100" alt="Pado logo">
  </picture>
</p>

<h1 align="center">Pado · 파도</h1>

<p align="center"><strong>A light, native code editor for working with several AI agents</strong><br>Ride the flow</p>

<p align="center">
  <a href="https://github.com/WRL-SPR/pado/actions/workflows/ci.yml"><img src="https://github.com/WRL-SPR/pado/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/WRL-SPR/pado/releases"><img src="https://img.shields.io/github/v/release/WRL-SPR/pado?include_prereleases&label=release&color=e68a5b" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-526b77" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6" alt="Windows 10/11 x64">
  <img src="https://img.shields.io/badge/UI-Rust%20%2B%20GPUI-875f50" alt="Rust and GPUI">
  <a href="README.md"><img src="https://img.shields.io/badge/Lang-한국어-1f6feb" alt="한국어"></a>
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#quick-start">Quick start</a> · <a href="#features">Features</a> · <a href="CHANGELOG.md">Changelog</a> · <a href="ROADMAP.md">Roadmap</a> · <a href="CONTRIBUTING.md">Contributing</a> · <a href="README.md">한국어</a>
</p>

<!-- Shot list S1: 15-second demo GIF (hand off a task → verification report → accept in the multibuffer). See docs/images/SHOTLIST.md -->
<!-- Shot list S6: an English-UI version of this screenshot. -->
<p align="center"><img src="docs/images/w10-multibuffer-review.png" width="900" alt="Pado's native window: file tree on the left, editor in the middle, and the multibuffer review on the right accepting or reverting hunks in two files"></p>
<p align="center"><sub>Accepting and reverting, hunk by hunk, the two files an agent changed, in one multibuffer (Pado Ink theme).</sub></p>

---

Pado is a free, open-source editor that puts code editing and AI agent work in one window. It uses the accounts and CLIs of the agents you already have, such as Claude Code and Codex, and what an agent changes lands in your code only after you review it. The whole UI is native Rust (GPUI): the window opens in about 0.4 s and typically uses 90–120 MB of private memory ([measurements](ROADMAP.md), in Korean).

**Local first · many agents · review you control.** Windows and Korean come first; the UI also comes in English. There is no Pado server and no telemetry.

> Most of the detailed documentation (feature guide, roadmap, design notes) is written in Korean. This page, [SECURITY.md](SECURITY.md) and the [code signing policy](docs/code-signing-policy.md) are in English.

## Why Pado

- **Compare agents:** give the same task to two or three agents, each in its own git worktree, and compare them on a scorecard: tests, risk signals, cross-review, size of the change, time and tokens.
- **Cross-review by another vendor's agent:** have a change one agent made reviewed, read-only, by an agent from another company (Claude Code ↔ Codex).
- **Verification gate:** when an agent's turn ends, risk signals, impact range, your repository's tests and the cross-review are gathered into one report that points at what to look at first. Risky actions in the task browser (submitting forms, pay or delete buttons, typing passwords) and skill or MCP installs go through the same gate. It helps you review; it does not approve for you.
- **Offline mode:** blocks every connection Pado itself opens except this PC and the internal addresses you allow. In an air-gapped network you can still use local models for tab completion and OpenCode or Ollama agents.
- **Light and native:** drawn with GPUI, with no Electron and no webview, and no helper processes of its own.

## Status

Pado is at **`1.0.0-rc.1` (release candidate)** and is built by one person. Before you use it:

- **Windows 10/11 x64 only.** There is no macOS or Linux build.
- **Not code-signed yet.** SmartScreen may warn when you install. Signing through [SignPath Foundation](https://signpath.org/) is planned for 1.0 ([policy](docs/code-signing-policy.md)).
- **Not there:** running extensions (only themes and snippets are imported from VS Code extensions), a debugger, remote development (SSH, WSL, containers), JetBrains or Vim keymaps.
- **Still being checked by hand:** Korean IME composition, real mouse use, 125% and 150% DPI, terminal reattach after a forced exit ([checklist](docs/native-editor.md), in Korean).
- Offline mode cannot block connections made by the agent programs themselves (Claude Code, Codex); Pado tells you when you start one of them.

## Install

1. Download `Pado-<version>-x64.msi` from [GitHub Releases](https://github.com/WRL-SPR/pado/releases) and check it against the release's `SHA256SUMS.txt`:
   ```powershell
   Get-FileHash .\Pado-1.0.0-rc.1-x64.msi -Algorithm SHA256
   ```
2. Run the MSI. It installs per user, without admin rights, into `%LOCALAPPDATA%\Programs\Pado`, and adds a Start menu entry, Explorer's "Open with Pado" and the `pado` command on your user `PATH`.
3. If SmartScreen shows "Windows protected your PC", check the hash, then choose **More info → Run anyway**.

- **You need:** each agent's own CLI, installed and signed in. Subscriptions or API fees depend on the provider and model.
- **Updates:** once a day Pado checks a **signed manifest** on GitHub Releases and shows a badge in the status bar. Downloading and installing each need your approval ([how updates work](docs/updates.md), in Korean).
- **Uninstall:** Windows Settings → Apps. The data folder (`%LOCALAPPDATA%\dev.pado.app`) is kept; delete it yourself if you don't need it.

## Quick start

1. Install an agent CLI and sign in, for example `claude auth login` or `codex login`.
2. Open your project in Pado: `pado C:\path\to\project`, or right-click a folder in Explorer → **Open with Pado**.
3. The first-run guide has three cards: language and theme, your agent, and a start. New to Pado? Press **Try the 5-minute sample** to go from handing off a task to reviewing it once. A step-by-step tutorial is in [docs/tutorial.md](docs/tutorial.md) (in Korean).
4. Create a task and type what you want done. The permission button in the prompt picks read-only or allowed to edit; choose a **separate copy** (worktree) or **run together (compare)** if you like.
5. When the turn ends, start from the report's "look here first", then accept or revert each hunk in **Review in multibuffer**.

<!-- Shot list S2: quick start steps 4–5 (task prompt → verification report), English UI. -->

## Features

| Area | What's in it |
|---|---|
| Agents | Agents from several vendors in one window, model and thinking-depth picker, usage limits, raw event log |
| Tasks | Open folder / separate copy (git worktree) / run together (compare), session profiles, a checkpoint every turn and undo of a whole turn |
| Review | Accept, revert or edit each hunk in a multibuffer, change markers in the editor, notice when files change outside |
| Verification gate | Risk signals, impact range, test runs, cross-review, checks on risky browser actions and skill/MCP installs |
| pado-cli | The same verdicts without a window, for CI and other tools: `check` (git changes, no AI), `run` (one agent turn, then the check), JSON and NDJSON output, an exit code per verdict. **`run` edits the given folder in place by default** (`--copy`, `--read-only` keep it untouched). Its messages are in Korean for now ([pado-cli guide, Korean](docs/pado-cli.md)) |
| Task browser | A separate Edge window per task, DevTools over a pipe with no port, record and replay |
| MCP, skills, market | Find skills and MCP servers and check them before install, procedure library, memory store, team board MCP |
| Editor | Language servers (completion list, signature help, definition and references, diagnostics), tree-sitter highlighting, VS Code-style snippets, find and replace, git blame, command palette, several terminals |
| Tab completion | Local models first (single-line fill-in, next edit with Zeta 2.1 or Sweep), longer completions from an ACP agent on `Alt+\`, remote providers as optional fallbacks ([measurements](docs/completion-eval.md)) |
| Chart | Function-level call graph, folder structure, impact range ([chart engine](docs/chart-engine.md)) |
| Sessions | Folders, tabs, layout and conversations come back when you reopen; terminals can outlive the window (opt-in) |
| Settings | Korean and English UI, themes (can follow Windows light/dark), themes and snippets from VS Code extensions, offline mode |
| Install | Per-user MSI, auto-update through a minisign-signed manifest, crash reports with secrets masked |

The [feature guide](docs/features.md) (in Korean) explains each one.

<table>
  <tr>
    <td><img src="docs/images/f1-offline-search-en.png" alt="Settings in English with offline mode found by search"></td>
    <td><img src="docs/images/w10-settings-search-en.png" alt="Settings search for tab completion in the English UI"></td>
  </tr>
  <tr>
    <td align="center"><sub>Offline mode</sub></td>
    <td align="center"><sub>Tab completion settings</sub></td>
  </tr>
</table>

## Supported agents

Each vendor's official CLI does the install and sign-in. Pado never asks for or stores your login.

| Agent | How Pado talks to it | Subscription or model |
|---|---|---|
| Claude Code | Official CLI (JSON stream) | Claude subscription or API key |
| Codex | Official CLI (`codex exec`) | ChatGPT subscription or API key |
| Antigravity | ACP | Google account |
| GitHub Copilot | ACP through OpenCode | Copilot subscription |
| OpenCode | ACP | OpenCode's free default model or one you connect |
| Ollama · LM Studio | ACP through OpenCode | Local models on your PC |
| Hermes Agent | ACP (`hermes acp`) | The provider you connect in Hermes (Nous Portal, OpenRouter, an API key, a local model…) |
| **Your own** | [ACP](https://agentclientprotocol.com/) | Whatever that agent uses |

In tasks that may edit, Hermes Agent changes files inside the task's folder without asking (it still asks about sensitive places such as `.env`, `.git` and `.ssh`, and about dangerous shell commands). **It can't do read-only tasks or cross reviews:** it has no read-only (plan) mode, and it runs shell commands it doesn't consider dangerous (such as `echo hi > out.txt`) without asking, so Pado can't keep it read-only. Pick its model and provider in Hermes with `hermes model`.

Any agent that speaks ACP (Agent Client Protocol) can be registered by its command. A command is added only after you confirm the exact command in a Windows prompt. Fees and support follow each provider's terms.

<sub>The names and logos of agents such as Claude, Codex, Antigravity, GitHub Copilot, OpenCode, Ollama, LM Studio and Hermes Agent are trademarks of their companies and projects (Anthropic, OpenAI, Google, GitHub, Nous Research and others). Pado is not affiliated with, endorsed by or sponsored by any of them, and uses those names and logos only to tell the agents apart on screen. The agent logo drawings in the app were drawn by Pado's maintainer.</sub>

## Privacy

- **No telemetry.** Pado sends no usage data, error reports or analytics anywhere, and has no server of its own.
- Settings, task history, memory and crash reports stay in the data folder on this PC (`%LOCALAPPDATA%\dev.pado.app`). Secrets go into Windows Credential Manager.
- Your code goes only to the AI providers you choose. Sensitive files such as `.env` and key files are never sent off this PC for tab completion.
- Pado opens connections only for features you turn on (remote providers, the market, language-server downloads, the daily update check); offline mode blocks them all.

## Build from source

You need Windows 10/11, Rust (`stable-x86_64-pc-windows-msvc`) with the MSVC build tools, Git and Node.js 20+. The `npm run` scripts install no npm packages; they call cargo.

```powershell
git clone https://github.com/WRL-SPR/pado.git
cd pado
npm run dev -- C:/path/to/project
```

| Command | What it does |
|---|---|
| `npm run dev` | Run the native app as a debug build |
| `npm run build` | Release build |
| `npm run test:native` | Native app checks |
| `cargo test --release --workspace` | Tests for every crate |
| `cargo build --release -p pado-cli` | Build the command-line verdict engine `pado-cli.exe` |
| `installer\build.ps1 -Exe <pado-native.exe>` | Build the MSI (needs WiX v5) |

`npm run` builds into `%LOCALAPPDATA%\pado-native-target` to stay clear of long paths. See [CONTRIBUTING.md](CONTRIBUTING.md) for the development rules.

## Roadmap

The full plan is in [ROADMAP.md](ROADMAP.md) (in Korean). Next up:

- **1.0:** the remaining checks by hand, registering the update signing key, the `v1.0.0-rc.1` pre-release, and a SignPath-signed `v1.0.0`.
- **Less review load:** less for people to read and what to read first; a third agent judging compare candidates.
- **Real parallel work:** agents that don't collide in the same repository.
- **Editor basics and workspace gaps:** remaining editing features, JetBrains and Vim keymaps.
- **Later:** Pado's own ACP agent, a light browser engine of its own, other operating systems.

## Contributing

Bug reports, experience reports, docs and code are all welcome. Open an issue from the [templates](https://github.com/WRL-SPR/pado/issues/new/choose), and read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md) before sending code. Commits need a DCO sign-off (`git commit -s`). Korean or English is fine. Report security issues privately as described in [SECURITY.md](SECURITY.md).

## License

Pado is licensed under the [MIT License](LICENSE). The Pado name and logo are not covered by it and follow a separate [brand policy](brand/README.md). The open-source software Pado ships with, and its licenses, are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Agent names and logos are their owners' trademarks; Pado is not affiliated with them ([Supported agents](#supported-agents)).
