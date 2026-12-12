#!/usr/bin/env bash
set -euo pipefail

BASE="${CLAUDE_ACCOUNTS_BASE:-https://laratusk.github.io/claude-accounts}"
REPO="https://github.com/laratusk/claude-accounts"
DIR="$HOME/.claude-accounts"
SKILL_DIR="$HOME/.claude/skills/claude-accounts"

bold() { printf '\033[1m%s\033[0m\n' "$*"; }
fail() { printf '\033[31m%s\033[0m\n' "$*" >&2; exit 1; }

case "$(uname -s)" in
  Darwin) os=apple-darwin ;;
  Linux) os=unknown-linux-musl ;;
  *) fail "Unsupported system: $(uname -s). On Windows, use install.ps1." ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) arch=aarch64 ;;
  x86_64 | amd64) arch=x86_64 ;;
  *) fail "Unsupported processor: $(uname -m)." ;;
esac
target="$arch-$os"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

bold "Installing claude-accounts into $DIR"
if curl -fsSL "$BASE/bin/$target/claude-accounts" -o "$tmp/claude-accounts"; then
  chmod +x "$tmp/claude-accounts"
elif command -v cargo >/dev/null 2>&1; then
  echo "No prebuilt program for $target. Building it with cargo."
  cargo install --quiet --locked --git "$REPO" --root "$tmp/cargo"
  mv "$tmp/cargo/bin/claude-accounts" "$tmp/claude-accounts"
else
  fail "No prebuilt program for $target, and cargo is not there to build one (https://rustup.rs)."
fi

mkdir -p "$SKILL_DIR"
curl -fsSL "$BASE/skill/SKILL.md" -o "$SKILL_DIR/SKILL.md"
echo "Skill installed in ${SKILL_DIR/#$HOME/~}"

shell="${1:-}"
if [ -z "$shell" ]; then
  case "$(basename "${SHELL:-zsh}")" in
    bash) shell=bash ;;
    *) shell=zsh ;;
  esac
fi
# The program copies itself into $DIR/bin and sets up the shell, the PATH and Claude's settings.
"$tmp/claude-accounts" install "$shell"
# The Node version that this one replaces.
rm -f "$DIR/claude-accounts.mjs"

echo
bold "Done. Next:"
echo "  1. Open a new terminal, and restart your IDE"
echo "  2. claude-accounts add <alias|email>"
echo "  3. claude-accounts login <alias|email>"
echo "  4. cd your/project && claude-accounts use <alias|email>"
