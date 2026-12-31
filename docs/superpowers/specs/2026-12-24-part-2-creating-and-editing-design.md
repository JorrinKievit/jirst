# Jirst part 2: creating and editing

Status: planned in block B04. Terms are defined in [GLOSSARY.md](../../../GLOSSARY.md). The [part 1 design](2026-12-23-part-1-boards-design.md) holds here too, including its targets and what would make it a failure.

## Why

After part 1 you can read everything, move cards, assign and comment. Everything else still means opening Jira. Part 2 adds the rest of what people do to a work item: create it, fill in its fields, attach, link, log time, move and delete.

## Goals

- Everything you can do to a work item in Jira can be done in Jirst, as far as Jira's documented API allows.
- A change shows at once and never waits on Jira. That includes a new work item.
- What you didn't touch stays exactly as it was, also in a description with things Jirst can't edit.

| Action | Target |
|---|---|
| Open the create dialog, or a field to edit it | under 100 ms |
| A keypress in the editor, in a description of 30,000 characters | under 16 ms |
| Change a field of 100 work items at once, until it shows on the board | under 200 ms |

## Not in part 2

- Splitting a work item, which Jira only does from the backlog (F133, part 3).
- Everything from Rovo: suggested values, suggested child items, possible duplicates, summaries (F124).
- Editing together with others at the same time (F067).

## What you see

```
+-----------------------------------------------------------------+
| ABC-90 / ABC-114   [In Review v]   (eye 3) (lock) (share) (...) x |
| Quote preview shows the wrong total                             |
| [+ Attachment] [+ Child item] [+ Link] [+ Web link]             |
| Description                        | Details                    |
|  B I S </> | H v | list v | + v    |  Assignee    (o) Kim       |
|  The preview adds VAT twice...     |  Priority    High          |
|                    [Save] [Cancel] |  Labels      quotes, money |
| Attachments (3)              (...) |  Sprint      Sprint 12     |
| Child items   2 of 5 done    (...) |  Due date    None          |
| Linked work items                  |  Show 6 more fields        |
| Activity  [All] [Comments] [History] [Work log]                 |
+-----------------------------------------------------------------+
```

### Editing fields

- Click a field to edit it. Enter, Tab or a click elsewhere saves it, Escape puts the old value back. There is no edit mode for the whole work item, as in Jira.
- Which fields you can edit, and what you can choose, comes from Jira. Jirst keeps it per space and work type, so it also works offline.
- Fields Jirst can edit: text, long text, number, date, date with time, choice, several choices, a choice within a choice, person, people, group, labels, versions, components, sprint, parent, priority, team, original and remaining estimate, estimate, security level and classification.
- A field of another kind shows its value, with "Edit in browser".
- Labels, components, versions and other lists send what you added and removed. When someone else adds a label at the same time, both stay.
- Empty fields are under "Show more fields". You can pin a field so it always shows, and put the pinned ones in your own order, per space and work type. Only you see that, as in Jira. Which fields show, and their order, comes from the layout an admin made in Jira ([ADR 0006](../../adr/0006-a-call-from-the-graphql-schema.md)). Until Jirst has that, it shows every field with a value, in an order of its own.

### Rich text editor

- One editor for the description, comments, long text fields, work log and the create dialog. You see the result while typing, as in Jira.
- Typing Markdown converts: `**bold**`, `## `, `- `, `1. `, `[] `, `> `, three backticks, `---`. Pasted Markdown converts too, and Ctrl+Shift+V pastes it as plain text.
- `/` opens a list of everything you can insert: headings, lists, action items, table, code block, quote, panel, expand, divider, date, status, picture, emoji, mention and decision. `@` mentions, `:` finds an emoji.
- All shortcuts from Jira's help page work.
- Something the editor doesn't know, such as an add-on's macro, is a grey block with its name. You can move or delete it, and it's saved as it was.
- Pictures can be pasted or dropped into the text.

### Creating

- "Create" in the header, `C`, and the command palette open the same dialog. It starts with the space you are looking at and the work type you used there last.
- The dialog shows summary, description, the required fields, and the fields you chose with "Configure fields". "All fields" shows the rest.
- A click outside puts it away in a bar at the bottom right with everything in it. It's still there after a restart.
- "Create another" keeps the dialog open with the same space, work type and fields, and an empty summary.
- On a board, "+ Create" at the bottom of a column, or between two cards, asks only for a summary and a work type. The new card is in that column at that place. When the work type has more required fields, the dialog opens with what you typed.
- A new work item is on the board, in search and in lists at once. Until Jira has it, it says "New" where the key will be. Offline that lasts until there is a connection. A refused one stays on the board with a mark until you change or discard it.
- A work item that Jira doesn't have yet can be opened, changed and discarded. If Jira refuses it, you get the dialog back with everything filled in and Jira's reason.

### The rest of a work item

- **Attachments:** drop files on the panel, choose them, or paste a picture. Delete, download one or all. List or grid, and a filter by type.
- **Links:** choose the relation, search, done. Or create the linked work item right there. Web links have an address and a name.
- **Child items:** add one by typing its summary. Status, priority and assignee are changed in the list itself. Choose and sort the columns, per space and work type.
- **Parent:** click it at the top to choose another one or none.
- **Activity:** All, Comments, History and Work log, newest or oldest first.
- **Log time:** time spent, time left, when, and a description. Entries can be changed and deleted.
- **Reply** writes a comment that starts with a mention of the person. Jira's API can't put it in the thread, and Jirst says so, with "Reply in browser" next to it.
- **Watch** with `W`, and see and change who else watches. **Vote**. **Share** by email with people on the site.
- **Development:** how many branches, commits and pull requests there are and their state, as far as the work item itself holds it. Details open in the browser. "Copy git command" makes a branch name with the key.
- **Clone, move, change work type, archive and delete** are under "...". Deleting asks you to type "Delete", as Jira does, because nobody can undo it.

### On the board

- Cards show up to three extra fields, the estimate, days in the column, linked work items, a cover and a flag. You choose this per board under "View settings". Only you see it.
- A flagged card is yellow, with a flag icon. Adding or removing a flag can take a comment along.
- Ctrl+click and Shift+click select several cards. Drag them together, or right-click for "Change status", "Edit fields", "Watch", "Move", "Archive" and "Delete".
- Profile pictures replace the initials, for people who uploaded one at Atlassian.

### Personal settings

- From Jira: watch what you create or comment on, and get email about your own changes.
- From Jirst: light, dark or the same as the system, and keyboard shortcuts on or off.
- Language, time zone and email notifications have a link to Jira, because its API doesn't take them with this kind of sign-in.

## How it works

- Every change is a pending edit, as in part 1, with the same rules for conflicts, lost connections and restarts. Part 2 adds kinds of edits and chains: an edit can wait for others, so a clone can be created, linked and get its attachments, in that order.
- A new work item gets a temporary id in the local copy. When Jira has made it, the real one takes its place everywhere in one transaction. Jira always makes it in the first status of its workflow, and when you chose another column, a move follows.
- Each new work item and work log entry carries a hidden property with Jirst's own id for it. After a lost connection Jirst looks for that id before sending again, so nothing is made twice.
- Several work items at once are ordinary pending edits, one per work item. Each has its own conflict, reason and "Try again". Moving is the exception: Jira's API only has it as a task that runs on its side.
- Files you attach are copied into Jirst's encrypted files until Jira has them, so the original may change or disappear.
- The editor keeps the original JSON of everything it doesn't change.
- Jira accepts a picture in a text only when that work item has the file. So a text waits for its pictures, a new work item gets them a moment after it is made, and a clone brings the files of its texts along.
- Deleting a work item deletes the sub-tasks that the question named. If there is another one by the time Jira can be reached, Jirst asks again.
- A work item that is being moved can be read but not changed until the move is through.

## Privacy and safety

- Profile pictures come only from the site and from `atl-paas.net`, where Atlassian keeps them. Many addresses go through Gravatar, which would tell another company who you work with. Those people keep their initials.
- Jirst doesn't fetch titles or pictures of web links from other sites.
- An internal note in a service space is never sent through a request that could make it visible to a customer. The core refuses every comment on a request that isn't marked as a reply to the customer, so no screen can do it by mistake. A clone leaves notes out.
- Files are uploaded only after you choose, drop or paste them.

## What the API can't do

These were `Check` in the feature map. Settled on 2026-12-24 with Atlassian's published API descriptions and the test site.

| Row | Finding | So |
|---|---|---|
| F026 Card covers | No documented way to read or set one | Your own cover, only for you |
| F037 Comments in service spaces | A comment through Jira's own API is visible to the customer. The service API makes internal notes, as plain text | Both work, notes without formatting |
| F059 Classification | The levels are documented. How a work item holds its value isn't, and the test site has none | Editable when Jira lists a field for it on the work item, otherwise "Edit in browser" |
| F062 Development | A field on the work item holds counts and states. Its shape isn't documented, and the test site has no example. The list behind the counts has no documented API | Counts here when Jirst can read them, everything else in the browser |
| F063 Smart links and Confluence | Confluence has its own documented API, with the same token. Titles of other sites don't | Titles for this site and its Confluence. Other links show their address |
| F129 Replies | The test site accepted a `parentId`, but no documentation has it, and [ADR 0002](../../adr/0002-official-jira-apis-only.md) says documented only | A comment that mentions the person, or the browser |
| F130 Reactions | No documented API. Atlassian has an open request for one (JRACLOUD-78153) | Browser |

Also without an API: renaming an attachment (F134) and the list of archived work items (F137). Both open in the browser.

## Testing

- As in part 1. Spaces BFOA (company-managed, scrum) and BFOB (team-managed, kanban) on the test site belong to part 2.
- The test site is on Jira's Free plan. It can't show security levels, classification or development information. These are built from what is documented and tested against the fake Jira, and stay hidden where a site doesn't have them. It has a service space and Confluence since 2026-12-25.

## Decided

- **A real editor, not a Markdown field.** Jira's is one, and descriptions have tables and pictures that Markdown can't hold. GPUI Kit has a public part for this, `text::editor_host`: we give it blocks, it draws them and says where each letter is.
- **Several work items go one by one, not through Jira's bulk API.** That API leaves out transitions with a form and gives no result per field. Sending 100 takes about two minutes, but they show at once and each can be undone. The price is an email per work item to people who watch it. Jira combines those within ten minutes.
- **Durations are sent in seconds or minutes.** On the test site, `1.5h` was saved as 15 hours, because the account's language uses a comma. Jirst reads both and shows what it understood before you save.
- **What counts as documented.** Jirst only calls addresses, and only sends fields, that Atlassian documents. It may read more in an answer to such a call, as long as it does without when that changes. The media id of a picture is such a case: the call and its redirect are documented, how the address in it is built isn't. Jirst reads the id, never follows the address, and shows a normal attachment when it doesn't know the form. Development information is another. A reply's `parentId` would have to be sent, so that stays out. This fits [ADR 0002](../../adr/0002-official-jira-apis-only.md), so there is no new one.
- **One name differs from the documentation:** the setting for emails about your own changes. The documentation has `user.notifiy.own.changes`, which gives 404. `user.notify.own.changes` works, so we take the first for a typing error.
- **Creating works offline.** Otherwise it would be the one change that waits on the network.
