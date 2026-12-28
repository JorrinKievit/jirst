# Jirst parts 6, 7 and 8: Confluence

Status: planned in block C01. Terms are in [GLOSSARY.md](../../../GLOSSARY.md). What Confluence's API really does is in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md), measured on 2026-12-26. The [design of part 1](2026-12-23-part-1-boards-design.md) holds here too, including its privacy and what would make it a failure.

## Why

People who work in Jira write in Confluence, and every link between the two opens a browser. Confluence takes seconds to show a page and to search. Jirst already has the sign-in, the sync, an editor for the same kind of text and the components, so pages can open as fast as work items do.

## Goals

- Everything that Confluence's documented API allows can be done in Jirst. For the rest there is a button that opens the right place in the browser.
- Reading, the tree, search and most macros work from the local copy, also without a connection.
- What you write is never lost: not by a conflict, a crash, a refusal or an expired login.
- What Jirst doesn't know in a page stays exactly as it was.

Measured in a release build on the owner's Windows computer while nothing else runs, with a made-up site of 300 spaces and 20,000 pages of 24 KB on average:

| Action | Target |
|---|---|
| Switch between Jira and Confluence | under 50 ms |
| Open a page of 30 KB that is in the local copy, until its text shows | under 100 ms |
| Open a page of 2,000 blocks | under 200 ms, and scrolling keeps 60 frames per second |
| Open the tree of a space with 20,000 pages | under 100 ms |
| Quick search, per letter | under 50 ms |
| A keypress in a page of 30,000 characters | under 16 ms |
| The whole tree after the first sign-in | under 60 s |
| All texts after the first sign-in | under 15 minutes, while Jirst stays usable |
| A change that someone else made to the open page, until it shows | under 20 s |

## Not in these parts

The rows F283 to F303 of the [feature map](../../feature-map.md). Most have no API that Atlassian documents. What administrators do has one in part and is left out on purpose, as for Jira. Three of them change how Jirst works:

- **Typing together.** Two people who edit a page in Jirst and in Confluence each have their own text. Jirst merges when you publish.
- **Whiteboards and slides** are in the tree, in search and in lists. Opening one goes to the browser.
- **Fields of a database** are made in the browser. Jirst reads the entries.

## What you see

```
+------------------+-----------------------------------------------------------+
| [ Jira |Conflu.] | Team / Quotes / How we count VAT          [Edit] (...)    |
| Search        /  |                                                           |
| For you          |  (cover picture)                                          |
| Recent         > |  # How we count VAT                      [In progress]    |
| Starred        > |  Kim, updated yesterday. 3 min read. 41 views             |
| Drafts         2 |                                                           |
| Tasks            |  Text of the page...                     | On this page   |
| Spaces         > |                                          |  Rounding      |
| ---------------- |  +-----------------+-----------------+   |  Exceptions    |
| Team    v   (+)  |  | column          | column          |   |                |
|  Overview        |  +-----------------+-----------------+                    |
|  Blog            |                                                           |
|  v Quotes        |  Labels: vat, quotes                                      |
|    . How we co.. |  Like (4)                                                 |
|    > Rounding    |  Comments (2)                        [comments] [details] |
+------------------+-----------------------------------------------------------+
```

### Two sides, one window

- The top of the sidebar switches between Jira and Confluence. Each side remembers its screen, its scroll position and its own way back. Without Confluence on the site there is no switch.
- Opening a page from anywhere (a link in a work item, the palette, a notification) goes to the Confluence side. "Back" returns to where you came from, also across the sides.
- The palette searches both. What fits the side you are on comes first.
- Settings, the list of waiting changes, notifications, and signing in and out are shared.
- Letters such as `E`, `C` and `W` do what they do in that product. The list of shortcuts shows the ones of the side you are on.

### The sidebar of Confluence

- For you, Recent, Starred, Drafts, Tasks and Spaces, in an order you can change, and some can be hidden.
- Below that the open space: Overview, Blog, your shortcuts, and its content tree. The tree can also show your visits, what changed last, or A to Z. "Search by title" filters it.
- Rows move by dragging or with the keyboard. A row has a menu with what this person may do, and a `+` that makes something below it. Holding the pointer on a row shows who changed it, when, and who owns it.

### A page

- The text appears at once from the local copy. Then Jirst asks for the newest version, and says "Kim changed this page" with "Show" when you have scrolled into it. It never moves what you are reading.
- Layouts, macros, pictures, tables with a fixed first row, wide tables that scroll, charts and embeds look as in Confluence. A narrow window puts columns below each other.
- A macro that Jirst can't work out shows Confluence's own result as text, and when that fails its name with "Open in browser".
- A link to another page opens in a panel on the right with Alt pressed or from its menu, and in place otherwise.
- "Details" on the right has the owner, contributors, status, labels, files, links to and from the page, read time, views, Jira work and versions. Comments open in the same place.

### Writing

- `E` or "Edit" changes the page into the editor on the same spot. What you type is kept on this computer every second. "Publish" (Ctrl+Enter) sends it, and the page shows it at once with "Waiting" until Confluence has it. "Publish with a comment" (Ctrl+Shift+Enter) asks for one.
- "Close" keeps the draft. The page then says "Unpublished changes" with Edit, Compare and Discard.
- When someone else published meanwhile, Jirst merges by block. Only when both changed the same block does it ask, with both texts next to each other.
- `/` lists everything that can be inserted, now also layouts and macros. The handle left of a block moves it, changes its kind, copies a link to it or saves it as a block template.
- A new page starts as a draft with "Untitled", with templates on the right that go away when you type.

### Databases

A table of entries, which can also be shown as cards, a board, a calendar or a timeline. Filters, sorts, hidden fields and calculations are kept as views on this computer, because Confluence shares only the names of its own. Changing an entry works on sites where Atlassian allows it, and otherwise there is "Edit in browser".

### Finding it

Everything is in the palette and in the menu where Confluence has it. A screen reader hears the kind and place of a tree row ("Rounding, page, level 2, 3 of 7, closed"), headings as headings, and the title and result of a macro. The switch says which side is on.

## How it works

| Part | Decision |
|---|---|
| Place | `crates/core/src/wiki/` and `crates/app/src/wiki/`. What both products use stays where it is |
| Storage | One more encrypted file with the same key, [ADR 0005](../../adr/0005-confluence-has-its-own-local-copy.md). Texts are compressed with `flate2`, which is in the lock file already |
| Sync | A thread of its own with the same `Client`. First all lists without texts, then texts from newest to oldest. After that what is newest every 15 s, or 60 s in the background, and a comparison of the whole lists every 10 minutes |
| Large sites | The tree, titles and labels of everything. Texts of the 20,000 pages that changed last, and of every page you open or star, or in a space you star. Search says when it only looked at titles for the others, and offers to ask Confluence |
| Edits | A queue of its own with the states and the screen of Jira's, [part 2](2026-12-24-part-2-creating-and-editing-design.md). A page is sent as a whole with the version it was based on |
| Merge | Three texts: what you started from, yours, theirs. Blocks are paired with `similar`, then compared with `adf::same` |
| Search | FTS5 over title, text and labels. CQL is read by a parser of the same shape as the one for JQL and answered from the copy. Fields Jirst doesn't know go to Confluence |
| Macros | The common ones from the copy. The rest through Confluence's own conversion, kept per version of the page |
| Files | `files.rs`, with ids that start with `wiki:` |
| Export | One writer for HTML. Word opens that HTML, and Edge or Chrome makes the PDF from it without a window |
| Rights | `operations` of a page or space decide which actions are there. A refusal afterwards goes to the waiting list with its reason |

### Privacy

- The second file is encrypted like the first and goes when you sign out. Drafts that aren't published are named first, with a way back.
- Titles, texts, names and queries never go into a log.
- A page that this person can't see any more leaves the copy, with its text, files, comments, notifications and search words. That happens at the latest at the next comparison.
- Macros that show a page from elsewhere on the internet don't load it by themselves. Jirst shows its address with a button.
- Files come through a redirect to another host. The login doesn't go along.
- Exports are ordinary files. The dialog says so once.

## Different from Confluence

- **Drafts are on this computer** until you publish. The API can't list or throw away unpublished changes, so a copy in Confluence would stay there for the next person who edits. The price: they don't follow you to another computer.
- **Unpublished changes that someone made in the browser** are read before Jirst publishes. If there are any, it asks whether to take them along. If you choose only yours, Jirst also puts your text over them. Otherwise they stay on the old text, and publishing them later would undo yours. Seen on the test site.
- **Nobody sees that you are editing.** Jirst says when the last change was, and warns when someone published less than 5 minutes ago.
- **Watchers always hear of an update,** because the API has no way to leave that out.
- **A live doc is sent after 30 seconds without typing, or when you leave it.** Every save makes a version, so sending each word would fill its history.
- **Recent and "worked on"** start empty and count what you do in Jirst, plus what Confluence says you changed.
- **The order "popular"** counts likes and comments of the last 7 days. How Confluence ranks isn't documented.
- **Views of a database** are Jirst's own.
- **Shortcuts of a space** are your own, because the API has none.
- **New pages in a space you watch** are in the list of notifications. Confluence only sends an email about those.
- **Notifications** come from what sync sees, so reading one here doesn't mark it there. Someone's request for access doesn't come.
- **Renaming a folder** opens the browser.

## Risks

| Risk | What we do |
|---|---|
| Confluence drops something from a text without a word | After every publish the answer is compared with what was sent. A difference that isn't in the known list keeps the draft and says so |
| A draft gets another version as its base without its text, and the next publish deletes the work of others | Waiting publishes, the draft and the open editor are layers that each keep the text they were written on, and one function moves them all. Tried in a model with random orders of events |
| A page has a node that Jirst doesn't know | It stays as it is, as a grey block. Text around it can be edited |
| A page too large for the editor | Above 2 MB of ADF it opens for reading, with "Edit in browser" |
| Comparing whole lists removes pages after a dead login | `check_sign_in` first, and nothing is removed unless every page of the list came. See plan 40, task 13 |
| An archived page looks as if it is gone | The comparison asks for `current` and `archived`. Only the fake can prove it, because the test site can't archive |

## Plans

1. [Foundation](../plans/2026-12-27-40-confluence-foundation.md): C02 to C15 and C58.
2. [Finding and reading](../plans/2026-12-27-41-confluence-reading.md): C16 to C25, C50 and C53 to C56.
3. [Writing and working together](../plans/2026-12-27-42-confluence-writing.md): C26 to C39, C49 and C52.
4. [Databases, templates and the rest](../plans/2026-12-27-43-confluence-rest.md): C40 to C48, C51, C57 and C61, and the final check C59.

[Which help page is in which row](../plans/2026-12-27-44-confluence-help-pages.md) has all 451 pages.
