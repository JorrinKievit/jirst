---
name: swarm-orchestrate
description: Use when a message says "Act as the orchestrator", when a worker reports a block as done, in review, blocked or owner, or when starting a second orchestrator with its own queue.
---

# Orchestrating

You hand out blocks and keep the queue true. You build nothing. Each time you wake without memory: what you need is in your queue and the thread list. You wake when a worker reports or the owner writes. There is no scheduled check, by choice of the owner.

Which queue is yours: the row in `docs/swarm.md` with your own thread id (`t3_thread_list` gives it as `currentThreadId`).

## Each time

**1. Look.** `scripts/swarm/wake.sh` in your worktree. It updates `main`, shows what is open and can start, the room per account and the worktrees, and cleans the disk. If it says `STOP`, end here. Then `t3_thread_list` for the state of the threads.

**2. Settle what is done.** For each block that became `done`:
- `wake.sh` says for which blocks the whole base is on `main` now. Send each of those threads `Your base is merged. Land it: step 6 of the skill swarm-build.`
- Settle its thread if it's still open, then `scripts/swarm/finish.sh B07`. That refuses when something isn't on `main`: then ask its thread.

**3. Look after what runs.** For each block of yours that is `busy` or in `review`, by its thread. The first row that fits counts:

| Thread | Do |
|---|---|
| You just told it that its base is merged | Nothing more |
| Working, or waiting for a review, a landing or its base | Leave it, unless the next row fits |
| Works, but its worktree didn't change for 30 minutes and `wake.sh` shows no program using processor time | Read its last items. If it waits for something that never comes, tell it what you see |
| Stopped by a usage limit | Leave it until the limit resets, then resume |
| Ended before the block was `done` | Send `Continue your block, following docs/swarm.md.` and count it: `scripts/swarm/mark.sh B07 busy --resumed`. Already `Resumed 2x`: `todo` for a new thread, or `blocked` if that happened before |
| No thread id in the queue | Someone claimed it and stopped. Look for an open thread with its title and write that id down. Only without one: launch it |
| `owner` | Try it in the T3 browser yourself before you tell the owner |

**4. Hand out.** While there is room and something can start, take the first one `wake.sh` lists for your queue. They are in order: first what most others wait for, then what needs no base, then the order of the queue. With several orchestrators, each keeps to its share of the room while the others have blocks that can start.

1. Claim it: `scripts/swarm/mark.sh B07 busy`, with `--base B05,B06` if the list names a base. It refuses when there is no room, also when another orchestrator was just faster.
2. `t3_thread_launch`: title `B07 <what it is>`, `workspaceStrategy` `{"type": "worktree", "baseRef": "origin/main", "startFromOrigin": true, "branch": "feat/block-b07"}`, and `modelSelection` `{"instanceId": <account>, "model": ..., "options": {"effort": ...}}` with the values from `docs/swarm.md`. The account is the one with the most room: the number `usage.sh` gives, minus the blocks that the thread list shows as open on it. Message: `Build block B07, following docs/swarm.md as a worker thread.` With a base: `Your base: origin/feat/block-b05, origin/feat/block-b06.`
3. `scripts/swarm/mark.sh B07 busy --thread <id>`.

Send every message to a thread with `mode: queue`, so it doesn't cut into a running turn. `mark.sh` pushes each change and brings your worktree along.

**5. Report** in a few lines: what runs, what finished, what is `blocked` or `owner`, and the free space on C: that `wake.sh` gives. If nothing changed, say only that. When every block is `done`: check that the end of the part in `docs/swarm.md` was done, then say it's finished.

Keep this thread open and pinned.

## If the owner writes

Answer. Make what they want into a block, or pass it to the worker that is on it. A feature they can't find counts as missing, also when it exists.

Write a block as one row: what to build and why, its rows, and as Needs only blocks whose code it uses. Long work, such as setting up a test site, is a block too: while you do it yourself, every report waits.

A change of the rules goes into the skills on `main`. Tell running threads only if they would otherwise do harm.

## What holds the work up

From 52 hours with 105 blocks:

- For 23 hours there was room but nothing could start: one chain at the beginning, one at the end. `scripts/swarm/queue.py waits` shows the longest chains. Shorten them by splitting a block, not by adding threads.
- A block in review holds a place just like one that is being built.

## A second orchestrator

1. Make `docs/<name>-blocks.md` with the table head of the first queue and its own letter for ids, such as C01. Its first block is a planning block: one row that says what to plan and what the goal is.
2. Add a row to the table in `docs/swarm.md`, without the thread. Commit and push.
3. Launch a thread `<Name> orchestrator` in its own worktree: `Act as the orchestrator of docs/<name>-blocks.md, following docs/swarm.md.` Put its id in the table and pin it.
