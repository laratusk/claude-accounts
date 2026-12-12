---
name: claude-accounts
description: Install, configure and use claude-accounts - multiple Claude subscription accounts per folder (.claudes file), in the terminal and in IDEs that start Claude themselves, MCP sharing between accounts, and switching to another account when one hits its usage limit. Use when the user asks to add/switch/bind a Claude account, set which account a project uses, why a session or an IDE runs on the wrong account, set fallback accounts or a switch threshold, check which account or how much usage is left, or install claude-accounts.
---

# claude-accounts

claude-accounts runs Claude Code with a different subscription account per folder. Each account is a separate `CLAUDE_CONFIG_DIR`, so it has its own login. Everything else is shared with the main `~/.claude`:

- `CLAUDE.md`, `settings.json`, `skills`, `agents`, `commands` and `plugins` are linked.
- The sessions of a folder are the same files for every account (hard links), so any account can resume them and an IDE that lists `~/.claude` sees them all.
- The memory of a folder is kept under `~/.claude` for every account.

Home page and docs: https://laratusk.github.io/claude-accounts

## Calling the CLI

It is one native program. The `claude` and `claudes` shell functions are only defined in interactive shells, so from the Bash tool call the program by its path:

```bash
~/.claude-accounts/bin/claude-accounts <command>
```

On Windows (PowerShell): `& "$HOME\.claude-accounts\bin\claude-accounts.exe" <command>`.

Check whether it is installed first: `test -x ~/.claude-accounts/bin/claude-accounts`.

## Installing

Install it only when the user asks. It puts the program in `~/.claude-accounts/bin`, edits the user's shell profile (functions, and that folder at the front of PATH) and `~/.claude/settings.json` (it adds a `StopFailure` hook and wraps the statusline, and it backs up `settings.json` first):

- macOS / Linux: `curl -fsSL https://laratusk.github.io/claude-accounts/install.sh | bash`
- Windows PowerShell: `irm https://laratusk.github.io/claude-accounts/install.ps1 | iex`

After installing, the user needs to open a new terminal, and to restart their IDE (it reads PATH when it starts).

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
| Link the profiles to `~/.claude` now | `sync [<a>]` |

Run these from the project folder, because `use`, `fallback`, `switch-at` and `status` work on the nearest `.claudes` file.

## Things Claude cannot do itself

These need a real terminal and a browser, so ask the user to run them, for example by typing `! <command>` in the prompt:

- Logging in: `claude-accounts login <a>`, or start `claude` with that account and run `/login`.
- `claude` / `claudes`. These are interactive launchers and they start a new Claude session.
- Switching the account of the *current* session. The user has to `/exit`. The `claude` launcher then offers to continue the same conversation on another account.

To see which login an account really holds, without starting a session: `CLAUDE_CONFIG_DIR=<its config dir> claude auth status` (leave `CLAUDE_CONFIG_DIR` unset for the main account). Two aliases can hold the same login, and a login can have ended.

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

## IDEs and other programs (macOS and Linux)

A program that starts Claude itself (JetBrains Air, a script) does not have the shell functions. It finds `~/.claude-accounts/bin/claude` first on PATH, which is claude-accounts under another name:

- It uses the account of the folder: `.claudes`, then the central map, then the default account.
- It never asks, and it refuses to start when `.claudes` names an account that does not exist.
- It keeps a `CLAUDE_CONFIG_DIR` that the caller set.

When an IDE session runs on the wrong account:

1. `claude-accounts status` in the project folder says which account the folder gets.
2. The statusline of the session shows the account it runs on.
3. The IDE reads PATH when it starts, so it needs a restart after install. A login shell must find the shim: `zsh -lic 'whence -p claude'` should print `~/.claude-accounts/bin/claude`. On Linux, an IDE started from the desktop menu gets the PATH of the desktop session, not of the shell profile: start it from a terminal, or put `~/.claude-accounts/bin` at the front of PATH in `~/.profile`.
4. The session you are in right now tells you its own account: `CLAUDE_CONFIG_DIR` is unset for the main account, else it is the account's config dir.

## How limits are detected

- The statusline wrapper records `rate_limits.five_hour` / `seven_day` for the running account into `~/.claude-accounts/usage/<account>.json` and shows a warning when the account crosses `switch-at`.
- The `StopFailure` hook (matcher `rate_limit`) records the session id and transcript when a request is rejected.
- When the user exits, the launcher offers another account. If they accept, it runs `claude --resume <session-id>` there. The transcript is already there, because accounts share the sessions of a folder.
- Usage is only known for accounts that have run at least once since install.

## Files

`~/.claude-accounts/`:

| File | Contents |
|---|---|
| `bin/claude-accounts` | the program |
| `bin/claude` | the same program for callers that look for `claude` on PATH |
| `accounts` | `alias<TAB>config-dir` |
| `default` | default account |
| `map` | central folder bindings |
| `share-mcp` | MCP sharing per account |
| `usage/` | usage per account |
| `statusline-original.json` | the statusline that was wrapped |
| `settings.backup.json` | `settings.json` before install |

In an account's config dir, `sessions`, `tasks`, `todos` and `ide` are links to the same folders of `~/.claude`. `projects` is a real folder whose transcripts are hard links to those under `~/.claude/projects`. Do not replace `projects` with a link: Claude Code then refuses to write memory notes and to read saved tool output.

To uninstall, run `~/.claude-accounts/bin/claude-accounts uninstall`.
