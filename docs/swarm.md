# How the swarm works

Agents build Jirst without the owner. One **orchestrator** thread hands out **blocks** from [blocks.md](blocks.md), and each worker thread builds one. It ends when every row of the [feature map](feature-map.md) outside "Browser" is `done`.

On 2026-12-24 the owner asked for threads that queue each other until everything is built, and to be asked as little as possible. Later that day they asked for one orchestrator to do the queueing, watching and settling. So launching worker threads, merging to `main` and approving designs need no permission.

## A worker thread

1. **Check the brake.** If `~/jirst/STOP` exists, end here.
2. **Start clean.** `git fetch`, reset your worktree branch to `origin/main`. Your block is the one in your first message. The orchestrator marks it `busy`.
3. **Build it.** Follow its plan, tests first. Read the help pages in the feature map for its rows. If the plan turns out wrong, fix the plan in the same branch. Anything on screen follows [ui.md](ui.md).
4. **Prove it.**
   - `scripts/cargo.sh test --workspace`, `scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass in WSL. Build through `scripts/cargo.sh` everywhere, also for one test. Plain `cargo` in a new worktree compiles GPUI and OpenSSL again, which takes minutes and slows down everyone else.
   - `scripts/win.sh test --workspace` passes.
   - The feature works in the running Windows app against the test site, and you looked at a screenshot in light and dark.
   - Use the normal build. A release build is only for the end of a part, because the owner doesn't want to wait for one per block.
5. **Get it reviewed** by a fresh agent (`delegate_task`, role `review`). Start it as soon as the tests pass in WSL, and do the rest of step 4 while it works. Give it the plan and the diff, not your opinion, and tell it to build with `scripts/cargo.sh`. A block with a screen also gets the design review in [ui.md](ui.md). Fix what holds up. Have it check again after a serious fix.
6. **Merge.** Rebase on `origin/main`, run step 4's tests again, set the block and its feature map rows to `done`, and push to `main` as one commit named after the feature. A row is `done` only when all of step 4 is true for it. The exception is a row that the design of its part names as impossible to show on the test site: there, tests against the fake Jira are enough, and the block's notes say so.
7. **Clean up.** Run `cargo clean` if your worktree has a `target` folder, and settle your own thread (`t3_thread_organize`, `settle`). Leave it open if your block is `blocked` or `owner`.
8. **Report.** Send the orchestrator `B07 is done. Act as the orchestrator, following ~/jirst/docs/swarm.md.` (or `blocked`, or `owner`) with `t3_thread_send`, `mode: queue`, `freshContext: true`. Don't launch workers yourself. End with two lines: what works now, and what you left out.

Stuck after three real attempts: push the branch, set the block to `blocked` with the reason, then do steps 7 and 8. Something only the owner can do: the same, with `owner` as the status.

## Planning blocks

A planning block writes a design in `docs/superpowers/specs` and a plan in `docs/superpowers/plans`, in the style of the ones there. The [part 1 design](superpowers/specs/2026-12-23-part-1-boards-design.md) is approved, so its plans only need step 3 onward.

1. Read the code that exists, and the help page and API docs of every row in scope.
2. Settle `Check` rows from the official API docs. If the API can't do it, change the source to Local, Jirst setting or Browser and say why. Browser is the last resort: the goal is full parity.
3. Design it to behave like Jira. Where Jira's behaviour answers a question, that is the answer.
4. A fresh reviewer approves the design and plan in the owner's place. It checks that every row in scope is covered.
5. Add the build blocks to blocks.md. Each is one thread's work and lists its rows and Needs. Blocks that can run side by side touch different files. A block with a screen needs B09 and names the skills from [ui.md](ui.md) it uses. End the part with one polish block for all its screens together: `emil-kitchen-sink`, `emil-improve-animations`, `emil-find-animation-opportunities`, `emil-remove-animations`, `emil-interrupt-ui` and `emil-break-ui`. Add the new blocks to the Needs of the final check. Needs name only blocks whose code this one uses or whose files it rewrites. Never let a block wait for a polish block or a whole part: every extra link makes the whole build longer.

Planning blocks can run at the same time. Read what the others have pushed, and reuse their parts instead of planning them twice. New blocks are numbered from B46 for part 3, B100 for part 4 and B200 for part 5.

Rows missing from the feature map get added there and to a block.

## The orchestrator

Thread It wakes when a worker reports. The owner turned the scheduled check off on 2026-12-24, so leave it off. Each time it starts without memory, so everything it needs to know is in blocks.md and the thread list. It builds nothing itself, and it is the only one that hands out blocks. Each time:

1. `STOP` exists: end. Otherwise run `git -C ~/jirst pull --ff-only` and reset your own worktree to `origin/main`. Change blocks.md only there.
2. **Watch.** For each `busy` block, look up its thread. Still working, or waiting on a delegate or a command: leave it. Stopped by a usage limit: leave it until the limit resets, then resume it. That doesn't count as a resume. Stopped before the block was `done`: send that thread `Continue your block, following docs/swarm.md.` If blocks.md shows it was already resumed twice, set the block to `todo` so a new thread takes it, or to `blocked` if that happened before. Note each resume in blocks.md.
3. **Settle.** For each worker whose block is `done` and whose turn has ended: settle its thread if it's still open, then remove its worktree if everything in it is merged.
4. **Queue.** `scripts/usage.sh` says for each Claude account how many blocks may be `busy` on it. `providerInstanceId` in the thread list says which account a block is on. The owner allows both accounts. Keep it to eight blocks together, because they share this computer. If more are busy, let them finish. While fewer are, take the first `todo` block whose Needs are all `done`. If the thread list has no open thread for it yet, launch one: `t3_thread_launch`, title such as `B07 Plan part 5`, message `Build block B07, following docs/swarm.md as a worker thread.`, worktree from `origin/main` with `startFromOrigin: true`, and `modelSelection` with the account that has the most room as `instanceId`, model `claude-opus-5-6` and effort `high`. Set the block to `busy` with the thread id, commit `start: B07` and push to `main`.
5. **Finish.** Every block `done`: say that Jirst is finished.

Keep this thread open and pinned. Report what is running, what finished, and any block that is `blocked` or `owner`, in a few lines. If nothing changed since your last report, say only that.

If the owner writes here, answer them. Turn what they want changed into a block, or pass it to the worker that is on it.

## Limits

- **Jira:** only the test site, only through `scripts/test-jira.sh` or Jirst itself signed in there. The owner's work site is for the owner. Make your own test data, label it with your block id, and change or delete only what carries your label. Don't invite anyone.
- **The test login** is in `~/.config/jirst`. It stays out of the repo, logs, task texts and command lines.
- **Accounts and publishing:** the GitHub repo stays private. No releases, no paid services, no posts anywhere.
- **The computer:** stay in your worktree, `%USERPROFILE%\jirst-build` and `%USERPROFILE%\Jirst`. New system software is an `owner` block. The owner is using this computer: open test windows without taking focus and close them.
- **Mac builds** run on GitHub once a week, because they use up free minutes ten times as fast.

## End of a part

The thread that finishes the last block of a part builds the release and copies it to `%USERPROFILE%\Jirst\jirst.exe`, so the owner can use it. It also measures the targets of that part's design in that build. If that file is in use, name it `jirst-new.exe`.
