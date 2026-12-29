#!/usr/bin/env bash
# The full check: formatting, clippy and all tests in WSL. scripts/swarm/land.sh runs it, so you don't have to.
# Prints only what is wrong. The whole output is in target/quiet-*.log.
# scripts/check.sh full: with the tests, also in fast mode.
# Code that already passed isn't checked again: only docs changed, or a push had to be repeated.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
export PATH="$HOME/.cargo/bin:$PATH"
passed="$HOME/.cache/jirst/passed"
code_of() { git ls-tree HEAD -- crates DESIGN.md Cargo.toml Cargo.lock rust-toolchain.toml | sha256sum | cut -d' ' -f1; }
# Those of core mostly wait, so next to those of the app they cost no time: 8 minutes instead of 13.
all_tests() {
  scripts/quiet.sh test --workspace --no-run || return
  LOG=core scripts/quiet.sh test --workspace --no-fail-fast --lib &
  local core=$! code=0
  LOG=app scripts/quiet.sh test --workspace --no-fail-fast --bins || code=1
  wait "$core" || code=1
  return "$code"
}
# Fast mode, off unless someone makes this file: every fourth block that lands runs all tests, once it is on main
# and others can land. "due" says that they have to run. After a failure it names the worktree that
# fixes it, so nobody else runs them on code that can't pass. The owner had it on for one night, 2026-12-28.
fast="$HOME/.cache/jirst/fast" due="$HOME/.cache/jirst/fast-due"
if [[ ${1-} == after ]]; then # land.sh, once the block is on main and others can land
  # New dependencies or build settings: new worktrees start with them from now on. They compiled GPUI again for a day because nobody did this.
  cat Cargo.toml Cargo.lock | cmp -s - "$HOME/.cache/jirst/seed/made-from" || scripts/seed.sh >target/quiet-seed.log 2>&1 || echo "scripts/seed.sh failed, see target/quiet-seed.log" >&2
  [[ -e $due ]] || exit 0
  whose=$(cat "$due")
  [[ -z $whose || $whose == "$PWD" ]] || exit 0
  mv "$due" "$due.$$" 2>/dev/null || exit 0 # another block took it
  rm -f "$due.$$"
  echo "On main. Now all tests, for the last four blocks. Leave the files alone."
  if all_tests; then
    code_of >>"$passed"
    exit 0
  fi
  echo "$PWD" >"$due"
  echo "The block is on main, but tests fail there. Fix them, also when another block broke them, run those by name and land again." >&2
  exit 1
fi
[[ -z $(git status --porcelain --untracked-files=no) ]] || { echo "Commit first: the check is for a commit." >&2; exit 2; }
# DESIGN.md too: a test compares its colours.
code=$(code_of)
if grep -qsx "$code" "$passed"; then echo "This code passed before."; exit 0; fi

cargo fmt --check
scripts/quiet.sh clippy --workspace --all-targets -- -D warnings
if [[ -e $fast && ${1-} != full ]]; then
  grep -qsx "$code" "$fast" || echo "$code" >>"$fast"
  if (($(wc -l <"$fast") > 3)); then
    : >"$fast"
    [[ -e $due ]] || : >"$due"
  fi
  echo "Fast mode: the tests were NOT run before landing."
  exit 0
fi
all_tests
echo "$code" >>"$passed"
[[ ! -e $fast ]] || : >"$fast"
