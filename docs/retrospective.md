# Where the time went

Jirst was built between 24 and 26 December 2026: 120 blocks in 52 hours. This page says what took the time and which rule or script prevents it next time. The rules themselves are in the skills in `.agents/skills`.

Measured on 2026-12-26 from git, the queue and the activity of all 510 threads (T3 Code keeps the start and end of every command), and by reading 313 review reports. Times per block are over the 105 blocks that were offered and then finished.

## The numbers

| | Median | Mean |
|---|---|---|
| Start to offer (`review`) | 51 min | 62 min |
| Offer to first reviews in | 9 min | 10 min |
| First reviews to last review in | 20 min | 21 min |
| Last review to `done` | 36 min | 65 min |
| **Offer to `done`** | **71 min** | **95 min** |

What a thread did in that time, by the clock:

| | Until the offer | After the offer |
|---|---|---|
| Waiting for a command in the background, a review or a base | 21% | **58%** |
| Tests, clippy and builds in WSL | 42% | 23% |
| The Windows app and builds for it | 9% | 6% |
| Loops that wait for a log | 9% | 5% |
| The model itself | 11% | 5% |
| Other commands | 8% | 3% |

Of the time after the offer that a thread was idle, 4,825 minutes were for its own commands, 446 for reviewers and 132 for a base.

By kind of block, median minutes until the offer and after it: core 34 and 48, screens 52 and 83, polish 237 and 340. The first 40 blocks took 46 minutes after the offer and the last 40 took 101, because the tests had grown and eight threads ran them at once.

## The causes

| # | Cause | Evidence | What prevents it |
|---|---|---|---|
| 1 | **All threads ran the full check at the same time.** Alone it takes minutes. Together they made each other 4 to 10 times slower, passed time limits and started again | 148 hours of cargo by the clock held 25 hours of compiling and 50 of tests. Full runs took 5 minutes on the first day and 20 to 50 later. B217 waited 7 hours for its last run | `scripts/swarm/land.sh`: one block lands at a time, and only there the full check runs |
| 2 | **The app's tests use a lot of processor time:** about 5 seconds per test, for 1,200 tests | One full run used over 100 minutes of processor time | See "Faster tests" below |
| 3 | **Too many runs after the offer** | Median 6 test runs, 4 clippy runs and 3 rebases per block, up to 22 | Collect all findings, fix once, run the tests of what changed once |
| 4 | **A second round for nearly every block** | None of 313 reviews came back empty. Every second review found a fix that covered only the reported case or broke a neighbour | `jirst-checks`: the builder goes through the list that reviewers use, before the offer. For fixes: list all routes first |
| 5 | **Nothing could start.** For 23 of the 52 hours there was room without a block for it | One chain at the start (38 blocks long at first) and one at the end | `swarm-plan`: a longest chain of six, checked with `queue.py waits` |
| 6 | **Polish per part and a long tail.** Five polish blocks took 7 to 10 hours each, and the final check waited for them | Eight blocks were open for 73 hours together: B206, B65, B41, B217, B24, B214, B115, B216 | Polish belongs in the block of the screen, with the ten points in `jirst-screens` |
| 7 | **Features nobody had seen.** The fourth pass of the final check compared the help pages sentence by sentence, in minutes, and found 23 gaps | Five extra blocks (B223 to B227) at the end | Planner, builder and reviewer each do it for their rows. In the final check it comes first |
| 8 | **`owner` while it wasn't needed.** B206 stood still for almost 7 hours | In the T3 browser it took two minutes | Try the browser first: `swarm-build` and `swarm-orchestrate` |
| 9 | **Waiting for something that never came** | Three threads, 10 to 40 minutes, only found because another block reported | A limit of 30 minutes on every background run. `wake.sh` shows threads without movement |
| 10 | **Reviewers wrote tests that never finished building** | 44 reports or more | Reviewers only read, and name the test. The builder runs it |
| 11 | **Everyone made the same tools again** | 94 blocks typed their own test filter, 50 their own way to keep the app open, 72 looked up whose `jirst.exe` it was | `quiet.sh`, `app.sh`, `test-jira.sh find` and `make` |
| 12 | **The compiled dependencies for new worktrees were a day old** | New worktrees compiled part of GPUI again, because a comment asked someone to refresh them by hand | `check.sh` refreshes them when they are out of date |
| 13 | **Files that every block adds a line to** | 76 of 127 threads had a conflict, 36 of them in `shell.rs` | The first block of a part splits them per feature |
| 14 | **The orchestrator read 92,000 characters per wake,** and 94 of its 109 wakes for "in review" changed nothing | 257 wakes, median 74 seconds | `wake.sh`, `queue.py`, and `mark.sh` says if a wake is needed |

The orchestrator started a block 55 seconds after a report (median). More than eight places would not have helped, because for most of the time without eight blocks nothing could start.

## Faster tests

GPUI and the other dependencies were compiled without optimisation, also for the tests, which spend nearly all their time in them. With `opt-level = 2` for dependencies in `Cargo.toml`:

| | Before | Now |
|---|---|---|
| 18 board tests, processor time | 119 s | 25 s |
| All 1,281 tests of the app, processor time | over 104 min | 26 min |
| Building again after an edit | 21 s | 20 s |
| The full check (clippy and all 2,386 tests), by the clock, nothing else running | 9.7 min | 4.6 min |

The price is a longer first build of the dependencies, once per change of them, and `check.sh` does that for all worktrees. On Windows it takes about 20 minutes, once in each of the three build folders. Folder 1 has had it. Threads were waiting for tests from the first day on, and the answer then was to run fewer. Nobody measured where the tests spent their time.

## What was found, and when

Reviewers kept finding the same kinds, sorted in `jirst-checks`. Of 201 first reviews about 80% had something serious or to fix before merging, and of 108 second reviews a little over half. They were seldom wrong, but five times the fix they suggested became the next bug (B42, B47, B72, B100, B101). About 60 design reviews found next to nothing about motion, so the design review skips it now unless the diff has motion.

| Pass of the final check | Time | Found |
|---|---|---|
| 1, on seven branches in review | 5 h 17 | about 35 things, 4 new blocks |
| 2, on four branches | 2 h 31 | 4 small ones, 1 block |
| 3, on one branch | 1 h 02 | 4 small ones |
| 4, everything merged | 22 min | 2 bugs and 23 gaps from the help pages, 5 blocks |
| 5, on five branches | 2 h 06 | 10 small ones |
| 6, everything merged | 43 min | nothing |

Plans were good when they had measured Jira first. Nearly every block changed the private signatures in them, and guesses about the API for goals were wrong.

## Tried on old blocks

Fresh agents got only the skills and a task from the past, on a copy of the repo with its own origin.

- Building B228: from the first message to `main` in 39 minutes, most of it test runs with the old build settings. It built the same feature.
- Reviewing B220 as it was first offered: 7 of the 8 findings of the first reviewer, and three new ones, in 2 minutes. The two rounds over the scripts of B229 itself found seven serious mistakes.
- Orchestrating a wake with one block done, one stopped and one waiting for its base: every decision was right.

## Is it faster now?

For Confluence the goal is half the time per block. Compare with these numbers after the first ten blocks: 51 minutes to the offer, 71 after it. The second should fall most, to about 30: 10 for the reviews, 10 for the fixes, 10 to land. If it doesn't, look first at how long blocks wait for `land.sh`.
