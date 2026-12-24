#!/usr/bin/env bash
# Runs cargo in WSL with a build folder that worktrees share, e.g. scripts/cargo.sh test --workspace
# A new worktree then compiles only Jirst, not GPUI and OpenSSL again.
# Up to three can run at once, each in its own build folder. More wait.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cache="$HOME/.cache/jirst"
mkdir -p "$cache"
here=$(git rev-parse --show-toplevel)
slot=
# A folder this worktree used last comes first, because Jirst is still built there.
for folders in mine all; do
  for n in 1 2 3; do
    [[ $folders == all || $(cat "$cache/target-$n/worktree" 2>/dev/null) == "$here" ]] || continue
    exec 9>"$cache/wsl-$n.lock"
    if flock -n 9; then slot=$n; break 2; fi
  done
done
if [[ -z $slot ]]; then slot=1; exec 9>"$cache/wsl-1.lock"; flock 9; fi
export CARGO_TARGET_DIR="$cache/target-$slot"
# ponytail: above 25 GB the folder starts empty again.
if [[ -d $CARGO_TARGET_DIR ]] && (($(du -s --block-size=1G "$CARGO_TARGET_DIR" | cut -f1) > 25)); then rm -rf "$CARGO_TARGET_DIR"; fi
# To cargo, Jirst is the same package in every worktree. If another one built it after your files
# changed, cargo would run that build and call it yours.
if [[ $(cat "$CARGO_TARGET_DIR/worktree" 2>/dev/null) != "$here" ]]; then
  rm -rf "$CARGO_TARGET_DIR"/*/build/jirst*
  mkdir -p "$CARGO_TARGET_DIR"
  echo "$here" >"$CARGO_TARGET_DIR/worktree"
fi
exec nice cargo "$@"
