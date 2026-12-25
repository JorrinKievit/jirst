#!/usr/bin/env bash
# Deletes build output that nobody uses any more: the target folders of reviewers' worktrees
# and of copies in temporary folders. Everything else stays, and cargo can make it again.
# Skips what changed in the last 30 minutes or has a program running in it.
# Workers' own worktrees (feat-block-*) are cleaned by the worker and removed by the orchestrator.
# Usage: scripts/clean.sh [--dry-run]
set -euo pipefail
trees=${JIRST_TREES:-$HOME/.t3/worktrees/jirst}
temp=${JIRST_TEMP:-/tmp/claude-$(id -u)}

in_use() { # the folder that holds target
  local link cwd
  for link in /proc/[0-9]*/cwd; do
    cwd=$(readlink "$link" 2>/dev/null) || continue
    [[ $cwd/ == "$1"/* ]] && return 0
  done
  [[ -n $(find "$1/target" -mmin -30 -print -quit) ]]
}

{
  find "$trees" -mindepth 2 -maxdepth 2 -path "$trees/t3-*" -type d -name target -print0
  find "$temp" -path "$temp/*jirst*" -type d -name target -prune -print0 2>/dev/null || true
} | while IFS= read -r -d '' target; do
  # Only what cargo made.
  [[ -e $target/.rustc_info.json || -e $target/CACHEDIR.TAG ]] || continue
  if in_use "${target%/target}"; then echo "in use: $target"; continue; fi
  echo "$(du -sh "$target" | cut -f1) $target"
  [[ ${1:-} == --dry-run ]] || rm -rf -- "$target"
done
