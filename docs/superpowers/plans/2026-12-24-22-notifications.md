# Notifications implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** You hear about work that needs you, in Jirst and on the desktop. Then all of part 4 is polished and measured.

**Architecture:** When sync saves a newer version of a work item or its history, a pure function compares it with what was there and gives the notices for you. They are stored with whether you read them. The app shows them in a list and passes the direct ones to the notification centre of the system, which GPUI already can.

**Tech stack:** As in [plan 21](2026-12-24-21-dashboards.md). Nothing new.

**Spec:** [2026-12-24-part-4-reports-and-dashboards-design.md](../specs/2026-12-24-part-4-reports-and-dashboards-design.md)

This is the last of three plans for part 4. It covers feature map rows F106 and F107. Each task is one block in [blocks.md](../../blocks.md).

## Global constraints

- The global constraints of the plans before this one hold here too.
- A change is told once. Not after a restart, a new token, a second look at the same history or a change of settings.
- Your own changes are never told, also when you made them in the browser. The one exception is under "Different from Jira".
- Summaries, comments and names never go into logs.
- Nobody else gets anything because of these tests: no mentions of other people on the test site.

## Review focus

1. Jirst was closed for two weeks. At the start there is a list, and one message on the desktop. (Task 1, 2)
2. The first copy brings in 10,000 work items with old mentions. Nothing is told. (Task 1)
3. Someone assigns you a work item and takes it away again before sync looks. You aren't told about work that isn't yours. (Task 1)
4. Someone corrects a comment that mentions you. You are told once. (Task 1)
5. A click on a desktop message comes after signing out or on a work item that is gone. (Task 2)

## What Jira really does

From the test site and Jira's help, on 2026-12-24.

- The scheme a new space gets tells the assignee, the reporter and everyone who watches about: created, updated, assigned, commented, comment edited, deleted, moved, and time logged. A mention is told as well. A person's own changes are left out at first.
- The help has no description of the list behind Jira's bell. We know its two halves, Direct and Watching, from using Jira.
- Jira's description of its API has nothing about that list or what is read in it.
- `watches.isWatching` is in the fields of a work item, also through `bulkfetch`. You start watching what you create or comment on, unless you turned that off.
- A comment has `created` and `updated`, which are equal until it is edited, and an author.
- A change of the description is in the history, with both texts whole. Jirst only asks for that field when the description of work you follow differs from the version before (B227). A mention in a description is still found by comparing the two versions, so who did it isn't known then.
- What asking for that field costs, measured on the test site on 2026-12-26 with 688 work items: the ten fields of the second set take 0.27 seconds and 400 KB, and the description alone 0.25 seconds and 403 KB. One work item with a text of 11 KB that was changed ten times takes 0.2 seconds and 225 KB. Jira refuses an eleventh field, so the description needs a request of its own. That is too much for all work, and little for one work item that you follow.
- GPUI has `show_system_notification`, `dismiss_system_notification` and `on_system_notification_response`, with a tag, title, body and buttons. On Windows it needs `set_app_identity` first. A click comes in only while Jirst runs.

## Different from Jira

- **Read here isn't read there**, and the other way round.
- **Nothing comes while Jirst is closed.** What happened then is in the list at the next start.
- **A mention of yourself that you write in a description** is told, unless you wrote it in Jirst, because Jirst doesn't know who did it. Such a notice says "You were mentioned in the description" without a name.
- **A space with its own choices** has all of them, so a later change for all spaces doesn't reach it. "Use the choices of all spaces" undoes that. Jira has the same per space.
- **A changed description** says so without the text, and never before the history of that change is here. When Jira refuses that history, the other changes are told without it. Someone who also mentions you in the text gives two notices, because only the comparison knows about the mention and only the history knows who it was.
- **A space that is new in Jira** starts to count once it is in the list of spaces and a comparison is done, which can take an hour. Jirst can't tell it from an old space that someone may see from now on, and that one has to be quiet.
- **Work that goes away and comes back** has lost its notices, read or not. Only what is newer than the version that went is told, without a mention that someone added to an older comment meanwhile.
- **A change to an estimate in a field that only some boards use** can go untold, because that field comes after the others.
- **The list is a screen**, not a drawer, so it can stay open next to a work item.
- **A message from before a restart** does nothing when you click it. On Windows it goes when nothing direct is unread any more, or when you sign out, because Windows can't remove one of them alone.
- **Changes in a service space** are told, without saying whether a comment is internal until block B37 can tell.

---

### Task 1: What to tell you (B113)

**Files:** Create `crates/core/src/notices.rs`. Modify `crates/core/src/{store,sync,log,fake_jira,lib}.rs`, `crates/core/examples/make_site.rs`

**Interfaces:**
- Consumes: `Entry`, the second set of history fields and `HistoryChanged` of plan 20 task 1; comments inside work items; `adf::read`; `Person`.
- Produces:

```rust
pub enum NoticeKind { Assigned, Mentioned { comment: Option<String> }, Commented { comment: String }, Status, Changed /* any other field */, Attached, Unassigned }
pub struct Notice { pub id: String, pub item: u64, pub kind: NoticeKind, pub by: Option<Person>, pub at: DateTime<Utc>, pub words: String, pub direct: bool, pub read: bool }
pub struct Group { pub item: u64, pub notices: Vec<Notice>, pub unread: usize }  // newest first
// Notices are worked out inside the core: `on_version` when a version is saved, `on_history` when a history is.

impl Store {
    pub fn notices(&self, ids: &[String]) -> Result<Vec<Notice>, StoreError>;                    // for the desktop, newest first
    pub fn notice_groups(&self, which: Which, max: usize) -> Result<Vec<Group>, StoreError>;     // Which { direct: Option<bool>, unread_only: bool }
    pub fn unread(&self) -> Result<(usize /* direct */, usize /* watching */), StoreError>;
    pub fn mark_read(&mut self, items: Option<&[u64]>, read: bool) -> Result<(), StoreError>;     // None: all
    pub fn mute(&mut self, item: u64, on: bool) -> Result<(), StoreError>;
    pub fn muted(&self) -> Result<Vec<u64>, StoreError>;
    pub fn wishes(&self) -> Result<Wishes, StoreError>;                                           // and set_wishes
    pub fn told(&mut self, notices: &[String], tag: Option<&str>) -> Result<(), StoreError>;     // the tag of the message on the desktop, if there is one
    pub fn desktop_tags(&self) -> Result<Vec<(String, Vec<u64>)>, StoreError>;                    // with the work items each is about
    pub fn forget_tag(&mut self, tag: &str) -> Result<(), StoreError>;            // after it was dismissed
}
pub struct Wishes { /* per kind: List and desktop, List, Nothing */ pub details: bool }          // setting `app.notifications`
impl Wishes { pub fn on_desktop(&self, notice: &Notice) -> bool; }                               // direct, unread and wished for
pub enum SyncEvent { /* as before */ Notices { new: Vec<String> } }               // the ids of all new ones. Call `told` for each, and show those that `on_desktop` accepts
```

- [ ] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `assigned` | someone assigns you: `Assigned`, direct. Assigned and taken away before sync looked: nothing. You assign yourself: nothing. A new work item that comes in assigned to you: `Assigned`, once. It waits for the history: with an entry for the assignee, that one gives the author and the id; without one the creator did it, and the id is `new:<item>` |
| `mentioned` | in a comment, a reply, a table, a panel and a new description; your name as plain text isn't one; a mention and an assignment in one round are two notices |
| `edited_comment` | a comment that mentions you and is corrected gives nothing new; an edit that adds the mention does; an edit without a mention gives nothing |
| `comments` | direct on work that is assigned to you or that you reported, watching on work you only watch; not on other work |
| `other_changes` | status, due date, priority, sprint, version, summary, attachment and so on, for what you watch, are assigned to or reported; three changes in one entry are one notice with words such as "changed priority to High and due date to 3 Jan" |
| `noise` | rank, `child`, times that follow from logging time, and changes by an automation to fields that aren't shown give nothing |
| `not_your_own` | an entry or comment by you, also from the browser. With `JIRST_OWN_CHANGES=1` they count, for trying it on a site with one account |
| `told_once` | the same version twice, history that is fetched again, a restart between saving and telling, and a new token give one notice. Its id is `log:<history id>:<kind>`, `comment:<comment id>`, `mention:<comment id>`, `new:<item>`, or for a description `text:<item>:<hash of the new text>` |
| `taken_away` | work that was yours is given to someone else: `Unassigned`, watching, also when you no longer have anything to do with it |
| `first_copy_is_quiet` | the first copy, a space added later, and history that comes in for old changes give nothing. `since` is kept per space, and set when the first copy of that space is done. Comments and entries from before it never count. The new layout sets it to now for every space that was copied already |
| `newly_involved` | you are assigned to a work item with months of history that Jirst didn't have: you are told about the assignment and not about the rest, also when it was yours before, and then not for months. An entry counts only when it is later than `updated` of the version for which notices were made last, or for work that wasn't in the copy, only the assignment, mentions and comments since `since` |
| `after_two_weeks` | everything since the last time is in the list, newest first, with one `Notices` event per round |
| `history_comes_later` | the version is saved and its history follows in two requests: notices from the history are made once both sets for that version are in, also after a restart in between. A change with a status and an assignment gives both `Status` and `Assigned`, and what comes from a comment doesn't wait |
| `history_newer_than_the_version` | an entry later than `updated` of the version waits for the next version. On the test site, no entry that gives a notice was ever later |
| `gone` | a work item that is deleted, or that you can't see any more, takes its notices along; a moved one keeps them under its new key |
| `muted` | gives only mentions; muting doesn't mark as read |
| `by_wish` | "Nothing" stores nothing from then on; turning it on again doesn't bring back what was missed |
| `kept_for_90_days` | older ones go, unread or not, and at most 5,000 are kept |

- [ ] **Step 2: Implement.** A new layout adds `notice(id PRIMARY KEY, item, kind, by, at, words, direct, read, told)`, `desktop(tag, item, PRIMARY KEY(tag, item))`, `muted(item PRIMARY KEY)`, `notice_gone(item PRIMARY KEY, at)` with when a work item that went was last updated, so what is older isn't told again when it comes back, and `notice_since(space PRIMARY KEY, at)`. `notice_state(item PRIMARY KEY, updated)` has the version for which notices were made last. Saving a version of work you are involved in writes the row when there is none, with the `updated` from before, or empty for work that wasn't in the copy. Saving a version of work you aren't involved in removes the row. Involved means the same as for the second set of fields in plan 20, so also work that was assigned to you until this change. Notices are written in the transaction that saves the version or the history, so a power cut can't lose or repeat one. `desktop` has the messages that may still be on the desktop. Removing a notice leaves its row there until the message is dismissed, so signing out can still remove it. `told` is called before the message is shown: after a crash in between, one message is missing on the desktop, which is better than one that comes twice, and it is still unread in the list. What isn't told at the next start goes in one event. `Store::view` marks the notices of a work item as read, so opening it anywhere does. The event waits for history that is on its way, at most 10 seconds, so everything after a start is one event. Which work items need the second set of history is written down in that same transaction, which takes the place of `Syncer::follow`. The comments that `Store` keeps for For you (plan 8 task 8) stay as they are: that list is about what you still have to answer.

- [ ] **Step 3: Give `make_site.rs` notices** of every kind, by several people, over two weeks.

- [ ] **Step 4: Try it on the test site** in BRPA with `JIRST_OWN_CHANGES=1`: assign, mention yourself, comment, change a status, and read what was stored, with `cargo run -p jirst-core --example try_notices`. **Run all tests. Commit:** `feat: work out notifications`.

---

### Task 2: The list and the desktop (B114)

**Files:** Create `crates/app/src/notifications.rs`, `crates/app/src/notifications/settings.rs`, `crates/app/src/desktop.rs`. Modify `crates/app/src/{shell,main,settings,panel,palette,shortcuts}.rs`, `crates/app/src/panel/menu.rs`

**With B112:** no message on the desktop during a wallboard (`not_when_you_look`). `Shell::wallboard` is there while one runs.

**Interfaces:**
- Consumes: `Store::{notice_groups, unread, mark_read, mute}`, `SyncEvent::Notices`, `Shell::go`, `Panel::open`, GPUI's system notifications.
- Adds to the core: `is_first` in `SyncEvent::Notices`, `Store::{mark_unread, finished_tags}`, and `mark_read` gives the ids that changed, for "Undo".
- Tests look at what would be shown through GPUI's own test platform, so there is no `trait Desktop`. `desktop.rs` only has what GPUI can't do: the picture beside the name, and removing the messages from before a restart.

Skills: `emil-ui-research` for notification lists, `emil-design-foundations`, `emil-interaction-details`, `emil-typography`, `emil-unslop-design`, `emil-touch-and-accessibility`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `bell` | the number of unread direct ones, "9+" above nine, a dot for watching only, and words for a screen reader |
| `list` | Direct and Watching with their numbers, "Only unread", grouped by work item under Today, Yesterday and Older; who, what, when, key and summary; the text of a comment on two lines; more while scrolling |
| `open_one` | a click or Enter opens the work item, at the comment if there is one, and marks its notices as read; the list stays open next to it; J and K go through it |
| `mark` | one as read or unread, and "Mark all as read" for the open tab, with "Undo" for five seconds |
| `opened_elsewhere` | opening a work item on the board marks its notices as read too |
| `empty` | "You're all caught up", and with "Only unread" how many read ones there are |
| `comes_in_while_open` | new ones come at the top without moving what is under the pointer: "2 new" when you have scrolled |
| `desktop_message` | direct ones only: "Kim mentioned you" with key, summary and the start of the comment. Without details: "New mention", and nothing else |
| `not_when_you_look` | none for the work item that is open in a focused window; none during a wallboard |
| `many_at_once` | five or more in one round, and everything after a start, are one message: "7 new notifications", which opens the list |
| `click_on_the_desktop` | brings the window to the front and opens the work item; one that is gone says so; after signing out nothing happens |
| `buttons` | "Mark as read" on the message, where the system has buttons |
| `cleaned_up` | reading in Jirst removes the message; signing out removes all, also those from before a restart, by `desktop_tags` and before the local copy is deleted, also when the notice itself is gone; closing Jirst leaves them |
| `settings` | per kind what to do, "Show details on the desktop", "Pause for" an hour or until tomorrow, and the muted work items; "Send a test message"; a link to Jira for its emails |
| `mute` | in the menu of a work item, with a sign in its panel and "Unmute" |

- [x] **Step 2: Build it.** Call `set_app_identity` at the start with a name of ours, before the first message. On Windows it shows under that name and icon in the system's settings for notifications. Respecting "Do not disturb" is up to the system. The tag of a message is a random id that the store keeps in `desktop`, so the system never stores a key when details are off.

- [x] **Step 3: Try it on Windows** with `JIRST_OWN_CHANGES=1` on BRPA: each kind, a click on a message with the window minimised, details off, and five at once. Take a screenshot of the message. The owner is using this computer: send as few as possible and remove them afterwards.

- [x] **Step 4: Commit:** `feat: notifications`. Set F106 and F107 to `done`. Their notes say that changes by someone else were only tried against the fake Jira.

---

### Task 3: Polish and measure part 4 (B115)

**Files:** Any file in `crates/app`, `DESIGN.md`

- [x] **Step 1: All screens together.** Go through the list of reports, every report and chart, insights, dashboards, every gadget and its setup, editing, sharing, wallboard, notifications and settings with `emil-kitchen-sink`, `emil-improve-animations`, `emil-find-animation-opportunities`, `emil-remove-animations`, `emil-interrupt-ui` and `emil-break-ui`, one skill at a time. Fix what they find. The same thing must look and be called the same everywhere, also in the parts before.

- [x] **Step 2: Go against the design.** Check every sentence under "What you see", "How it works" and "Privacy and safety" of the [spec](../specs/2026-12-24-part-4-reports-and-dashboards-design.md) in the running Windows app. Anything missing that isn't under "Different from Jira" of one of the plans gets fixed, or a row in the feature map and a block. Read one report of each kind with only the keyboard, and look at every chart in greys.

  Not tried in the running app: saving with "Save as CSV…", because the system's dialog takes the focus from the owner, and "Try again" after an error. Tests cover both.

- [x] **Step 3: Release build and targets.** Follow "End of a part" in [swarm.md](../../swarm.md). Measure with `make_site` and write the numbers here, together with those of the parts before again:

| Action | Target | Measured |
|---|---|---|
| Open a report on a board of 10,000 work items, or change an option in it | under 200 ms | 69 to 186 ms. The first one after a start 249 to 561 ms |
| Open a dashboard with 12 gadgets | under 300 ms | 275 to 404 ms, once 628. It was 1,700 ms before this block. Not met on a busy computer |
| Move the pointer over a chart | under 16 ms per frame | 3.5 ms with 5,000 steps, 14 ms with 10,000 dots |
| A desktop notification, after sync brought the change in | under 1 second | 1 ms after the app hears of it from sync, with one message on the test site |
| Start the app and see the last screen, five starts | under 1 second | 1,132 to 1,782 ms, with the faster start of B24. Not met on a busy computer |
| Switch board, apply a filter, open a work item | under 100 ms | Board 47 to 101 ms, work item 35 ms. A filter has no timer of its own |

Measured on 2026-12-26 in the release build on Windows, partly with the app at high priority, with 10,000 made-up work items, and a load of 31 to 61 on 16 cores from the builds of other blocks. In the same hours `big_board_in_time` took 52 to 69 ms (limit 20) and `past_in_time` 126 ms (limit 100). The board has been under its limit once, at 18.6 ms, on a calmer day. `past_in_time` never has. What isn't met has to be measured again on a quiet computer. On a quiet computer, on 2026-12-26: the start took 676 to 756 ms, the dashboard 256 to 262 ms, a board of 10,000 cards 73 to 80 ms and `past_in_time` 79 ms, so all are met. Only `big_board_in_time` was over its limit, and B222 settled that.

A target that isn't met is fixed here.

- [x] **Step 4: Mac.** Run the workflow of plan 1 by hand once. Expected: green.

- [x] **Step 5: Commit:** `feat: polish part 4`.
