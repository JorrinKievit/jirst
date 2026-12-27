#!/usr/bin/env bash
# Tries the scripts of the swarm in a throwaway repo with its own origin. Takes a few seconds.
set -euo pipefail
from=$(realpath "$(dirname "$0")")
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
fail() { echo "FAILED at line ${BASH_LINENO[0]}: $*" >&2; exit 1; }
has() { grep -qF -- "$2" <<<"$1" || fail "expected '$2' in: $1"; }
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t

git init -q --bare -b main "$temp/origin"
git clone -q "$temp/origin" "$temp/main" 2>/dev/null
cd "$temp/main"
git checkout -qb main 2>/dev/null || true
mkdir -p docs scripts
cp -r "$from" scripts/swarm
sed -i 's/^ROOM = [0-9]*/ROOM = 5/' scripts/swarm/queue.py # the tests below count on five
printf '#!/usr/bin/env bash\n[[ ${1-} != after ]] || exit 0\necho check >>%q\nsleep 0.3\n! grep -rq BROKEN code\n' "$temp/checks" >scripts/check.sh
printf '#!/usr/bin/env bash\necho clean\n' >scripts/clean.sh
chmod +x scripts/*.sh
mkdir code; seq 9 >code/a
cat >docs/blocks.md <<'T'
| ID | Part | Block | Rows | Needs | Status | Thread and notes |
|---|---|---|---|---|---|---|
| B01 | 1 | One | F001 | | busy | `mcp:launch:1`. Keep this |
| B02 | 1 | Two | F002 | | busy | `mcp:launch:2` |
| B03 | 1 | Three | none | B01-B02 | todo |  |
| B04 | 1 | Four | none | B03 | todo | Found before |
T
sed 's/B0/C0/g; s/busy/todo/' docs/blocks.md >docs/confluence-blocks.md
printf '| F001 | One | 1 | API | todo | |\n| F002 | Two | 1 | API | todo | [x](y) |\n' >docs/feature-map.md
git add -A; git commit -qm start; git push -q origin main 2>/dev/null
for n in 1 2 3; do git worktree add -q -b "feat/block-b0$n" "$temp/b0$n"; done

# The queue counts both files.
out=$(scripts/swarm/queue.py)
has "$out" "Room for 3 more"; has "$out" "can start: C01"
grep -q "can start: B03" <<<"$out" && fail "B03 can't start yet"

# In review: only the last one lets something start.
cd "$temp/b01"; has "$(scripts/swarm/mark.sh B01 review)" "Don't wake"
cd "$temp/b02"; out=$(scripts/swarm/mark.sh B02 review --note "a | b"); has "$out" "Wake the orchestrator"
git fetch -q; git -C "$temp/main" pull -q; has "$(cd "$temp/main"; scripts/swarm/queue.py)" "B03 Three, 1 wait for it, base B01, B02"
[[ -z $(git status --porcelain) ]] || fail "mark.sh changed the worktree"

# Handing out: the thread, the base and how often it was resumed.
cd "$temp/main"
scripts/swarm/mark.sh B03 busy --base B01,B02 >/dev/null; scripts/swarm/mark.sh B03 busy --thread mcp:launch:3 >/dev/null
scripts/swarm/mark.sh B03 busy --resumed >/dev/null; scripts/swarm/mark.sh B03 busy --resumed >/dev/null
has "$(scripts/swarm/queue.py show B03)" '`mcp:launch:3`, base B01, B02. Resumed 2x'
grep -q "whole base" <<<"$(scripts/swarm/queue.py)" && fail "the base isn't on main yet"

# Two at once: both arrive, each as one commit, with their status and row.
cd "$temp/b01"; sed -i 's/^2$/two/' code/a; git commit -qam "feat: one"; echo x >code/b; git add -A; git commit -qm "fix review"
cd "$temp/b02"; sed -i 's/^8$/eight/' code/a; git commit -qam "feat: two"
(cd "$temp/b01" && scripts/swarm/land.sh B01 --rows F001 >"$temp/1" 2>&1) & one=$!
(cd "$temp/b02" && scripts/swarm/land.sh B02 --rows F002 --note "Left out: c" >"$temp/2" 2>&1) & two=$!
wait $one || fail "$(cat "$temp/1")"; wait $two || fail "$(cat "$temp/2")"
cd "$temp/main"; git pull -q
has "$(scripts/swarm/queue.py)" "whole base is on main"
[[ $(git log --format=%s | grep -c '^feat') == 2 && $(git log --format=%s | grep -c 'fix review') == 0 ]] || fail "$(git log --oneline)"
grep -qx two code/a && grep -qx eight code/a || fail "lost code"
[[ $(grep -c '| done |' docs/feature-map.md) == 2 ]] || fail "rows"
has "$(scripts/swarm/queue.py show B02)" "Left out: c"; has "$(scripts/swarm/queue.py show B01)" "Keep this"

# A conflict and a failing check leave main alone.
cd "$temp/b03"; sed -i 's/^2$/TWO/' code/a; git commit -qam "feat: three"
code=0; scripts/swarm/land.sh B03 >"$temp/3" 2>&1 || code=$?
[[ $code == 3 ]] || fail "conflict gave $code: $(cat "$temp/3")"
seq 9 | sed 's/^2$/TWO/; s/^8$/eight/' >code/a; echo BROKEN >code/c; git add -A; GIT_EDITOR=true git rebase --continue >/dev/null 2>&1
scripts/swarm/land.sh B03 >"$temp/3" 2>&1 && fail "landed a failing check"
[[ $(git rev-parse origin/main) == $(git -C "$temp/main" rev-parse HEAD) ]] || fail "main moved"
git rm -qf code/c; git commit -qm fix
scripts/swarm/land.sh B03 >"$temp/3" 2>&1 || fail "$(cat "$temp/3")"

# On a base in review: only its own commit moves, also when it is run again after a failing check.
cd "$temp/main"; git pull -q
git worktree add -q -b feat/block-c01 "$temp/c01"; git worktree add -q -b feat/block-b04 "$temp/b04"
cd "$temp/c01"; printf 'base\nwrong\n' >code/base; git add -A; git commit -qm "feat: c01"
cd "$temp/b04"; git merge -q --no-edit feat/block-c01; base=$(git rev-parse HEAD); echo BROKEN >code/four; git add -A; git commit -qm "feat: four"
cd "$temp/c01"; sed -i /wrong/d code/base; echo late >>code/base; git commit -qam "fix"; scripts/swarm/land.sh C01 >"$temp/4" 2>&1 || fail "$(cat "$temp/4")"
cd "$temp/b04"
at=$(git rev-parse origin/main)
for wrong in deadbeef origin/feat/block-c01 origin/main; do scripts/swarm/land.sh B04 --base $wrong >"$temp/4" 2>&1 && fail "took the base $wrong"; done
scripts/swarm/land.sh b04 --base "$base" >"$temp/4" 2>&1 && fail "took a block that doesn't exist"
grep -q "isn't in a queue" "$temp/4" || fail "$(cat "$temp/4")"
scripts/swarm/land.sh B04 --base "$base" >"$temp/4" 2>&1 && fail "landed a failing check"
git fetch -q; [[ $(git rev-parse origin/main) == "$at" ]] || fail "main moved"
echo four >code/four; git commit -qam fix
scripts/swarm/mark.sh C02 busy >/dev/null
scripts/swarm/land.sh B04 --rows F009 >"$temp/4" 2>&1 && fail "took a row that doesn't exist"
[[ -z $(git status --porcelain) ]] || fail "a wrong row left changes"
scripts/swarm/land.sh B04 --base "$base" >"$temp/4" 2>&1 || fail "$(cat "$temp/4")"
[[ $(cat code/base) == $'base\nlate' ]] || fail "the base was overwritten"

# Someone pushes right after the rebase, while others fetch: their file stays.
git clone -q "$temp/origin" "$temp/other"; hook=$(git rev-parse --git-common-dir)/hooks/post-rewrite
printf '#!/usr/bin/env bash\nrm "$0"\nunset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE\ncd %q\ngit pull -q; echo x >theirs; git add -A; git commit -qm theirs; git push -q\ngit -C %q fetch -q\n' "$temp/other" "$temp/main" >"$hook"; chmod +x "$hook"
git worktree add -q --detach "$temp/five" "$base"; cd "$temp/five"; git checkout -qb feat/block-c03; git reset -q --hard origin/main~1
echo 5 >code/five; git add -A; git commit -qm "feat: five"; echo 6 >code/five; git commit -qam more
scripts/swarm/land.sh C03 >"$temp/5" 2>&1 || fail "$(cat "$temp/5")"
[[ ! -e $hook ]] || fail "the hook didn't run"
git fetch -q; git cat-file -e origin/main:theirs || fail "undid the push of someone else"

# What is edited during the check isn't published and isn't lost.
cp scripts/check.sh "$temp/check"; printf 'echo during >>code/a\n' >>scripts/check.sh; git commit -qam "edits during the check"
at=$(git rev-parse origin/main)
scripts/swarm/land.sh C03 >"$temp/5" 2>&1 && fail "landed with edits"
git fetch -q; [[ $(git rev-parse origin/main) == "$at" ]] || fail "published edits"; grep -q during code/a || fail "lost edits"
git reset -q --hard origin/main

# No more than five.
cd "$temp/main"; git pull -q
cp docs/blocks.md "$temp/blocks"; sed -i 's/| done |/| busy |/' docs/blocks.md
scripts/swarm/queue.py set C04 busy 2>/dev/null && fail "six open"; git checkout -q docs

# Only what is on main can be cleaned up.
git branch feat/block-c02; scripts/swarm/finish.sh C02 >/dev/null 2>&1 && fail "cleaned a block that isn't done"
scripts/swarm/finish.sh B01 >/dev/null; [[ ! -d $temp/b01 ]] || fail "worktree is still there"
echo y >"$temp/b02/new"; scripts/swarm/finish.sh B02 >/dev/null 2>&1 && fail "removed work that isn't committed"
[[ -d $temp/b02 ]] || fail "removed b02"
rm "$temp/b02/new"; (cd "$temp/b02"; echo z >code/z; git add -A; git commit -qm z); git worktree remove "$temp/b02"
scripts/swarm/finish.sh B02 >/dev/null 2>&1 && fail "deleted commits that aren't on main"
git worktree add -q "$temp/b02" feat/block-b02; for n in {1..1000}; do echo >"$temp/b02/$n"; done

# Waking up.
git worktree add -q -b orchestrator "$temp/o"; cd "$temp/o"
out=$(scripts/swarm/wake.sh 2>&1); has "$out" "can start: C04"; has "$out" "b02: changed 0 min ago"; has "$out" clean
touch "$temp/main/STOP"; has "$(scripts/swarm/wake.sh)" "end here"
echo "All fine."
