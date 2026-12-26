#!/usr/bin/env bash
# Keeps this worktree's compiled dependencies as the start for new worktrees. Jirst itself stays out:
# to cargo it is the same package in every worktree, so a new one could run this one's build.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
scripts/cargo.sh test --workspace --no-run
scripts/cargo.sh clippy --workspace --all-targets
scripts/cargo.sh test --release -p jirst-core --lib --no-run
cache="$HOME/.cache/jirst"
exec 8>"$cache/seed.lock"
flock 8
rm -rf "$cache/seed.new"
for profile in debug release; do
  mkdir -p "$cache/seed.new/$profile"
  rsync -a --exclude 'jirst*' "target/$profile/build" "$cache/seed.new/$profile/"
done
cat Cargo.toml Cargo.lock >"$cache/seed.new/made-from" # so check.sh sees when it's old
rm -rf "$cache/seed"
mv "$cache/seed.new" "$cache/seed"
