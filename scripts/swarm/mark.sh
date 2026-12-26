#!/usr/bin/env bash
# Changes the queue on main, from any worktree and without touching what you have there.
# Usage: scripts/swarm/mark.sh B07 review --base B05 --note "text"   (the arguments of queue.py set)
# Tells a worker whether the orchestrator has something to do now.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
queue=$(realpath "$(dirname "$0")/queue.py")
block=$1 status=$2
temp=$(mktemp -d)
tree=$PWD
trap 'cd "$tree"; git worktree remove --force "$temp/main" 2>/dev/null || true; rm -rf "$temp"' EXIT
git fetch -q origin main
git worktree add -q --detach "$temp/main" origin/main
cd "$temp/main"
for try in 1 2 3 4 5; do
  "$queue" set "$@"
  if git diff --quiet; then echo "$block already was $status."; break; fi
  git commit -qam "$status: $block"
  if git push -q origin HEAD:main 2>/dev/null; then echo "$block is $status on main."; break; fi
  ((try < 5)) || { echo "Could not push the change of $block." >&2; exit 1; }
  git fetch -q origin main
  git reset -q --hard origin/main
done
if [[ $status == busy || $status == todo ]]; then # the orchestrator itself
  git -C "$tree" merge -q --ff-only origin/main 2>/dev/null || true
elif [[ $status == review ]] && ! "$queue" starts "$block"; then
  echo "Nothing starts because of this. Don't wake the orchestrator."
else
  echo "Wake the orchestrator."
fi
