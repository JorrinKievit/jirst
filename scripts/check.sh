#!/usr/bin/env bash
# The full check: formatting, clippy and all tests in WSL. scripts/swarm/land.sh runs it, so you don't have to.
# Prints only what is wrong. The whole output is in target/quiet-*.log.
# scripts/check.sh full: with the tests, also in fast mode.
# Code that already passed isn't checked again: only docs changed, or a push had to be repeated.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
export PATH="$HOME/.cargo/bin:$PATH"
passed="$HOME/.cache/jirst/passed"
if [[ ${1-} == after ]]; then # land.sh, once the block is on main and others can land
  # New dependencies or build settings: new worktrees start with them from now on. They compiled GPUI again for a day because nobody did this.
  cat Cargo.toml Cargo.lock | cmp -s - "$HOME/.cache/jirst/seed/made-from" || scripts/seed.sh >target/quiet-seed.log 2>&1 || echo "scripts/seed.sh failed, see target/quiet-seed.log" >&2
  exit 0
fi
[[ -z $(git status --porcelain --untracked-files=no) ]] || { echo "Commit first: the check is for a commit." >&2; exit 2; }
# DESIGN.md too: a test compares its colours.
code=$(git ls-tree HEAD -- crates DESIGN.md Cargo.toml Cargo.lock rust-toolchain.toml | sha256sum | cut -d' ' -f1)
if grep -qsx "$code" "$passed"; then echo "This code passed before."; exit 0; fi

cargo fmt --check
scripts/quiet.sh clippy --workspace --all-targets -- -D warnings
# Fast mode, on while this file exists: three blocks land without the tests, the fourth runs them all. See docs/swarm.md.
fast="$HOME/.cache/jirst/fast"
if [[ -e $fast && ${1-} != full ]]; then
  if grep -qsx "$code" "$fast" || (($(wc -l <"$fast") < 3)); then
    grep -qsx "$code" "$fast" || echo "$code" >>"$fast"
    echo "Fast mode: the tests were NOT run."
    exit 0
  fi
fi
scripts/quiet.sh test --workspace --no-fail-fast
echo "$code" >>"$passed"
[[ ! -e $fast ]] || : >"$fast"
