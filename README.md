# Jirst

Jira and Confluence but in Rust, so hopefully faster.

A desktop app for Jira Cloud and Confluence Cloud. It keeps a copy of your work on your computer, so boards open at once and your edits also work without a connection. It isn't made or supported by Atlassian. Jira and Confluence are their trademarks.

> [!WARNING]
> **AI agents wrote all of this code, and no person has reviewed or verified it.** There are automated tests, and other agents reviewed it, but expect bugs.
>
> Jirst changes real work items and pages, with your account and your permissions. Try it on a site where a mistake does no harm, and don't rely on it for anything important. It comes without any warranty, see the [license](LICENSE).

## What it does

- **Jira:** boards, backlogs, sprints, lists, timelines, releases, reports, dashboards and plans.
- **Confluence:** read, write and publish pages, live docs and blog posts, with comments and tasks.
- **Offline:** reads from the copy on your computer. Edits wait until there is a connection.
- **Keyboard:** Ctrl+K, or Cmd+K on a Mac, finds any work item, page, board or action.

You sign in with an [API token](https://id.atlassian.com/manage-profile/security/api-tokens) of your Atlassian account. The token is in the password store of your computer, and the copy of your work is encrypted. Jirst talks to Atlassian, and to GitHub to look for updates.

## Install

| | |
|---|---|
| Mac with an Apple chip | [Jirst-mac-arm64.dmg](https://github.com/JorrinKievit/jirst/releases/latest/download/Jirst-mac-arm64.dmg) |
| Windows 10 and 11 | [Jirst-windows-x64-setup.exe](https://github.com/JorrinKievit/jirst/releases/latest/download/Jirst-windows-x64-setup.exe) |
| Linux, x86-64 | [Jirst-linux-x64.AppImage](https://github.com/JorrinKievit/jirst/releases/latest/download/Jirst-linux-x64.AppImage) |

Jirst has no paid certificate, so your computer warns you the first time:

- **Mac:** drag Jirst to Applications and open it. When macOS says it can't check it, go to System Settings, Privacy & Security, and choose Open Anyway. After an update macOS can ask for the password of your Mac, because Jirst keeps your login in the keychain.
- **Windows:** in "Windows protected your PC", choose More info and then Run anyway.
- **Linux:** make the file executable with `chmod +x Jirst-linux-x64.AppImage` and run it.

After that Jirst updates itself. It only installs what is signed with its own key, and you can turn it off in Personal settings.

## Build

`cargo run -p jirst`, with the version of Rust in `rust-toolchain.toml`. What a fresh Ubuntu needs is in `packaging/linux-needs.sh`.

[WHATS_NEW.md](WHATS_NEW.md) has what changed, and [CLAUDE.md](CLAUDE.md) is where to start in the code.

## License

[MIT](LICENSE)
