#!/usr/bin/env bash
set -euo pipefail

BASE="${CLAUDE_ACCOUNTS_BASE:-https://laratusk.github.io/claude-accounts}"
DIR="$HOME/.claude-accounts"
SKILL_DIR="$HOME/.claude/skills/claude-accounts"

bold() { printf '\033[1m%s\033[0m\n' "$*"; }
fail() { printf '\033[31m%s\033[0m\n' "$*" >&2; exit 1; }

command -v node >/dev/null 2>&1 || fail "Node.js 18+ is required. Install it from https://nodejs.org (or: brew install node) and re-run."
major="$(node -p 'process.versions.node.split(".")[0]')"
[ "$major" -ge 18 ] || fail "Node.js 18+ is required (found $(node -v))."

bold "Installing claude-accounts into $DIR"
mkdir -p "$DIR" "$SKILL_DIR"
curl -fsSL "$BASE/claude-accounts.mjs" -o "$DIR/claude-accounts.mjs.tmp"
mv "$DIR/claude-accounts.mjs.tmp" "$DIR/claude-accounts.mjs"
curl -fsSL "$BASE/skill/SKILL.md" -o "$SKILL_DIR/SKILL.md"
echo "Skill installed in ${SKILL_DIR/#$HOME/~}"

shell="${1:-}"
if [ -z "$shell" ]; then
  case "$(basename "${SHELL:-zsh}")" in
    bash) shell=bash ;;
    *) shell=zsh ;;
  esac
fi
node "$DIR/claude-accounts.mjs" install "$shell"

echo
bold "Done. Next:"
echo "  1. Open a new terminal"
echo "  2. claude-accounts add <alias|email>"
echo "  3. claude-accounts login <alias|email>"
echo "  4. cd your/project && claude-accounts use <alias|email>"
