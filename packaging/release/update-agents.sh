#!/usr/bin/env bash
# Bring the agent programs the release check tests up to date, then say
# which versions are installed against the newest published:
#   - Antigravity (antigravity-cli, AUR) and OpenCode (Arch repos): yay -Syu,
#     a full system upgrade as Arch expects, which asks before it changes
#     anything. Skipped without yay.
#   - Codex and codex-acp: npm's global packages, which no package manager
#     updates (sudo when npm's global folder isn't yours).
#   - Claude Code: `claude update`.
# Then run packaging/release/check.py to test what's new.
set -u

npm_pkgs=(@openai/codex @agentclientprotocol/codex-acp)
aur_pkgs=(antigravity-cli)
repo_pkgs=(opencode)

have() { command -v "$1" >/dev/null 2>&1; }
ver() { have "$1" && "$1" --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -1; }

agents=(codex codex-acp agy opencode claude)
declare -A before
for a in "${agents[@]}"; do before[$a]=$(ver "$a"); done

if have yay; then
    echo "== yay: system upgrade, including ${aur_pkgs[*]} and ${repo_pkgs[*]}"
    # --needed with the names: installs any that are missing, skips the rest.
    yay -Syu --needed "${aur_pkgs[@]}" "${repo_pkgs[@]}" || echo "yay didn't finish; carrying on"
else
    echo "== no yay: update ${aur_pkgs[*]} and ${repo_pkgs[*]} with your package manager"
fi

if have npm; then
    prefix=$(npm config get prefix)
    sudo=()
    [[ -w "$prefix/lib/node_modules" || -w "$prefix/lib" ]] || sudo=(sudo)
    latest=()
    for p in "${npm_pkgs[@]}"; do latest+=("$p@latest"); done
    echo "== npm: ${npm_pkgs[*]} (into $prefix${sudo:+, with sudo})"
    "${sudo[@]}" npm install -g "${latest[@]}" || echo "npm failed; carrying on"
else
    echo "== no npm: install Node.js's npm to update ${npm_pkgs[*]}"
fi

if have claude; then
    echo "== claude update"
    claude update || echo "claude update failed; carrying on"
fi

newest() {
    case "$1" in
        codex) npm view @openai/codex version 2>/dev/null ;;
        codex-acp) npm view @agentclientprotocol/codex-acp version 2>/dev/null ;;
        claude) npm view @anthropic-ai/claude-code version 2>/dev/null ;;
        agy) curl -fsS "https://aur.archlinux.org/rpc/v5/info?arg[]=antigravity-cli" 2>/dev/null |
            grep -oE '"Version":"[0-9]+\.[0-9]+\.[0-9]+' | grep -oE '[0-9.]+$' ;;
        opencode) pacman -Si opencode 2>/dev/null | awk '/^Version/ {print $3; exit}' | grep -oE '^[0-9]+\.[0-9]+\.[0-9]+' ;;
    esac
}

echo
printf '%-10s %-10s %-10s %-10s\n' agent was now newest
for a in "${agents[@]}"; do
    now=$(ver "$a")
    up=$(newest "$a")
    note=""
    # Behind only if the newest sorts after what's here (Claude's own
    # installer can be ahead of npm).
    if [[ -n "$up" && -n "$now" && "$up" != "$now" ]] && [[ $(printf '%s\n%s\n' "$now" "$up" | sort -V | tail -1) == "$up" ]]; then
        note="  <- still behind"
    fi
    [[ "$a" == agy && -n "$note" ]] && note="$note (the AUR package hasn't caught up?)"
    printf '%-10s %-10s %-10s %-10s%s\n' "$a" "${before[$a]:--}" "${now:--}" "${up:-?}" "$note"
done
echo
echo "Next: python3 packaging/release/check.py"
