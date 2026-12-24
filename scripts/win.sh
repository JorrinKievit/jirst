#!/usr/bin/env bash
# Runs cargo on Windows from WSL, e.g. scripts/win.sh run -p jirst
# Up to three can run at once, each in its own folder with its own build output.
set -euo pipefail
cd "$(dirname "$0")/.."
home=$(cd /mnt/c && wslpath "$(cmd.exe /c 'echo %USERPROFILE%' 2>/dev/null </dev/null | tr -d '\r')")
mkdir -p "$home/jirst-build" "$HOME/.cache/jirst"
slot=
for n in 1 2 3; do
  exec 9>"$HOME/.cache/jirst/win-$n.lock"
  if flock -n 9; then slot=$n; break; fi
done
if [[ -z $slot ]]; then slot=1; exec 9>"$HOME/.cache/jirst/win-1.lock"; flock 9; fi
dest="$home/jirst-build/$slot"
mkdir -p "$dest"
# Compares contents and gives changed files a new time. Copying the old times would
# make cargo skip files that came from another branch.
rsync -rlc --delete --exclude /target --exclude .git ./ "$dest/"
cd "$dest"
cmd.exe /c "set PATH=%USERPROFILE%\\.cargo\\bin;C:\\Strawberry\\perl\\bin;%PATH%&& cargo $*"
