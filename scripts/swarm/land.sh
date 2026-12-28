#!/usr/bin/env bash
# Puts this worktree's block on main as one commit. One block at a time, so main doesn't move under
# the check, and the check doesn't share the computer with that of other blocks.
# Usage: scripts/swarm/land.sh B07 [--base <commit>] [--rows F001,F002] [--note "text for the queue"]
#   --base  the commit your branch started from, if that had other blocks in it that weren't on main yet
#   --rows  rows of the feature map that become done
# The commit gets the message of your first one. Everything must be committed. Run it in the background.
# Leave the files alone while it runs.
# Exit 3: conflicts. Solve them, `git add`, `git rebase --continue`, then run it again.
# Any other failure: fix it, commit, run it again. Nothing is on main until it says so.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
block=${1:?Which block?}; shift
[[ $block != -* ]] || { sed -n '2,/^set /{/^#/p}' "$0"; exit 2; } # queue.py takes --help as fine, and it would land
base= rows= note=
while (($#)); do
  case $1 in
    --base) base=$2 ;; --rows) rows=$2 ;; --note) note=$2 ;;
    *) echo "Unknown: $1" >&2; exit 2 ;;
  esac
  shift 2
done
here=$(dirname "$0")
[[ -z $(git status --porcelain) ]] || { git status --short; echo "Commit everything first." >&2; exit 2; }
[[ ! -d $(git rev-parse --git-path rebase-merge) ]] || { echo "Finish the rebase first." >&2; exit 2; }

lock=$(git rev-parse --path-format=absolute --git-common-dir)/land.lock # shared by all worktrees
exec 7>>"$lock"
if ! flock -n 7; then echo "Waiting for: $(cat "$lock")"; flock 7; fi
echo "$block, since $(date +%H:%M)" >"$lock"
trap ': >"$lock"' EXIT

onto_main() {
  # Other worktrees move origin/main at any moment, so everything here goes by this one commit.
  git fetch -q origin main
  main=$(git rev-parse FETCH_HEAD)
  if [[ $base ]]; then
    base=$(git rev-parse -q --verify "$base^{commit}") || { echo "The base isn't a commit." >&2; exit 2; }
    if git merge-base --is-ancestor "$base" HEAD; then
      git update-ref refs/worktree/landed-base "$base" # only this worktree sees it
    elif [[ $(git rev-parse -q --verify refs/worktree/landed-base) == "$base" ]]; then
      base= # an earlier try moved the branch off it already
    else
      echo "This branch doesn't start from ${base::8}. Give the commit you wrote down as your base, not the name of a branch." >&2
      exit 2
    fi
  fi
  if ! git rebase -q ${base:+--onto} "$main" ${base:+"$base"} 7>&-; then
    git diff --name-only --diff-filter=U
    echo "Conflicts. Solve them, continue the rebase, then run this again." >&2
    exit 3
  fi
  base=
}

onto_main
"$here/queue.py" show "$block" >/dev/null
[[ -z $rows ]] || "$here/queue.py" rows "$rows" --check
first=$(git rev-list --reverse "$main..HEAD" | sed -n 1p)
[[ $first ]] || { echo "There is nothing to put on main." >&2; exit 2; }
if (($(git rev-list --count "$main..HEAD") > 1)); then
  git reset -q --soft "$main"
  git commit -q --no-verify -C "$first"
fi
for try in 1 2 3; do
  checked=$(git rev-parse HEAD)
  scripts/check.sh 7>&-
  if [[ $(git rev-parse HEAD) != "$checked" || -n $(git status --porcelain --untracked-files=no) ]]; then
    echo "Files changed during the check, so it says nothing. Commit them and run this again." >&2
    exit 1
  fi
  # The queue is changed last and on the newest main, so it never conflicts.
  "$here/queue.py" set "$block" done ${note:+--note "$note"}
  [[ -z $rows ]] || "$here/queue.py" rows "$rows"
  git commit -q --amend --no-edit --no-verify --only -- docs
  if git push -q origin HEAD:main 2>/dev/null; then
    echo "$block is on main: $(git log -1 --format='%h %s')"
    git push -qf origin "HEAD:refs/heads/feat/block-${block,,}" || echo "Its branch on origin is still the old one: git push -f origin HEAD:feat/block-${block,,}"
    : >"$lock"
    exec 7>&- # the next block can land
    trap - EXIT
    scripts/check.sh after
    exit 0
  fi
  git reset -q --keep "$checked"
  onto_main # the queue moved, or someone pushed code past this script
done
echo "Could not push to main after $try tries. See git push origin HEAD:main." >&2
exit 1
