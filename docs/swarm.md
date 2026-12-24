# How the swarm works

Agents build Jirst without the owner. Each thread takes one **block** from [blocks.md](blocks.md), finishes it, and starts the next threads. It ends when every row of the [feature map](feature-map.md) outside "Browser" is `done`.

On 2026-12-24 the owner asked for threads that queue each other until everything is built, and to be asked as little as possible. So launching the next worker thread, merging to `main` and approving designs need no permission.

## A worker thread

1. **Check the brake.** If `~/jirst/STOP` exists, end here.
2. **Claim.** `git fetch`, reset your worktree branch to `origin/main`. Take the first `todo` block whose Needs are all `done`. If three blocks are already `busy`, or none is ready, settle your thread and end here. Set it to `busy` with your thread id, commit `claim: B07` and push straight to `main`. If the push is rejected, someone was faster: start this step again. Then rename your thread to the block, such as `B07 Plan part 5` (`t3_thread_update`), so the owner can tell the threads apart.
3. **Build it.** Follow its plan, tests first. Read the help pages in the feature map for its rows. If the plan turns out wrong, fix the plan in the same branch. Anything on screen follows [ui.md](ui.md).
4. **Prove it.**
   - `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass in WSL.
   - `scripts/win.sh test --workspace` passes.
   - The feature works in the running Windows app against the test site, and you looked at a screenshot in light and dark.
   - Use the normal build. A release build is only for the end of a part, because the owner doesn't want to wait for one per block.
5. **Get it reviewed** by a fresh agent (`delegate_task`, role `review`). Give it the plan and the diff, not your opinion. A block with a screen also gets the design review in [ui.md](ui.md). Fix what holds up. Have it check again after a serious fix.
6. **Merge.** Rebase on `origin/main`, run step 4's tests again, set the block and its feature map rows to `done`, and push to `main` as one commit named after the feature. A row is `done` only when all of step 4 is true for it.
7. **Queue.** Launch workers until three blocks are running or no block is ready: `t3_thread_launch`, title `Jirst worker`, message `Follow docs/swarm.md as a worker thread.`, worktree from `origin/main` with `startFromOrigin: true`.
8. Run `cargo clean` in your worktree and settle your own thread (`t3_thread_organize`, `settle`), so only working threads stay in the owner's list. Leave it open if your block is `blocked` or `owner`. End with two lines: what works now, and what you left out.

Stuck after three real attempts: push the branch, set the block to `blocked` with the reason, then do steps 7 and 8. Something only the owner can do: the same, with `owner` as the status.

## Planning blocks

A planning block writes a design in `docs/superpowers/specs` and a plan in `docs/superpowers/plans`, in the style of the ones there. The [part 1 design](superpowers/specs/2026-12-23-part-1-boards-design.md) is approved, so its plans only need step 3 onward.

1. Read the code that exists, and the help page and API docs of every row in scope.
2. Settle `Check` rows from the official API docs. If the API can't do it, change the source to Local, Jirst setting or Browser and say why. Browser is the last resort: the goal is full parity.
3. Design it to behave like Jira. Where Jira's behaviour answers a question, that is the answer.
4. A fresh reviewer approves the design and plan in the owner's place. It checks that every row in scope is covered.
5. Add the build blocks to blocks.md. Each is one thread's work and lists its rows and Needs. Blocks that can run side by side touch different files. A block with a screen needs B09 and names the skills from [ui.md](ui.md) it uses. End the part with one polish block for all its screens together: `emil-kitchen-sink`, `emil-improve-animations`, `emil-find-animation-opportunities`, `emil-remove-animations`, `emil-interrupt-ui` and `emil-break-ui`. Add the new blocks to the Needs of the final check.

Rows missing from the feature map get added there and to a block.

## Keeping it going

The hourly check does this:

1. `STOP` exists: end.
2. For each `busy` block, look up its thread. Still working or waiting on a delegate: leave it. Stopped before the block was `done`: send that thread `Continue your block, following docs/swarm.md.` If blocks.md shows it was already resumed twice, set the block to `todo` so a new thread takes it, or to `blocked` if that happened before. Note each resume in blocks.md.
3. Do step 7 of a worker thread.
4. For each worker whose block is `done` and whose turn has ended: settle its thread if it's still open, then remove its worktree if everything in it is merged.
5. Every block `done`: turn off the scheduled check, say that Jirst is finished and leave this thread open. Otherwise settle this thread, unless you report a `blocked` or `owner` block.

Report only what changed: finished parts, and blocks that are `blocked` or `owner`.

## Limits

- **Jira:** only the test site, only through `scripts/test-jira.sh` or Jirst itself signed in there. The owner's work site is for the owner. Make your own test data, label it with your block id, and change or delete only what carries your label. Don't invite anyone.
- **The test login** is in `~/.config/jirst`. It stays out of the repo, logs, task texts and command lines.
- **Accounts and publishing:** the GitHub repo stays private. No releases, no paid services, no posts anywhere.
- **The computer:** stay in your worktree, `%USERPROFILE%\jirst-build` and `%USERPROFILE%\Jirst`. New system software is an `owner` block. The owner is using this computer: open test windows without taking focus and close them.
- **Mac builds** run on GitHub once a week, because they use up free minutes ten times as fast.

## End of a part

The thread that finishes the last block of a part builds the release and copies it to `%USERPROFILE%\Jirst\jirst.exe`, so the owner can use it. It also measures the targets of that part's design in that build. If that file is in use, name it `jirst-new.exe`.
