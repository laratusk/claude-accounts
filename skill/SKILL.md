---
name: claude-accounts
description: Install, configure and use claude-accounts - multiple Claude subscription accounts per folder (.claudes file), MCP sharing between accounts, and switching to another account when one hits its usage limit. Use when the user asks to add/switch/bind a Claude account, set which account a project uses, set fallback accounts or a switch threshold, check which account or how much usage is left, or install claude-accounts.
---

# claude-accounts

claude-accounts runs Claude Code with a different subscription account per folder. Each account is a separate `CLAUDE_CONFIG_DIR` (its own login, history and MCP OAuth tokens). `CLAUDE.md`, `settings.json`, `skills`, `agents`, `commands` and `plugins` are linked from the main `~/.claude`, so every account shares them.

Home page and docs: https://laratusk.github.io/claude-accounts

## Calling the CLI

The shell functions (`claude`, `claudes`, `claude-accounts`) are only defined in interactive shells. From the Bash tool, call the script directly:

```bash
node ~/.claude-accounts/claude-accounts.mjs <command>
```

On Windows (PowerShell): `node "$HOME\.claude-accounts\claude-accounts.mjs" <command>`.

Check whether it is installed first: `test -f ~/.claude-accounts/claude-accounts.mjs`.

## Installing

Install it only when the user asks. It edits the user's shell profile and `~/.claude/settings.json` (it adds a `StopFailure` hook and wraps the statusline, and it backs up `settings.json` first):

- macOS / Linux: `curl -fsSL https://laratusk.github.io/claude-accounts/install.sh | bash`
- Windows PowerShell: `irm https://laratusk.github.io/claude-accounts/install.ps1 | iex`

Requires Node.js 18+. After installing, the user needs to open a new terminal.

## Commands Claude can run

Accounts are referenced by alias or by login email.

| Goal | Command |
|---|---|
| List accounts, logins, usage, central map | `list` |
| What this folder uses and why | `status` |
| Add an account | `add <alias\|email> [config-dir]` |
| Remove / rename / set default | `remove <a>`, `rename <a> <alias>`, `default <a>` |
| Share MCP servers with main account | `share <a> on\|off` |
| Project account (writes `.claudes`) | `use <a>` |
| Accounts to offer when this one runs out | `fallback <a> [<b>...]` or `fallback none` |
| When to offer the switch | `switch-at 90%` / `switch-at limit` / `switch-at off` |
| Folder binding without a file | `bind <a> [dir]`, `unbind [dir]` |

Run these from the project folder, because `use`, `fallback`, `switch-at` and `status` work on the nearest `.claudes` file.

## Things Claude cannot do itself

These need a real terminal and a browser, so ask the user to run them, for example by typing `! <command>` in the prompt:

- Logging in: `claude-accounts login <a>`, or start `claude` with that account and run `/login`.
- `claude` / `claudes`. These are interactive launchers and they start a new Claude session.
- Switching the account of the *current* session. The user has to `/exit`. The `claude` launcher then offers to continue the same conversation on another account.

## `.claudes` file

The nearest `.claudes` up the directory tree wins over the central map:

```
account = me@company.com
fallback = personal, side@gmail.com
switch-at = 90%
```

- `account`: alias or email.
- `fallback`: offered in order when the account is over `switch-at` or has hit its limit. If no fallback is set, any other account without a recorded limit is offered.
- `switch-at`: a percentage of the 5-hour or weekly window, `limit` (only when a request is actually rejected), or `off`. The default is `90%`.

The file holds no secrets. Aliases are personal, though, so prefer emails if the file is committed.

## How limits are detected

- The statusline wrapper records `rate_limits.five_hour` / `seven_day` for the running account into `~/.claude-accounts/usage/<account>.json` and shows a warning when the account crosses `switch-at`.
- The `StopFailure` hook (matcher `rate_limit`) records the session id and transcript when a request is rejected.
- When the user exits, the launcher offers another account. If they accept, it copies the transcript into that account's profile and runs `claude --resume <session-id>` there.
- Usage is only known for accounts that have run at least once since install.

## Files

`~/.claude-accounts/`:

| File | Contents |
|---|---|
| `accounts` | `alias<TAB>config-dir` |
| `default` | default account |
| `map` | central folder bindings |
| `share-mcp` | MCP sharing per account |
| `usage/` | usage per account |
| `statusline-original.json` | the statusline that was wrapped |
| `settings.backup.json` | `settings.json` before install |

To uninstall, run `node ~/.claude-accounts/claude-accounts.mjs uninstall`.
