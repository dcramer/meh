#!/bin/sh

set -eu
agents=$HOME/agents
program() {
  mkdir -p "$(dirname "$agents/$1")"
  printf '#!/bin/sh\nexec /opt/node/bin/node "%s/scripts/look/%s" "$@"\n' "$agents" "$2" > "$agents/$1"
  chmod 755 "$agents/$1"
}
mkdir -p "$agents"
tar -xf - -C "$agents"
program node_modules/@anthropic-ai/claude/claude claude.mjs
mkdir -p "$agents/node_modules/@anthropic-ai/claude-agent-sdk"
claude=$(sed -n "s/.*claudeCodeVersion: process.env.LOOK_CLAUDE ?? '\(.*\)'.*/\1/p" "$agents/scripts/look/look.mjs")
[ -n "$claude" ] || { echo "scripts/look/look.mjs says no version of Claude any more" >&2; exit 1; }
echo "{\"claudeCodeVersion\":\"$claude\"}" > "$agents/node_modules/@anthropic-ai/claude-agent-sdk/package.json"
echo "import '$agents/scripts/look/claude.mjs';" > "$agents/claude.mjs"
for signed_in in "$HOME/.meh/accounts/claude" "$HOME/.claude"; do
  mkdir -p "$signed_in"
  echo '{}' > "$signed_in/.credentials.json"
done
if [ "$(uname -s)" != Darwin ]; then
  mkdir -p "$HOME/.config/environment.d"
  printf 'MEH_AGENTS=%s\nMEH_NODE=/opt/node/bin/node\n' "$agents" > "$HOME/.config/environment.d/agents.conf"
  systemctl --user set-environment "MEH_AGENTS=$agents" MEH_NODE=/opt/node/bin/node
fi
mkdir -p "$HOME/calc"
cd "$HOME/calc"
git config --global user.name Someone
git config --global user.email someone@example.com
git init --quiet --initial-branch main
printf 'def add(a, b):\n    return a - b\n' > calc.py
git add calc.py
git commit --quiet --message 'Add calc'
