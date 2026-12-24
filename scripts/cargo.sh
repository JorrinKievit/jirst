#!/usr/bin/env bash
# Runs cargo in WSL, e.g. scripts/cargo.sh test --workspace
# Each worktree has its own build folder, so after an edit only what changed is built again.
# A new worktree starts with a copy of the compiled dependencies, not with GPUI and OpenSSL.
# Up to four can run at once. More wait.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cache="$HOME/.cache/jirst"
mkdir -p "$cache"
here=$(git rev-parse --show-toplevel)
export CARGO_TARGET_DIR="$here/target"
# ponytail: the copy is made by hand with scripts/seed.sh. Do that again when Cargo.lock has changed a lot.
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
for n in 1 2 3 4; do
  exec 9>"$cache/run-$n.lock"
  if flock -n 9; then exec nice cargo "$@"; fi
done
# All are taken, so wait for one of them. A random one, because otherwise everyone waits for the same one.
exec 9>"$cache/run-$((RANDOM % 4 + 1)).lock"
flock 9
exec nice cargo "$@"
