# How the swarm works

Agents build Jirst without the owner. One **orchestrator** thread hands out **blocks** from [blocks.md](blocks.md), and each worker thread builds one. It ends when every row of the [feature map](feature-map.md) outside "Browser" is `done`.

On 2026-12-24 the owner asked for threads that queue each other until everything is built, and to be asked as little as possible. Later that day they asked for one orchestrator to do the queueing, watching and settling. So launching worker threads, merging to `main` and approving designs need no permission.

## A worker thread

1. **Check the brake.** If `~/jirst/STOP` exists, end here.
2. **Start clean.** `git fetch`, reset your worktree branch to `origin/main`. If your first message names base branches, blocks still in review, merge each of them into that with `git merge --no-edit`. Write down the commit you end on: that is your **base**. To take a newer version of one later, make a new base the same way on a temporary branch, run `git rebase --onto <new base> <old base>` on yours, and write down the new one. Your block is the one in your first message. The orchestrator marks it `busy`.
3. **Build it.** Follow its plan, tests first. Read the help pages in the feature map for its rows. If the plan turns out wrong, fix the plan in the same branch. Anything on screen follows [ui.md](ui.md).
   A line `**With B46:**` in a task is a part that also needs a block you don't wait for. Whichever of them comes last builds it, so nobody waits. Look for those lines in your own task, and for your own id in other tasks: `grep -rn 'With [^:]*B47\b' docs/superpowers/plans`. Just before step 5, run `git fetch`. If the other block is `done` or its branch is on `origin`, take it into your base and build that part too. If not, leave the part to the other block, and say so when you report. Look again when you merge: if the other one is `done` by then and nobody built the part, you do. If two other blocks are in your base and a part they share isn't there, leave it: the one of them that merges last builds it. Name a block that you took into your base in the message of step 5, so the orchestrator adds it in blocks.md. A feature map row that is tested in such a part becomes `done` with it.
4. **Prove it.** On 2026-12-25 the owner asked for the fewest test runs that still work, because threads spent more time waiting for each other's runs than building. Run a check only where this list asks for it.
   - While you build and before you offer the block: only the tests of what you change, in WSL, such as `scripts/cargo.sh test -p jirst-core --lib -- edits`. Build through `scripts/cargo.sh` everywhere: it starts your worktree with compiled dependencies, which plain `cargo` compiles again.
   - Once, after the last rebase and just before you push to `main`: `scripts/cargo.sh test --workspace`, `scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass in WSL. If one fails, fix it and run only what failed again. If `main` moves while they run, rebase and push without a new run, unless there was a conflict or the new commits change code that yours uses. Then `scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` and the tests of that code are enough.
   - Tests on Windows only if your block touches something that works differently there: the password store, file paths, opening files or links, the clipboard or the window itself. Then run only those tests, once. The whole set runs there at the end of a part.
   - A block with a screen: the feature works in the running Windows app against the test site, and you looked at a screenshot in light and dark. Close the app right after, because it keeps one of the three Windows folders busy. A block without a screen skips Windows.
   - Use the normal build. A release build is only for the end of a part, because the owner doesn't want to wait for one per block.
5. **Offer it, then get it reviewed.** Do this as soon as the tests of what you changed pass in WSL, and try the app on Windows while the reviewer works.
   - Push your commit to `origin` as `feat/block-b07` and send the orchestrator `B07 is in review. Act as the orchestrator, following ~/jirst/docs/swarm.md.`, the same way as in step 8. Blocks that need yours now start on that branch.
   - Start a fresh reviewer (`delegate_task`, role `review`). Give it the plan and your block's own diff, not your opinion. Tell it to read the code and not to run the tests again: only a single test that proves a problem it found, with `scripts/cargo.sh`, in its own worktree and not in a copy of the repo. It reports within 10 minutes, and looks for serious problems first: lost or wrong data, crashes, and plan items that are missing. What it didn't get to, it names.
   - A block with a screen also gets the design review in [ui.md](ui.md), at the same time and with the same 10 minutes.
   - Fix what holds up. After a serious fix, a second review of at most 10 minutes gets only the diff of the fixes and the findings they answer. Fix what that finds and prove it with the tests of that code: there is no third review.
   - Push your fixes to the same branch. If one changes something other blocks call, tell the threads of the blocks that have yours as their base in blocks.md.
6. **Merge.** While a block in your base isn't `done` yet, finish steps 4 and 5 and end your turn: the orchestrator wakes you when they are all merged. Then run `git rebase --onto origin/main <base commit>`, so only your own commits move. Without a base, rebase on `origin/main`. Then do the one full run of step 4, set the block and its feature map rows to `done`, and push to `main` as one commit named after the feature. A row is `done` only when all of step 4 is true for it. The exception is a row that the design of its part names as impossible to show on the test site: there, tests against the fake Jira are enough, and the block's notes say so.
7. **Clean up.** Run `cargo clean` if your worktree has a `target` folder, delete the copies and build output you made in temporary folders and the screenshots in `%USERPROFILE%\jirst-build\b07`, and settle your own thread (`t3_thread_organize`, `settle`). Leave it open if your block is `blocked` or `owner`.
8. **Report.** Send the orchestrator `B07 is done. Act as the orchestrator, following ~/jirst/docs/swarm.md.` (or `blocked`, or `owner`) with `t3_thread_send`, `mode: queue`, `freshContext: true`. Don't launch workers yourself. End with two lines: what works now, and what you left out.

Stuck after three real attempts: push the branch, set the block to `blocked` with the reason, then do steps 7 and 8. Something only the owner can do: the same, with `owner` as the status.

## Planning blocks

A planning block writes a design in `docs/superpowers/specs` and a plan in `docs/superpowers/plans`, in the style of the ones there. The [part 1 design](superpowers/specs/2026-12-23-part-1-boards-design.md) is approved, so its plans only need step 3 onward.

1. Read the code that exists, and the help page and API docs of every row in scope.
2. Settle `Check` rows from the official API docs. If the API can't do it, change the source to Local, Jirst setting or Browser and say why. Browser is the last resort: the goal is full parity.
3. Design it to behave like Jira. Where Jira's behaviour answers a question, that is the answer.
4. A fresh reviewer approves the design and plan in the owner's place. It checks that every row in scope is covered.
5. Add the build blocks to blocks.md. Each is one thread's work and lists its rows and Needs. A block with a screen needs B09 and names the skills from [ui.md](ui.md) it uses. End the part with one polish block for all its screens together: `emil-kitchen-sink`, `emil-improve-animations`, `emil-find-animation-opportunities`, `emil-remove-animations`, `emil-interrupt-ui` and `emil-break-ui`. Add the new blocks to the Needs of the final check. Needs name only blocks whose code this one uses. Changing the same file is no reason to wait: who merges last keeps both sides and takes the next free layout number. When only a small part of a block needs another one, write that part as a `**With B46:**` line in the task and leave the other one out of Needs. Never let a block wait for a polish block or a whole part: every extra link makes the whole build longer. Split a block when a part of it can start earlier, such as the core half of a screen, or a component that can be built in the gallery.

Planning blocks can run at the same time. Read what the others have pushed, and reuse their parts instead of planning them twice. New blocks are numbered from B46 for part 3, B100 for part 4 and B200 for part 5.

Rows missing from the feature map get added there and to a block.

## The orchestrator

Thread It wakes when a worker reports. The owner turned the scheduled check off on 2026-12-24, so leave it off. Each time it starts without memory, so everything it needs to know is in blocks.md and the thread list. It builds nothing itself, and it is the only one that hands out blocks. Each time:

1. `STOP` exists: end. Otherwise run `git -C ~/jirst pull --ff-only` and reset your own worktree to `origin/main`. Change blocks.md only there.
2. **Watch.** For each block that is `busy` or in `review`, look up its thread. Still working, or waiting on a delegate, a command or its base: leave it. Stopped by a usage limit: leave it until the limit resets, then resume it. That doesn't count as a resume. Stopped before the block was `done`: send that thread `Continue your block, following docs/swarm.md.` If blocks.md shows it was already resumed twice, set the block to `todo` so a new thread takes it, or to `blocked` if that happened before. Note each resume in blocks.md.
3. **Settle.** A report that a block is in review: set it to `review`, and add the base it names. For each block that became `done`: for every thread that has it as base, once all blocks in that base are `done`, send `Your base is merged. Rebase as in step 6 of docs/swarm.md, then go on.` For each worker whose block is `done` and whose turn has ended: settle its thread if it's still open, then remove its worktree if everything in it is merged, its branch on `origin`, and the worktrees of its reviewers. Each holds 5 GB of build output. Then run `scripts/clean.sh`, every time you wake: it deletes the build output of reviews that are over and of copies in temporary folders. The owner asked for this on 2026-12-25, because the drive had grown by 100 GB. It also deletes old builds in the Windows folders, and ends with the free space on C:. Report that number, not the one of WSL's own disk.
4. **Queue.** `scripts/usage.sh` says for each Claude account how many blocks may be `busy` or in `review` on it. `providerInstanceId` in the thread list says which account a block is on. The owner allows both accounts. Keep it to eight blocks together, because they share this computer. If more are busy, let them finish. Blocks in `review` count too. While fewer are, take a `todo` block whose Needs are all `done` or in `review`. If there are several, take the one that most other blocks name in their Needs, and with equal numbers the first. The ones in `review` together are its base. If the thread list has no open thread for it yet, launch one: `t3_thread_launch`, title such as `B07 Plan part 5`, message `Build block B07, following docs/swarm.md as a worker thread.`, worktree from `origin/main` with `startFromOrigin: true`. With a base, add `Your base: origin/feat/block-b07, origin/feat/block-b08.` to the message. Give it `modelSelection` with the account that has the most room as `instanceId`, model `claude-opus-5-6` and effort `medium`, which the owner chose on 2026-12-25. Set the block to `busy` with the thread id and, if it has one, `base B07, B08`, commit `start: B07` and push to `main`.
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

The thread that finishes the last block of a part runs `scripts/win.sh test --workspace` and fixes what fails. Then it builds the release and copies it to `%USERPROFILE%\Jirst\jirst.exe`, so the owner can use it. It also measures the targets of that part's design in that build. If that file is in use, name it `jirst-new.exe`.
