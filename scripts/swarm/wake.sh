#!/usr/bin/env bash
# What an orchestrator needs to know when it wakes, in one call. Run it in its own worktree:
# that is reset to main.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
[[ ! -e $main/STOP ]] || { echo "STOP exists in $main: end here."; exit 0; }
git -C "$main" pull -q --ff-only || echo "Look at $main: it can't be updated."
[[ -z $(git status --porcelain) ]] || { git status --short; echo "Something here isn't committed." >&2; exit 1; }
git fetch -q --prune
git merge-base --is-ancestor HEAD origin/main || { echo "This worktree has commits of its own. An orchestrator runs this in its own worktree." >&2; exit 1; }
git reset -q --hard origin/main
scripts/swarm/queue.py
echo
scripts/swarm/usage.sh || echo "usage.sh failed: at most 3 blocks per account"
echo
land=$(git rev-parse --path-format=absolute --git-common-dir)/land.lock
[[ ! -s $land ]] || echo "Landing now: $(cat "$land")"
echo "Worktrees:"
git worktree list --porcelain | sed -n 's/^worktree //p' | while read -r tree; do
  [[ $tree != "$main" && $tree != "$PWD" && -d $tree ]] || continue
  # A thread that works has a program running or files that change.
  running=$(for p in /proc/[0-9]*; do
    [[ $(readlink "$p/cwd" 2>/dev/null)/ == "$tree"/* ]] && ps -o etimes=,time=,args= -p "${p#/proc/}" 2>/dev/null
  done | grep -vE 'claude|codex|node ' | sort -rn | head -1 | cut -c1-110 || true)
  changed=$(find "$tree" -path '*/target/*/*' -prune -o -type f -printf '%T@\n' 2>/dev/null | awk '$1 > m {m = $1} END {printf "%d", m}' || true) # files come and go while it looks
  echo "  $(basename "$tree"): changed $((($(date +%s) - ${changed:-0}) / 60)) min ago${running:+, longest program (seconds, processor time): $running}"
done
echo
scripts/clean.sh | tail -4
