#!/usr/bin/env bash
# Runs cargo on Windows from WSL, e.g. scripts/win.sh run -p jirst
# COPY=/mnt/c/some/jirst.exe also copies the app that was built.
# Up to three can run at once, each in its own folder with its own build output.
set -euo pipefail
cd "$(dirname "$0")/.."
home=$(cd /mnt/c && wslpath "$(cmd.exe /c 'echo %USERPROFILE%' 2>/dev/null </dev/null | tr -d '\r')")
mkdir -p "$home/jirst-build" "$HOME/.cache/jirst"
here=$PWD
slot=
# A folder this worktree used last comes first, because its Jirst is still built there.
# When all are busy, the first one that is free again.
until [[ $slot ]]; do
  for folders in mine all; do
    for n in 1 2 3; do
      [[ $folders == all || $(cat "$HOME/.cache/jirst/win-$n.worktree" 2>/dev/null) == "$here" ]] || continue
      exec 9>"$HOME/.cache/jirst/win-$n.lock"
      if flock -n 9; then slot=$n; break 2; fi
    done
  done
  [[ $slot ]] || sleep 2
done
echo "$here" >"$HOME/.cache/jirst/win-$slot.worktree"
dest="$home/jirst-build/$slot"
echo "Windows folder $slot" >&2
mkdir -p "$dest"
# Compares contents and gives changed files a new time. Copying the old times would
# make cargo skip files that came from another branch.
rsync -rlc --delete --exclude /target --exclude .git ./ "$dest/"
cd "$dest"
cmd.exe /c "set PATH=%USERPROFILE%\\.cargo\\bin;C:\\Strawberry\\perl\\bin;%PATH%&& cargo $*"
# Before another worktree gets this folder.
if [[ ${COPY-} ]]; then mkdir -p "$(dirname "$COPY")"; cp target/debug/jirst.exe "$COPY"; fi
