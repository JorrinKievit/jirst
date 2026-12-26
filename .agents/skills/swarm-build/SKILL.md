---
name: swarm-build
description: Use when a thread is asked to build, continue or fix a block of a swarm ("Build block B07"), or is told that its base is merged.
---

# Building a block

One thread builds one block, from the queue to `main`. Values of this project, such as its limits and which skills a block needs, are in `docs/swarm.md`. Your block is in the queue: `scripts/swarm/queue.py show B07`.

Measured over 105 blocks, building took 51 minutes and everything after the offer 71. The model worked in only 5% of that second part. The rest was waiting: for tests, for a second round of review, and for the last run. So the rules below are about running less and getting it right before the review.

## 1. Start clean

`git fetch`, then reset your branch to `origin/main`. If your message names base branches, which are blocks still in review, merge each of them with `git merge --no-edit`. Write down the commit you end on: that is your **base**.

For a newer version of a base later: make the new base the same way on a temporary branch, run `git rebase --onto <new base> <old base>`, and write down the new one.

## 2. Build

Follow the plan of your block, tests first. Without a plan the row is the plan: write what you decide in the plan or design document of that area. If the plan turns out wrong, fix it in the same branch: behaviour, tests and facts, not private signatures.

- Read the help page of each of your rows **sentence by sentence**, and decide for each sentence: built, or left out with the reason in the plan. The final check found 23 features this way that no block had noticed.
- A line `**With B46:**` in a task is a part that also needs a block you don't wait for. Look for those in your task and for your own id in others: `grep -rn 'With [^:]*B47\b' docs`. Whoever lands last builds the part. So look again before the offer and before landing: if the other block is `done` or its branch is on `origin`, take it into your base and build it. Otherwise leave it and say so in your report. If two others share a part that is missing, leave it to them.

**Running things.** The computer is shared, so each run costs the others time too.

| Do | Because |
|---|---|
| Collect your changes, then run the tests of what you changed once | Every extra run waits in the line of all threads |
| Write a long run to a file, in the background, and read the file | `\| tail` hides that the build failed |
| Keep the time limit of a background run at 30 minutes, and at two hours for landing | A command that hangs then wakes you. Three threads waited up to 40 minutes for something that never came |
| Before you wait for a line in a log, check that the program prints it and what it prints when it fails | Same |
| Leave the files alone while a build of them runs | It tests a mix |
| Go on with something else while a run is busy, and end your turn only when nothing is left | |

## 3. Check it yourself

Go through the checklist of this project (`docs/swarm.md` names the skill) with your diff next to it, and through the plan line by line: each named test exists and each step is done. Reviewers use the same list. None of 313 reviews came back empty, and most findings were on that list.

Commit when it is right and its tests pass.

## 4. Offer it

```bash
git push -f origin HEAD:feat/block-b07
scripts/swarm/mark.sh B07 review            # with --base B03,B05, all of them, if your base got another block
```

It says whether to wake the orchestrator. If so: `t3_thread_send` to the thread that `docs/swarm.md` names for your queue, `mode: queue`, `freshContext: true`, message `B07 is in review. Act as the orchestrator, following docs/swarm.md.`

Start the reviewers in the same minute, all at once, with `delegate_task`, role `review`, `isolation: shared`, and no `target`, so they get your model. The task is only this, because the rest is in their instructions:

> Follow .claude/agents/code-reviewer.md in this repo. Block B07, commit \<sha>, base \<sha>.

A block with a screen also gets `design-reviewer.md`, with the folder of your screenshots. So try the app before the offer, or give it the screenshots within its first minutes. A block with only documents gets one reviewer.

They read your commit, not your files, so you can go on: try the app on Windows, tidy up.

## 5. Fix once

Wait until all reviews are in, then handle them together. For each finding:

1. Check that it's true. Reviewers run nothing, so the proof is yours: write the test that they name and see it fail.
2. List every other way into the same state: other callers, the menu, the key, the drag, "Try again", restart. Put the fix where all of them pass. **Every second review in this project found a fix that covered only the reported case or broke a neighbour.**
3. Treat the reviewer's own suggestion like any other code. Five times it was the next bug.

Run the tests of what you changed, commit, push to the same branch. If you changed something that other blocks call, tell the threads that have yours as their base.

After a fix for lost or wrong data, a crash, or a missing part of the plan, one second review: `Follow .claude/agents/code-reviewer.md. Second review of block B07, fixes <sha>..<sha>.` and the findings they answer. Fix what it finds and prove it with tests. There is no third.

## 6. Land

While a block in your base isn't `done`, end your turn. The orchestrator wakes you when they all are.

```bash
scripts/swarm/land.sh B07 --base <base commit> --rows F001,F002 --note "What others must know"
```

In the background, with a limit of two hours, and leave your files alone meanwhile. It rebases, makes it one commit with the message of your first one (name that after the feature), runs the full check, sets the block and its rows to `done` and pushes. One block lands at a time. Don't run the full check yourself: it would run twice.

- `--base` only if your branch started from blocks in review. It may stay there when you run it again.
- `--rows` only rows that are really `done`, as `docs/swarm.md` defines it.
- `--note`: at most two sentences, only what someone else needs later. Everything else belongs in the plan.
- When it stops, it says what to do. After a conflict: keep both sides, and take the next free number for anything that is numbered.

## 7. Clean up and report

Delete your build output, copies in temporary folders, screenshots and test programs, with the commands in `docs/swarm.md`. Settle your thread with `t3_thread_organize`. Then wake the orchestrator as in step 4, with `B07 is done.`

End with two lines: what works now, and what you left out.

## When it doesn't work

- **Stuck** after three real attempts: push the branch, `mark.sh B07 blocked --note "<reason>"`, report `B07 is blocked.`
- **Only the owner can do it:** first try it yourself in the T3 browser (`preview_*` tools), which is often signed in. Two blocks waited hours for the owner while it took minutes there. If it really is for the owner: the same with `owner`.
- In both cases leave your thread open.
