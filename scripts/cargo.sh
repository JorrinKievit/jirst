#!/usr/bin/env bash
# Runs cargo in WSL, e.g. scripts/cargo.sh test --workspace
# Each worktree has its own build folder, so after an edit only what changed is built again.
# A new worktree starts with a copy of the compiled dependencies, not with GPUI and OpenSSL.
# Up to four can run at once. More wait in line, and it says so, because that time counts for a time limit too.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cache="$HOME/.cache/jirst"
mkdir -p "$cache"
here=$(git rev-parse --show-toplevel)
export CARGO_TARGET_DIR="$here/target"
# scripts/seed.sh makes the copy. scripts/check.sh runs it when it's out of date.
if [[ ! -d $CARGO_TARGET_DIR && -d $cache/seed ]]; then
  exec 8>"$cache/seed.lock"
  flock 8
  if [[ ! -d $CARGO_TARGET_DIR ]]; then
    rm -rf "$cache/part"
    cp -a "$cache/seed" "$cache/part"
    mv "$cache/part" "$CARGO_TARGET_DIR"
  fi
  exec 8>&-
fi
# Only the first in line looks for a free one.
from=$SECONDS
exec 8>"$cache/line.lock"
flock 8
while true; do
  for n in 1 2 3 4; do
    exec 9>"$cache/run-$n.lock"
    if flock -n 9; then
      exec 8>&-
      ((SECONDS - from < 5)) || echo "Waited $((SECONDS - from)) s for other builds." >&2
      exec nice cargo "$@"
    fi
  done
  sleep 1
done
