#!/usr/bin/env bash
# Removes the worktree and branches of a block that is done. Settle its thread first.
# Usage: scripts/swarm/finish.sh B30
# Keeps everything and says why if something isn't on main.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
branch="feat/block-${1,,}"
git fetch -q --prune
# todo: a final check that found something, and gets another pass.
[[ $(scripts/swarm/queue.py show "$1" | sed -n 7p) =~ ^(done|todo)$ ]] || { echo "$1 isn't done, or this worktree is behind main." >&2; exit 1; }
on_main() { git merge-base --is-ancestor "$1" origin/main; }
tree=$(git worktree list --porcelain | awk -v b="branch refs/heads/$branch" '/^worktree /{t=substr($0,10)} $0==b{print t}')
if git rev-parse -q --verify "origin/$branch" >/dev/null; then
  on_main "origin/$branch" || { echo "origin/$branch isn't on main. Did scripts/swarm/land.sh finish?" >&2; exit 1; }
fi
if git show-ref -q --verify "refs/heads/$branch"; then
  on_main "$branch" || { echo "$branch has commits that aren't on main." >&2; exit 1; }
fi
if [[ $tree ]]; then
  [[ -z $(git -C "$tree" status --porcelain) ]] || { git -C "$tree" status --short; echo "$tree has something that isn't committed." >&2; exit 1; }
  git worktree remove --force "$tree"
fi
git show-ref -q --verify "refs/heads/$branch" && git branch -qD "$branch"
git push -q origin --delete "$branch" 2>/dev/null || true
echo "$1 is cleaned up."
