#!/usr/bin/env bash
# Runs cargo in WSL with a build folder that worktrees share, e.g. scripts/cargo.sh test --workspace
# A new worktree then compiles only Jirst, not GPUI and OpenSSL again.
# Up to three can run at once, each in its own build folder. More wait.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cache="$HOME/.cache/jirst"
mkdir -p "$cache"
slot=
for n in 1 2 3; do
  exec 9>"$cache/wsl-$n.lock"
  if flock -n 9; then slot=$n; break; fi
done
if [[ -z $slot ]]; then slot=1; exec 9>"$cache/wsl-1.lock"; flock 9; fi
export CARGO_TARGET_DIR="$cache/target-$slot"
# ponytail: every worktree leaves its own Jirst build behind. Above 25 GB the folder starts empty again.
if [[ -d $CARGO_TARGET_DIR ]] && (($(du -s --block-size=1G "$CARGO_TARGET_DIR" | cut -f1) > 25)); then rm -rf "$CARGO_TARGET_DIR"; fi
exec nice cargo "$@"
