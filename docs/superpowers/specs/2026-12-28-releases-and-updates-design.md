# Releases, updates and What's new

Status: approved by the owner on 2026-12-28, with releases by tag.

## Why

Jirst has no release that someone can download. The owner wants a build for Mac, updates that go in by themselves, and a good-looking page with what changed, as Argus, Kiri and Arke have.

## Decided by the owner on 2026-12-28

- Jirst becomes open source, so releases are in this repo.
- Builds for Mac with an Apple chip, Windows and Linux. No Intel Mac.
- No paid signing, for Mac or Windows.
- A release comes from a tag, as with Arke. Nothing is done by hand after that.

## Not included

Beta versions, an own website, package managers, updates of a part of a file, and going back to an older version.

An update that loses a draft or an unsent edit, or that installs something that isn't ours, is a failure even if everything else works.

## Approaches

1. **A small updater of our own (chosen).** Each system has a file that it can replace whole. Jirst already has HTTP and SHA-256, so only a check of the signature is new.
2. **Sparkle.** Good on a Mac, and only there. Windows and Linux would need something else next to it.
3. **Only a message with a link to the download.** Little work, but not what the owner asked for.

## A release

`scripts/release.sh 0.2.0` puts the version in `Cargo.toml`, gives the part "Next" of `WHATS_NEW.md` that version and today's date, commits, and pushes the commit with the tag `v0.2.0`. The tag starts the workflow `Release`, which

1. stops when the tag, `Cargo.toml` and `WHATS_NEW.md` don't have the same version, or the commit isn't on `main`;
2. runs all tests on the three systems, and builds the files below next to them;
3. when all of that passed, writes `latest.json` with the version, the date, the text of What's new, and the name, size and SHA-256 of each file, and signs it;
4. publishes the release, with all files at once. It waits for the three builds. The tests and the try-out of an update run next to it and only tell.

Whoever changes something that people notice adds a line under "Next" in the same commit, so a release needs no writing. Agents only make a tag when the owner asks for a release.

| System | File | Update |
|---|---|---|
| Mac, Apple chip | `Jirst.dmg` for the first time, a zip of `Jirst.app` for updates | the new app takes the place of the old one |
| Windows | an installer for one user, without administrator rights | the same installer, without questions |
| Linux, x86-64 | one AppImage | the new file takes the place of the old one |

The key that signs is a secret of the GitHub environment `release`, which only `main` and version tags can use, and only jobs that sign or try an update get it. No workflow with secrets runs for pull requests. The owner keeps a copy of the key: without it, installed copies can never be updated again.

## An update

- Only a build made by the workflow looks for updates by itself and installs them. A build of a developer only looks when someone presses "Check for updates", and then links to the new version.
- It looks at the start and then every six hours at `releases/latest/download/latest.json`. That needs no login and sends nothing about the user.
- Jirst checks the signature of `latest.json` with the key that is built in, that the version is newer than its own, and then the SHA-256 of the download. If one is wrong, it deletes the file and keeps running as it was.
- It downloads in the background. Then the sidebar says "Restart to update", with What's new behind it. No dialog opens by itself.
- It goes in at the next start, before Jirst opens the local copy. **Restart now** does that at once. That way it doesn't matter how someone quit, and nothing is half saved. An update that didn't go in is tried once, and then only when asked.
- Settings get one switch, "Update automatically". Off: Jirst says that there is an update, and downloads it when asked.
- When Jirst can't write where it is installed, it says so and links to the download.

## Drafts and edits

1. **Restart now** first saves what someone is typing and stops sync, with what already closes a session, and waits until a request that is on its way has its answer. If the local copy can't be written, Jirst says so and doesn't restart. Quitting saves as it always did.
2. The update goes in while Jirst holds its lock on the folder and has nothing in it open. The local copy is never part of it.
3. The old program stays until the new one is in place, and comes back when that fails.
4. A new version can change the layout of the local copy, and the old one can't open it after that. Before the first change Jirst makes a copy, and keeps the last one.

## What's new

`WHATS_NEW.md` is the one source, written for people who use Jirst: a version, a date, then New, Better and Fixed. What matters most has a title and becomes a card. Pictures can come later. It is built into the app and becomes the text of the GitHub release.

- The page shows the newest version open and older ones folded.
- It opens by itself once after an update with highlights. After a small one there is only a short message.
- It is also in the menu of the profile and in the command palette.

"What's new" goes into the glossary. Changelog is Jira's word for history, and Releases is a screen of Jira.

## Without paid signing

- **Mac:** the first time, macOS blocks Jirst until someone allows it in System Settings, Privacy & Security. The login is in the keychain, and macOS probably asks for the password of the Mac again after each update. This has to be tried on a real Mac.
- **Windows:** the first installer can give a SmartScreen warning.

The README explains both with pictures.

## Tests

With a fake server: a wrong signature, a changed file, an older version, a download that stops halfway, a full disk, no connection, and quitting during a download. Then an update with a draft, an unsent edit and a request under way: all three are still there afterwards. On Windows and Linux with two real builds. The workflow has the real files update themselves on all three systems, with `packaging/try_update.py`. How it looks there needs someone with a Mac.

## Order

1. The workflow, and tests on a Mac until they pass.
2. The updater, with its tests.
3. What's new, in the app and in the release.
4. The first release, 0.2.0, when the owner says so.
