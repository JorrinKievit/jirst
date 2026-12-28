# The swarm

Agents build this without the owner. An **orchestrator** thread hands out **blocks** from its queue, and each **worker** thread builds one. On 2026-12-24 the owner asked to be asked as little as possible, so launching worker threads, merging to `main` and approving designs need no permission.

If `~/jirst/STOP` exists, stop here: that is the owner's brake.

## Your role

Read the skill of your role and follow it. The skills are in `.agents/skills`, also reachable as `.claude/skills`.

| You were asked to | Skill |
|---|---|
| Act as the orchestrator | `swarm-orchestrate` |
| Build a block | `swarm-build` |
| Build a block that designs, plans or splits work | `swarm-plan`, for the steps around it `swarm-build` |
| Build a block that is a final check | `swarm-final-check`, for the steps around it `swarm-build` |
| Review a block, a plan or fixes | `swarm-review` |

They say how a swarm works in any project. This page has what is only true here.

## Orchestrators

| Queue | Blocks | Thread |
|---|---|---|
| [blocks.md](blocks.md) | B, for Jira |  |
| [confluence-blocks.md](confluence-blocks.md) | C, for Confluence |  |

Each looks after its own queue. Together they have at most five blocks (seven in fast mode, below) `busy` or in `review`, because they share this computer and two accounts. The owner chose five on 2026-12-27: with eight, checks were slow and finished blocks waited hours to land.

What each queue works towards: every row of the [feature map](feature-map.md) outside "Browser" is `done`.

## Here

- **Models:** workers and reviewers run on `claude-opus-5-6` with effort `medium`, on one of the two accounts. The owner chose this on 2026-12-25.
- **Skills a block needs:** `jirst-checks` for every block with code, `jirst-screens` for anything on screen, `jirst-windows-app` to try it, `atlassian-api` for anything that talks to Atlassian or changes sync.
- **Tests of what you change:** `scripts/cargo.sh test -p jirst-core --lib -- edits` or `-p jirst -- timeline::`. A filter matches anywhere in a name: `board::` also runs the slow `wallboard::`, so add `--skip wallboard --skip create_board`. The full check is `scripts/check.sh`, and only `scripts/swarm/land.sh` runs it.
- **On Windows** run only tests of what works differently there: the password store, file paths, opening files or links, the clipboard, the window itself. A block with a screen is also tried in the app there. A release build is only for the end of a part.
- **Cleaning up a block:** `cargo clean`, and `scripts/app.sh clean b07` if you ran the app.
- **Designs and plans** are in `docs/superpowers/specs` and `docs/superpowers/plans`.
- **A row of the feature map is `done`** when it works in the Windows app against the test site. What the test site can't show (`atlassian-api` lists it) is `done` with tests against the fake Jira, and the note of the block says so.

## Fast mode, until C59 is done

The owner wants Confluence finished before 09:00 on 2026-12-28 and chose this for it at 00:10. These rules go before the skills, and C59 does what they postpone.

- **Seven blocks** are open at most, instead of five.
- **Landing** checks formatting and clippy. After every fourth block all tests run, when it is on `main` and others can land already (`~/.cache/jirst/fast` counts). If those fail, that thread fixes it, also when another block broke it, and lands the fix. Never say that the full check passed when `check.sh` said that the tests were not run.
- **Workers** write tests but don't run them. Run `scripts/quiet.sh clippy --workspace --all-targets -- -D warnings` once before the offer and once after the fixes: it also compiles the tests. The one exception is code in `crates/core` that stores or sends someone's edits: run only its own tests, with `-p jirst-core --lib` and a narrow filter. Never run tests of `-p jirst`, also not after a fix: clippy compiles them and the landing runs them. In your report, say which tests you didn't run.
- **Not now:** trying the app on Windows, screenshots, the design review and measuring speed. Write what someone should try in `docs/later/<block>.md`, a few lines: what to do and what should happen. A row may be `done` with tests only, if that file names it.
- **Reviews:** one code review. A second one only after a fix for lost or wrong data.
- **Limits:** the owner wants both accounts used (2026-12-28), whatever number `usage.sh` allows. New blocks go on `claudeAgent_work2` first, at most two open there, until it is at 96% of its week or 85% of its five hours. The rest go on `claudeAgent`, until that is at 60% of its week or 85% of its five hours. When neither has room, the orchestrator starts nothing new and tells the owner.
- **Order:** C47, C46, C45, C57 and C56 start last.
- **C59** does one pass: first `scripts/check.sh full`, then the files in `docs/later`, then its own list. It fixes what loses data, crashes or blocks a feature, and lists the rest for the owner. It removes `~/.cache/jirst/fast` and `fast-due`, puts `ROOM` back to 5 and deletes this section and `docs/later`. The release build for the owner is made from code that passed all tests.

## Limits

- **Jira and Confluence:** only the test site, only through `scripts/test-jira.sh` or Jirst itself signed in there. The owner's work site is for the owner. Make your own test data, label it with your block id, and change or delete only what carries your label. Don't invite anyone.
- **The test login** is in `~/.config/jirst`. It stays out of the repo, logs, screenshots, task texts and command lines.
- **Accounts and publishing:** the GitHub repo stays private. No releases, no paid services, no posts anywhere.
- **The computer:** stay in your worktree, `%USERPROFILE%\jirst-build` and `%USERPROFILE%\Jirst`. New system software is for the owner. The owner is using this computer: open test windows without taking focus and close them.
- **Mac builds** run on GitHub once a week, because they use up free minutes ten times as fast.

## End of a part

The thread that finishes the last block of a part, or the last open block of a queue, runs `scripts/win.sh test --workspace` and fixes what fails. Then it builds the release and copies it to `%USERPROFILE%\Jirst\jirst.exe`, so the owner can use it. If that file is in use, name it `jirst-new.exe`. It measures the targets of that part's design in that build, on a quiet computer.
