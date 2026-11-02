# claude-accounts

[![CI](https://github.com/laratusk/claude-accounts/actions/workflows/ci.yml/badge.svg)](https://github.com/laratusk/claude-accounts/actions/workflows/ci.yml)

**One Claude subscription per folder.** You can run Claude Code with your work, personal or client account depending on the folder you're in. MCP servers are shared between accounts, and when one account hits its usage limit you can continue the same conversation on another.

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

Requirements: Node.js 18+ and Claude Code with a claude.ai subscription. The installer also adds a Claude Code skill (`~/.claude/skills/claude-accounts`), so Claude can manage your accounts for you.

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
| `claude-accounts bind <account> [dir]` / `unbind [dir]` | Central folder binding, with no file in the repo. |
| `claude-accounts default\|rename\|remove` | Manage accounts. Config dirs are never deleted. |
| `claude-accounts install\|uninstall [zsh\|bash\|powershell]` | Shell functions, `StopFailure` hook and statusline wrapper. |

## How it works

- **Separate logins.** Each account is its own `CLAUDE_CONFIG_DIR`, so it has its own login (Keychain on macOS, `.credentials.json` elsewhere), history, sessions and MCP OAuth tokens.
- **Shared setup.** `CLAUDE.md`, `settings.json`, `skills`, `agents`, `commands` and `plugins` are linked from `~/.claude`. On Windows, directories become junctions, and files are copied on every launch if symlinks aren't allowed.
- **Shared MCP servers.** User- and local-scope MCP servers are merged from `~/.claude.json` into the account's `.claude.json` on launch, unless sharing is off for that account.
- **Usage tracking.** Claude Code passes `rate_limits.five_hour` / `seven_day` to the statusline, and the wrapper records them per account. Your original statusline still renders, and the wrapper adds the account name plus a warning when you're over `switch-at`.
- **Hard limits.** A `StopFailure` hook (matcher `rate_limit`) records the session when a request is rejected. After you `/exit`, the launcher offers the next account, copies the transcript into it and runs `claude --resume <id>`.

## Limitations

- Claude Code can't change accounts inside a running session, so the switch happens after `/exit`.
- Usage is only known for accounts you have used since installing.
- IDE extensions and the desktop app don't go through your shell, so they always use the main account.
- claude.ai connectors belong to the claude.ai account and aren't copied between accounts.

## Uninstall

```bash
claude-accounts uninstall
rm -rf ~/.claude-accounts ~/.claude/skills/claude-accounts
```

`uninstall` restores your original statusline. A copy of `settings.json` from before the install is kept at `~/.claude-accounts/settings.backup.json`.

## Development

```bash
node --test test/
```

CI runs the tests on Linux, macOS and Windows with Node 18 and 22. It also smoke-tests both installers and deploys GitHub Pages from `main`.

Not affiliated with Anthropic. MIT licensed.
