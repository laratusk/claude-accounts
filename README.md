# claude-accounts

[![CI](https://github.com/laratusk/claude-accounts/actions/workflows/ci.yml/badge.svg)](https://github.com/laratusk/claude-accounts/actions/workflows/ci.yml)

**One Claude subscription per folder.** You can run Claude Code with your work, personal or client account depending on the folder you're in, in the terminal and in an IDE that starts Claude itself. MCP servers, the sessions of a folder and its memory are shared between accounts, and when one account hits its usage limit you can continue the same conversation on another.

**→ https://laratusk.github.io/claude-accounts**

## Install

macOS / Linux:

```bash
curl -fsSL https://laratusk.github.io/claude-accounts/install.sh | bash
```

Windows (PowerShell):

```powershell
irm https://laratusk.github.io/claude-accounts/install.ps1 | iex
```

Requirements: Claude Code with a claude.ai subscription. claude-accounts is one small native program (Rust). The installer downloads it for your system, or builds it with `cargo` where there is no prebuilt one. It also adds a Claude Code skill (`~/.claude/skills/claude-accounts`), so Claude can manage your accounts for you.

Open a new terminal afterwards, and restart your IDE: it reads PATH when it starts.

## Quick start

```bash
claude-accounts add work@corp.com
claude-accounts login work@corp.com
cd ~/code/client-project
claude-accounts use work@corp.com
claude-accounts fallback personal
claude
```

- In a folder that isn't bound to an account, `claude` asks which account to use.
- `claudes` always asks, in three steps: account, share MCP servers, remember for this folder.
- A program that starts `claude` itself (JetBrains Air, a script) gets the account of the folder too, and is never asked. See [Outside the shell](#outside-the-shell).
- Wherever an account is expected, you can give its alias or its login email.

## `.claudes`

```
account = work@corp.com
fallback = personal, side@gmail.com
switch-at = 90%
```

| Key | Meaning |
|---|---|
| `account` | Alias or email. The nearest `.claudes` up the tree wins over the central map. |
| `fallback` | Accounts offered, in order, when the current one runs out. If none are set, any other account without a recorded limit is offered. |
| `switch-at` | `90%` (default) of the 5-hour or weekly window, `limit` to offer only after a request is rejected, or `off`. |

## Commands

| Command | What it does |
|---|---|
| `claude` | Uses `.claudes` or the central map, and asks if neither is set. Offers another account when this one is over the threshold. |
| `claudes` | Always asks: account → share MCP? → remember (`.claudes` / central map / no). |
| `claude-accounts list` | Accounts, emails, usage, central map. |
| `claude-accounts status` | Which account this folder uses and why. |
| `claude-accounts add <alias\|email> [dir]` | Add an account (dir defaults to `~/.claude-<alias>`). |
| `claude-accounts login <account>` | `claude auth login` for that account. |
| `claude-accounts use <account>` | Write `account` to `.claudes`. |
| `claude-accounts fallback <a> [b…]` / `none` | Fallback accounts. |
| `claude-accounts switch-at <90%\|limit\|off>` | Switch threshold. |
| `claude-accounts share <account> on\|off` | Merge MCP servers from the main account on launch. |
| `claude-accounts sync [account]` | Link the profiles to `~/.claude` now. Every start of an account does the same. |
| `claude-accounts bind <account> [dir]` / `unbind [dir]` | Central folder binding, with no file in the repo. |
| `claude-accounts default\|rename\|remove` | Manage accounts. Config dirs are never deleted. |
| `claude-accounts install\|uninstall [zsh\|bash\|powershell]` | The program in `~/.claude-accounts/bin`, shell functions, PATH entry, `StopFailure` hook and statusline wrapper. |

## How it works

An account differs from the main one by its login, and by nothing else.

- **Separate logins.** Each account is its own `CLAUDE_CONFIG_DIR`, so it has its own login (Keychain on macOS, `.credentials.json` elsewhere), MCP OAuth tokens and prompt history.
- **Shared setup.** `CLAUDE.md`, `settings.json`, `skills`, `agents`, `commands` and `plugins` are linked from `~/.claude`. On Windows, directories become junctions, and files are copied on every launch if symlinks aren't allowed.
- **One set of sessions per folder.** A transcript is one file with two names: one under `~/.claude/projects/…` and one under the account's profile (a hard link). So `claude --resume` shows the sessions of a folder whichever account ran them, a session continues on another account without being copied, and a program that lists `~/.claude` itself (an IDE's session list) sees the sessions of every account. The links are made when Claude starts in a folder, and for a running session by the statusline.
- **One memory per folder.** The memory of a project stays under `~/.claude` for every account (`CLAUDE_CODE_REMOTE_MEMORY_DIR`).
- **Linked state.** The registry of running sessions, `tasks`, `todos` and the IDE lock files are links to `~/.claude`. Only Claude itself writes them.
- **Shared MCP servers.** User- and local-scope MCP servers are merged from `~/.claude.json` into the account's `.claude.json` on launch, unless sharing is off for that account. The file is written only when there is something new.
- **Usage tracking.** Claude Code passes `rate_limits.five_hour` / `seven_day` to the statusline, and the wrapper records them per account. Your original statusline still renders, and the wrapper adds the account name plus a warning when you're over `switch-at`.
- **Hard limits.** A `StopFailure` hook (matcher `rate_limit`) records the session when a request is rejected. After you `/exit`, the launcher offers the next account and runs `claude --resume <id>` there.

Why `projects` is not simply a link to `~/.claude/projects`: Claude Code refuses its own file tools a path that leaves the profile through a link. With such a link it could not write a memory note or read back saved tool output without asking. Hard links are plain files on both sides.

## Outside the shell

The shell functions exist only in your shell. A program that starts Claude itself looks for `claude` on PATH, so install puts `~/.claude-accounts/bin` at the front of PATH (macOS and Linux). The `claude` there is claude-accounts under another name:

- It starts Claude on the account of the current folder: `.claudes`, then the central map, then the default account.
- It never asks. The caller is a program, and it types its first prompt into the terminal.
- It refuses to start when `.claudes` names an account that does not exist. Starting on another account is what a folder binding is there to prevent.
- It keeps a `CLAUDE_CONFIG_DIR` that the caller set.
- It becomes Claude (`exec`), so the caller talks to Claude directly.

JetBrains Air finds it after a restart of the IDE. The account of a session shows in its statusline.

## Limitations

- Claude Code can't change accounts inside a running session, so the switch happens after `/exit`.
- Usage is only known for accounts you have used since installing.
- An IDE finds the `claude` of claude-accounts only if its PATH comes from your shell profile. On macOS it does. On Linux, an IDE started from the desktop menu gets the PATH of the desktop session instead: start it from a terminal, or add `~/.claude-accounts/bin` to the front of PATH where your session reads it (`~/.profile`).
- A program that starts Claude by a path of its own (the desktop app) uses the main account. On Windows there is no PATH entry yet, so there everything outside PowerShell uses the main account.
- claude.ai connectors belong to the claude.ai account and aren't copied between accounts.
- Sessions are shared by hard links, which need the profiles on one volume. For a folder whose path is longer than 200 characters, the sessions of other accounts are not listed for `--resume`.
- The memory location is set through an environment variable of Claude Code that its documentation does not list. If a version of Claude Code drops it, an account's memory goes back to its own profile. It also moves the `memory: local` notes of subagents, for accounts other than the main one, from the project's `.claude/agent-memory-local` to `~/.claude/projects/<folder>/agent-memory-local`.

## Uninstall

```bash
claude-accounts uninstall
rm -rf ~/.claude-accounts ~/.claude/skills/claude-accounts
```

`uninstall` restores your original statusline. A copy of `settings.json` from before the install is kept at `~/.claude-accounts/settings.backup.json`.

## Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

The tests run the built program in a home folder of their own, with a fake `claude` on PATH. CI runs them on Linux, macOS and Windows, builds the program for each system, smoke-tests both installers against those builds and deploys GitHub Pages (the site, the installers and the programs under `bin/<target>/`) from `main`.

To try a local build: `cargo build --release && target/release/claude-accounts install`.

Not affiliated with Anthropic. MIT licensed.
