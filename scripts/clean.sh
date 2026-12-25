#!/usr/bin/env bash
# Deletes build output that nobody uses any more: the target folders of reviewers' worktrees
# and of copies in temporary folders. Everything else stays, and cargo can make it again.
# Skips what changed in the last 30 minutes or has a program running in it.
# In the Windows build folders that are free it deletes the old builds of Jirst itself, at most
# every 6 hours. They grow by several GB a day. The compiled dependencies stay.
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

cache="$HOME/.cache/jirst"
home=$(cd /mnt/c && wslpath "$(cmd.exe /c 'echo %USERPROFILE%' 2>/dev/null </dev/null | tr -d '\r')")
for n in 1 2 3; do
  folder="$home/jirst-build/$n"
  [[ -d $folder/target ]] || continue
  [[ -z $(find "$cache/win-$n.cleaned" -mmin -360 2>/dev/null) ]] || continue
  exec 9>"$cache/win-$n.lock" # the same lock as in win.sh, which also holds it while the app runs
  if ! flock -n 9; then echo "in use: $folder"; continue; fi
  echo "$folder"
  if (cd "$folder" && cmd.exe /c "set PATH=%USERPROFILE%\\.cargo\\bin;%PATH%&& cargo clean ${1:-} -p jirst -p jirst-core" </dev/null); then
    [[ ${1:-} == --dry-run ]] || touch "$cache/win-$n.cleaned"
  fi
  exec 9>&-
done

# The free space that counts is on the Windows drive. WSL's own disk always looks emptier.
df -h --output=avail /mnt/c | tail -1 | xargs echo "Free on C:"
