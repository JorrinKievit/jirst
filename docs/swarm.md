# The swarm

Agents build this without the owner. An **orchestrator** thread hands out **blocks** from its queue, and each **worker** thread builds one. On 2026-12-24 the owner asked to be asked as little as possible, so launching worker threads, merging to `main` and approving designs need no permission.

If `STOP` in the main checkout exists, stop here: that is the owner's brake.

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

| Queue | Blocks |
|---|---|
| [blocks.md](blocks.md) | B, for Jira |
| [confluence-blocks.md](confluence-blocks.md) | C, for Confluence |

Each looks after its own queue. Together they have at most five blocks `busy` or in `review`, because they share this computer and two accounts. The owner chose five on 2026-12-27: with eight, checks were slow and finished blocks waited hours to land.

What each queue works towards: every row of the [feature map](feature-map.md) outside "Browser" is `done`.

## Here

- **Models:** workers and reviewers run on `claude-opus-5-6` with effort `medium`, on one of the two accounts. The owner chose this on 2026-12-25.
- **Skills a block needs:** `jirst-checks` for every block with code, `jirst-screens` for anything on screen, `jirst-windows-app` to try it, `atlassian-api` for anything that talks to Atlassian or changes sync.
- **Tests of what you change:** `scripts/cargo.sh test -p jirst-core --lib -- edits` or `-p jirst -- timeline::`. A filter matches anywhere in a name: `board::` also runs the slow `wallboard::`, so add `--skip wallboard --skip create_board`. The full check is `scripts/check.sh`, and only `scripts/swarm/land.sh` runs it.
- **On Windows** run only tests of what works differently there: the password store, file paths, opening files or links, the clipboard, the window itself. A block with a screen is also tried in the app there. A release build is only for the end of a part.
- **Cleaning up a block:** `cargo clean`, and `scripts/app.sh clean b07` if you ran the app.
- **Designs and plans** are in `docs/superpowers/specs` and `docs/superpowers/plans`.
- **A row of the feature map is `done`** when it works in the Windows app against the test site. What the test site can't show (`atlassian-api` lists it) is `done` with tests against the fake Jira, and the note of the block says so.

## Limits

- **Jira and Confluence:** only the test site, only through `scripts/test-jira.sh` or Jirst itself signed in there. The owner's work site is for the owner. Make your own test data, label it with your block id, and change or delete only what carries your label. Don't invite anyone.
- **The test login** is in `~/.config/jirst`. It stays out of the repo, logs, screenshots, task texts and command lines.
- **Accounts and publishing:** the repo is open source, so nothing about the owner, their work or their computer goes in, and no paid material. Only the owner publishes a release. No paid services, no posts anywhere.
- **The computer:** stay in your worktree, `%USERPROFILE%\jirst-build` and `%USERPROFILE%\Jirst`. New system software is for the owner. The owner is using this computer: open test windows without taking focus and close them.
- **What's new:** a change that people notice adds a line under "Next" in `WHATS_NEW.md`, in the same commit, in words for people who use Jirst.
- **A release** is `scripts/release.sh 0.3.0`, and everyone with Jirst gets it. Only when the owner asks. The workflow `Release` builds, tries the update on each system and publishes. Started by hand it publishes nothing.
- **Mac tests** run on GitHub twice a week, in a rehearsal of a release, and for each release.

## End of a part

The thread that finishes the last block of a part, or the last open block of a queue, runs `scripts/win.sh test --workspace` and fixes what fails. Then it builds the release and copies it to `%USERPROFILE%\Jirst\jirst.exe`, so the owner can use it. If that file is in use, name it `jirst-new.exe`. It measures the targets of that part's design in that build, on a quiet computer.
