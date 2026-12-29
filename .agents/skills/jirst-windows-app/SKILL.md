---
name: jirst-windows-app
description: Use when running, trying, clicking through, screenshotting or measuring the Jirst app on Windows from WSL, when its driver gives errors or no answer, or when building or testing on Windows.
---

# The Windows app

`scripts/app.sh` opens the app without taking the focus and keeps it open while you send commands. Its own top lines list everything it does.

```bash
scripts/app.sh build b230            # in the background; copies the program, so no build folder stays busy
scripts/app.sh start b230
scripts/app.sh login b230            # the test site. Once: the data stays
scripts/app.sh do b230 <<'END'
key ctrl-k
type BSVA board
key enter
wait 1500
ls button tab
both board
END
scripts/app.sh stop b230             # always, when you're done
```

A second name such as `b230/made` has its own data. `app.sh made b230/made` fills it with 10,000 made-up work items in about two minutes, to try long lists and speed without a site. `build` it too. `start b230 gallery` opens the page with every component.

Look at a picture with Read, in light and dark. First try `ls` or `find`: it says what is there, with the middle of each thing, and costs less.

## Commands

| Command | Notes |
|---|---|
| `ls button tab`, `find id:board-title` | What is in view: role, id, label, value, place |
| `click id:sign-in`, `click label:"BFIA board" nth=0`, `click role:button label:Save`, `click 700 290` | then `right`, `count=2`, `mods=ctrl,shift` |
| `move id:card-AB-1` | hover |
| `key ctrl-a backspace` | several per line |
| `type some text` | the rest of the line. `type "\"blue door\""` for quotes, `type " x"` for a space at the start |
| `scroll id:panel 0 -650` | negative goes down |
| `drag id:row-1 to id:row-3 duration=400` | or `down 893 350`, `move ..`, `shot half`, `up ..` to stop halfway |
| `resize 720 700`, `appearance dark` | |
| `wait 500` | milliseconds, after everything that asks Jira or moves |
| `shot name`, `both name` | pictures, `both` in light and dark |

Selectors: `id:` is the last part of the path, `label:` the whole name exactly, with quotes if it has a space. Add `role:`, `within=<id>` or `nth=0`, counted from zero.

A Jirst that you build is "Jirst Dev": its own data folder, its own place in the keychain and its own name in Windows. Only the workflow `Release` makes one that shares those with the installed Jirst.

## When it goes wrong

| What you see | Cause |
|---|---|
| `no element matches` | Not loaded yet, scrolled out of a long list, or another name. The error lists what is in view. Open a board through Ctrl+K: the sidebar only has the rows in view |
| `N elements match` | Sidebar and page share a name: `within=` or `nth=0` |
| "Nothing happens" | Often a picture that was taken too early. `wait`, then look again |
| No answers at all | A program without `--features driver`. A release build needs `--features driver,gpui-kit/driver-in-release` |
| A copy can't be opened at its next start | All copies of one account share a key in the Windows keychain. Another block signed out, copied again or made the made-up site. It isn't a migration bug: make the copy again |
| A small window with a message | A second app on the same data |
| It still runs after you killed the WSL side | It would. Use `app.sh stop`. End only a program whose path has your block: the owner runs `jirst.exe` too |

The driver can't try keyboard layouts, input methods or files dropped from Explorer. It draws the whole window for every command, so speed measured with it is a worst case. Without a connection: start with `HTTPS_PROXY=http://127.0.0.1:9` in the environment.

## Building and testing there

`scripts/win.sh <cargo arguments>`, in one of three folders.

- A folder without the dependencies compiles OpenSSL for 10 to 15 minutes, and `-q` says nothing. It isn't hanging.
- It copies the source once, when it starts. Leave the files alone until `Compiling jirst`.
- Its arguments go through `cmd.exe`: no spaces or quotes in them.
- A running program can't be overwritten, and an open file can't be deleted. Tests close the window and the store before they delete a folder.
- The main thread of a test has 1 MB of stack. Recursion over what Jira sends needs a limit.
