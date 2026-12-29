#!/usr/bin/env bash
# Runs cargo through cargo.sh and prints only what is wrong, and how long it took. The exit code is cargo's.
# Usage: scripts/quiet.sh test -p jirst -- board::      The whole output: target/quiet-test.log
# LOG=core gives it another file, for two at the same time.
set -uo pipefail
cd "$(git rev-parse --show-toplevel)"
mkdir -p target
log="target/quiet-${LOG:-$1}.log" from=$SECONDS
scripts/cargo.sh "$@" >"$log" 2>&1
code=$?
if ((code)); then
  grep -E -A12 '^error|panicked at|^test .* FAILED$|^Waited' "$log" | head -150
fi
awk '/^test result:/ {passed += $4; failed += $6} /^Waited/ {print}
  END {if (passed + failed) print passed " passed, " failed " failed"}' "$log"
echo "$1: $( ((code)) && echo "FAILED ($code)" || echo fine), $((SECONDS - from)) s, $log"
exit $code
