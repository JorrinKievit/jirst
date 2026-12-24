# Jirst part 1: boards, work items and search

Status: approved on 2026-12-23. Terms are defined in [GLOSSARY.md](../../../GLOSSARY.md).

## Why

Jira is slow. Every board, filter and work item waits on the network. Jirst is a native desktop app that keeps a full copy of the site on your computer, so those actions don't wait.

The end goal is full feature parity with Jira, tracked in the [feature map](../../feature-map.md). Part 1 has to be good enough to use every day by itself.

It starts as a private repo and becomes open source under MIT, so other people on other Jira sites will use it too.

## Goals

- Open the last board, switch boards, filter, search and open a work item without waiting on Jira.
- Behave like Jira wherever we rebuild a feature: same layout, words and shortcuts. Colours, icons and logo are our own.
- Never lose an edit, and never pretend one was saved.

Targets, measured with 10,000 work items on a normal Windows laptop:

| Action | Target |
|---|---|
| Start the app and see the last board | under 1 second |
| Switch board, apply a filter, open a work item | under 100 ms |
| Search results after a keypress | under 50 ms |
| Drag a card | smooth at 60 frames per second |

## Not in part 1

- Creating work items, editing fields other than status and assignee, uploading files, changing links or child items, history: part 2.
- Backlog, sprint planning, creating or changing saved filters, and the all-work list: part 3.
- Reports, dashboards and notifications: part 4.
- Admin, automation and add-ons such as Tempo. These open in the browser.
- More than one site at a time.

## What would make it a failure

- A spinner on something that is already stored.
- A board that shows different cards than Jira does, without saying so.
- An edit that disappears.
- Getting someone's Jira suspended. See [ADR 0002](../../adr/0002-official-jira-apis-only.md).

## What you see

```
+------------+----------------------------------------------+--------------------+
| Starred    |  Bugs & Unplanned            [Search Ctrl+K] | ABC-114         x  |
|  Bugs      |  (o)(o)(o)  Epic v  Label v  Type v  Group v | Quote preview...   |
| Recent     |  [Only mine] [Recently updated]              | [In Review v]      |
| Spaces     +-----------+-----------+-----------+----------+ Assignee  (o) Name |
|  ABC       | TO DO 17  | IN PROG 7 | REVIEW 2  | READY 1  | Description        |
|   Board 1  | +-------+ | +-------+ | +-------+ |          |  ...               |
|   Board 2  | | card  | | | card  | | | card  | |          | Attachments        |
|            | +-------+ | +-------+ | +-------+ |          | Comments           |
|            | | card  | |           |           |          |  [Add a comment]   |
+------------+-----------+-----------+-----------+----------+--------------------+
| Synced 4 s ago                                                  1 edit pending |
+--------------------------------------------------------------------------------+
```

### Signing in

You enter the site address, your email and an API token. A link opens Atlassian's page for making one. Jirst checks the token, stores it in the system keychain and starts copying.

When a token expires, everything stored stays readable and pending edits wait. Jirst asks for a new token. Signing out deletes the local copy and the token, after a warning if edits are still pending.

### Boards

- Kanban and scrum boards of software spaces work, both company-managed and team-managed. Boards of other kinds of spaces are listed and open in the browser. Their work items are still in search and the work item panel.
- The sidebar lists starred boards, recent boards and all spaces with their boards. Stars and recents are Jirst's own.
- Columns, statuses and column limits come from Jira. A column over or under its limit changes colour.
- A card shows the summary, then work type, priority, assignee and key.
- Filters work as in Jira: assignee, epic or parent, label, work type, only mine, recently updated, and the board's custom filters.
- Swimlanes work as in Jira: queries (JQL), stories, assignees, epics, spaces, or none. Jira's API does not let us read a board's swimlane setting, so you choose it once per board in Jirst. The same goes for card colours, which can follow work type, priority, assignee or JQL.
- Finished work older than two weeks is hidden, and you can change that per board.
- Scrum boards show the active sprints. Planning sprints comes in part 3.

### Dragging

- While you drag, a column with several statuses splits into a section per status. Only statuses the workflow allows accept the card.
- A move that needs extra fields opens a form first. Cancelling puts the card back. If the form needs a kind of field Jirst can't show yet, it says which one and offers to open the browser.
- Jirst fetches the allowed moves for a board's cards when you open the board, and keeps them. If it doesn't know a card's moves yet, it asks Jira when you start dragging. Offline, that card stays where it is and Jirst says why.
- Dragging up or down changes the rank, on boards ordered by rank. Other boards keep their own order.

### Work item panel

- It opens next to the board, or full width.
- It shows every field that has a value, the full description, child items, links, attachments and comments.
- You can change status and assignee, and add, edit and delete your own comments. Comments support headings, bold, italic, code, lists, links and mentions.
- In service spaces a comment can be visible to a customer. There, commenting opens the browser until Jirst can show that choice.
- Images load when the panel opens. Files open when you click them.
- Content Jirst can't show yet gets a visible placeholder with an "open in browser" link. Nothing is dropped silently.

### Search and keyboard

- `Ctrl+K` opens the command palette: work items, boards, spaces, saved filters and actions on the current work item. It searches keys, summaries, descriptions and comments. Picking a saved filter lists its results in the palette.
- Pasting a Jira link or a key opens that work item.
- Shortcuts match Jira's: `J`/`K` down and up, `N`/`P` next and previous column, `O` open, `A` assign, `I` assign to me, `M` comment, `?` all shortcuts. On a Mac, `Ctrl` is `Cmd`.

## How it works

Two Rust crates:

- `jirst-core` holds everything without a screen: Jira API, local copy, sync, JQL and pending edits. It never depends on GPUI.
- `jirst` is the GPUI app, built with GPUI Kit components.

The screen only reads the local copy. Sync and edits change the local copy, and the screen follows.

### Local copy

- An encrypted SQLite file per site and account. The key sits in the system keychain. If there is no keychain, Jirst says so and doesn't store anything.
- It holds all work items you can see in every space, with descriptions and comments, plus boards, saved filters, statuses, fields and people.
- The allowed moves of cards on boards you have opened.
- Attachments are fetched when needed, and kept up to 200 MB.
- Fields that JQL needs are also kept in memory.

### Sync

1. First run: boards and settings, then work items from newest change to oldest. Each part is usable as soon as it is in.
2. After that, it asks Jira every 15 seconds what changed, or every 60 seconds when the window is in the background. It asks for a slightly longer period than needed, so nothing falls between two checks.
3. Every 10 minutes it fetches the list of all work item ids and removes the ones that are gone or no longer visible to you.
4. Opening a board refreshes its settings and rank order in the background.

A first run that is interrupted continues where it stopped.

Part 1 is built for sites up to 50,000 work items. On a larger site, Jirst asks which spaces to copy when you sign in. Search and JQL then cover only those spaces, and the app says so.

If Jira says to slow down, Jirst waits as long as Jira asks. A sign-in error never deletes stored data.

### JQL

Jirst reads JQL itself and supports `=`, `!=`, `<`, `>`, `<=`, `>=`, `in`, `not in`, `is`, `is not`, `AND`, `OR`, `NOT`, `ORDER BY`, custom fields by name, relative dates, and these functions: `currentUser`, `now`, `startOf...` and `endOf...`, `openSprints`, `closedSprints`, `futureSprints`, `releasedVersions`, `unreleasedVersions`, `standardWorkTypes`, `subtaskWorkTypes`. Old names such as `project` and `issuetype` work next to `space` and `worktype`.

Anything else goes to Jira as a whole query. That includes `WAS`, `CHANGED` and text search with `~`, because Jira splits and matches words in its own way. The board then shows that Jira answered it and when. Offline, it shows the last answer.

### Edits

1. An edit is saved as a pending edit first, then shown.
2. Before sending, Jirst checks the field's current value in Jira.
3. If someone else changed it, you see both values and choose. Two edits to different fields never conflict.
4. If Jira refuses, the change is undone and you see Jira's reason. Text you wrote is kept so you can copy or resend it.
5. If the connection drops halfway, Jirst checks whether the edit arrived before sending it again, so a comment is never posted twice.

Between steps 2 and 4 someone could still change the same field. That gap is well under a second when online, and we accept it.

## Privacy and safety

- Jirst talks only to the site you signed in to and Atlassian's servers. It collects no usage data.
- Tokens and Jira content never go into logs.
- The repo holds no real Jira data. Tests and screenshots use made-up data.

## Testing

- `jirst-core` has tests for JQL, sync and edits against a small fake Jira, including dropped connections and conflicts.
- A separate check runs our JQL and Jira's `jql/match` on the same work items. The two must agree on every query that Jirst answers itself. The check only reads, so it can run on a work site.
- Screen tests run in GPUI's headless windows.
- Anything that changes data is tried on a free Jira site with made-up data, never on a work site. That site has to exist before work on dragging and comments starts.
- Each target in the table above has a benchmark on 10,000 generated work items.
- Before part 1 is done, it runs on Windows, outside WSL. Mac and Linux builds must compile.

## Approaches

| | Good | Bad |
|---|---|---|
| **A. Full local copy, JQL runs locally** (chosen) | Everything is instant and works offline | We write a JQL engine |
| B. Full local copy, Jira answers JQL | Less code, always matches Jira | Filters wait on the network, and moved cards can jump back |
| C. Store only what was opened | Smallest build | First opens stay slow, search misses things |

A was chosen because B and C keep some of the waiting. More in [ADR 0003](../../adr/0003-run-jql-locally.md).

## Decided

- GPUI, not Rune ([ADR 0001](../../adr/0001-gpui-for-the-ui.md)). All code is our own; Rusty Jira is inspiration only.
- Official Jira APIs only ([ADR 0002](../../adr/0002-official-jira-apis-only.md)).
- Users sign in with their own API token. "Log in with Atlassian" needs a secret that open source can't hide.
- Windows is where we test. The code must also build on Mac and Linux.

## Left to the builder

- Module layout inside the two crates, database tables and library choices.
- How to build the Windows app from WSL. Prove this first with an empty window, because everything else depends on it.
- Exact spacing, colours and icons, in light and dark.
- Whether changing rank or sprint counts as an update in Jira. If it doesn't, step 4 of sync covers rank and needs to cover sprints too.
