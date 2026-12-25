# The rest of a work item implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Files, links, child items, history, logged time, watching, sharing, cloning, moving, archiving and deleting, plus personal settings.

**Architecture:** Tasks 1 to 3 add the remaining kinds of pending edits and questions to `jirst-core`. They touch no app file, so they can be built next to the screens of plan 4. The other tasks are screens that use them. Each has its own files in the panel, so they can be built side by side.

**Tech stack:** As in [plan 4](2026-12-24-4-editing-and-creating.md). The form around an upload is a few lines of our own.

**Spec:** [2026-12-24-part-2-creating-and-editing-design.md](../specs/2026-12-24-part-2-creating-and-editing-design.md)

This is the second of three plans for part 2. It covers feature map rows F013, F037, F043, F045 to F055, F061 to F063, F129, F131, F135 and F136. Each task is one block in [blocks.md](../../blocks.md).

## Global constraints

- The global constraints of plans 1 to 4 hold here too.
- Something that can't be undone asks first, and says what will be gone.
- An action the person may not do isn't offered. `May` of plan 4 decides, and when Jira still refuses, its reason shows.
- An internal note never goes through `/rest/api/3/issue/{id}/comment`, because that makes it visible to the customer.
- No email to anyone but the test account during tests. Jira refuses to share with yourself, so sharing is tested up to Jira's 400.
- The screen blocks here can run side by side. Each has its own files, and besides them only adds lines to `panel/menu.rs`, `shortcuts.rs`, `palette.rs` and `lib.rs`. Those can clash: keep both sides. Changing the same file is no reason to wait.
- Blocks of this plan run at the same time as others. The numbers of layouts here only show in which order the plan was written: take the next free number when you merge, and name the test after what it opens.
- A pending edit that names another work item adds it to `Change::names`, and a new place that holds the id of one goes into the test `real_id_takes_over` of plan 4.

## Review focus

1. A 90 MB file is attached, the original is deleted, and the laptop goes to sleep halfway. It is in Jira once. (Task 2, 4)
2. A work item is moved to another space while a comment on it waits. The comment goes first and moves along. (Task 3, 8)
3. An epic is deleted by someone else. Its children lose their parent in Jirst too, although Jira doesn't mark them as changed. (Task 3)
4. A clone takes a description with two pictures, comments, files and sub-tasks along, offline. Jira refuses one file. The text that shows that file is kept and says why it waits, and everything else arrives. (Task 2, 8)
5. A comment for colleagues in a service space must never reach the customer: not after "Try again", not in a clone and not with a flag. (Task 8, 10)
6. "Delete" with two sub-tasks waits for a connection, and a colleague adds a third. Nothing is deleted without asking again. (Task 3)

## What Jira really does

Measured on the test site on 2026-12-24.

**Attachments**

- `POST /rest/api/3/issue/{id}/attachments` with the part `file` and `X-Atlassian-Token: no-check` gives the new attachments with their ids. Names with accents, Japanese, commas and semicolons come back the same. An empty file is accepted, and so is a second one with the same name. `updated` changes.
- `/rest/api/3/attachment/meta` gives the largest allowed size, 1 GB on the test site. Jira's help forbids `\ / " % : $ ? *` in names.
- Deleting one that is gone gives 404. Renaming has no API.
- Jira turns each of `< > : " / \ | ? *` in a name into `_`, and keeps `%`, `$`, spaces around it, a tab and accents as they were sent. It doesn't read `%22` as a quote. Jirst does the same before it saves the edit, because it finds a file back by its name.
- Jira finds the type of a file itself, whatever the upload says.
- An upload of which only the answer is lost is in the list of files right after. One that is cut off halfway never shows up.
- The answer to `GET /rest/api/3/attachment/content/{id}` is a documented 303. Its `Location` holds the media id that a picture in a text needs (plan 4). Atlassian doesn't document how that address is built.
- `/secure/attachment/{id}/{name}` opens a file in the browser. Jira only looks at the id, so the name can be anything.

**Links**

- `POST /rest/api/3/issueLink` with `inwardIssue` A and `outwardIssue` B means "A blocks B": A then lists B as its `outwardIssue`. The answer has no id. The same link again changes nothing, and a link to itself gives 400.
- Adding or removing a link changes `updated` of both.
- A link "relates to" from A to B and one from B to A are two links.
- A link can also be made while creating, with `update.issuelinks`.
- Web links aren't among the fields of a work item. `GET /remotelink` gives them, and `updated` changes when one is added or removed. Without a `globalId`, the same address twice gives two links. With one, the second updates the first. A `globalId` over 255 characters gives 400, while an address of 300 is fine. A link needs a title. An address has to start with `http://` or `https://`: `mailto:` gives 400. `PUT /remotelink/{id}` can give it another address and `globalId`, and drops whatever isn't sent, such as the icon.

**Logged time**

- A work log entry takes `properties`, and `GET /worklog?expand=properties` gives them back.
- `timeSpent: "1.5h"` became 15 hours. `timeSpentSeconds` is safe. `started` needs the form `2026-12-24T09:00:00.000+0100`.
- The fields of a work item hold the first 20 entries, with `total`.
- Seconds are rounded down to minutes, and less than a minute gives 400.
- Changing an entry without a `comment` keeps the note. An empty document removes it.
- `adjustEstimate=auto` works for changing and deleting too: it goes by the difference. Time that is left never gets below 0, and without an estimate it becomes 0. `new` also counts when the entry itself stays the same.

**Moving, archiving, deleting**

- `PUT /issue` changes the work type, also from a task to an epic. From or to a sub-task gives 400. A `project` in it is ignored without an error, with 204.
- `POST /rest/api/3/bulk/issues/move` gives a `taskId`. One work item took 1.5 seconds, with a sub-task 2 seconds. `GET /rest/api/3/bulk/queue/{taskId}` says when it is done and which failed.
- The id stays, the key changes, and the old key still finds it. Sub-tasks come along. Components and versions are dropped without a word.
- With `inferStatusDefaults` false, a status that the new workflow doesn't have needs a `targetStatus`, or the whole request gives 400.
- The target is `<space id>,<work type id>`, with `,<parent id>` for a sub-task. A work item becomes a sub-task that way, and the same without a parent makes it one of its own. `processedAccessibleIssues` holds numbers. An unknown task gives 404.
- `targetStatus` has each new status with the old ones that become it. Sub-tasks don't need one of their own. A field in `targetMandatoryFields` that the new space doesn't require is ignored without a word, so `raw` and `adf` values are only tested against the fake.
- A sub-task that moves along and has a status that isn't there gets the first one, without a word. The priority stays, also when the form for creating in the new space doesn't have it.
- These requests give their reasons as `{"errors": [{"message": "…"}]}`.
- `PUT /rest/api/3/issue/archive` worked for the site admin, although `mypermissions` says `ARCHIVE_ISSUES` is false. The documentation asks for a Jira admin. An archived work item is gone from search, its `updated` stays the same, and `bulkfetch` still gives it, with `softArchived.isArchived`. JQL can't list archived ones.
- Archiving takes the sub-tasks along, and so does restoring. A sub-task by itself, one that is archived already and an unknown id all give the same 400. Just after restoring, search doesn't find them yet. `PUT /issue` on an archived one gives 400 about the field.
- `DELETE /issue` with sub-tasks gives 400 without `deleteSubtasks=true`. A second time gives 404. In a company-managed space on the Free plan even its admin got 403.
- Deleting an epic keeps its children. They lose their parent, but their `updated` doesn't change.

**People**

- `watches` in the fields follows right after you start or stop watching. Starting or stopping twice is fine, and the same goes for a vote. A vote for a work item you reported yourself was accepted.
- A change to the vote on a resolved work item gives 404 with "You can't vote" as its reason, also taking one back. The voters can still be read.
- `POST /notify` takes account ids only, no email addresses. The text can go in `textBody` or `htmlBody`. With only yourself as recipient it gives 400.

**History and settings**

- `GET /changelog` gives every change with `fieldId`, `fromString` and `toString`. Field names in it are in English, and its dates in text are written in the language of the account, so read `from` and `to`. Older entries come first. Links, web links, logged time and a parent have no `fieldId`, only `field`: `Link`, `RemoteWorkItemLink`, `WorklogId` and `IssueParentAssociation`.
- `GET /rest/api/3/mypreferences` works for `user.autowatch.disabled` and `user.notify.own.changes`. The documentation spells the second one `user.notifiy.own.changes`, and that gives 404. `PUT` takes `true` or `false` as a value. The text `"true"` gets 204 too, and changes nothing.

## Different from Jira

- **Renaming an attachment** opens the browser (F134). A copy under another name would lose its date and the pictures in texts.
- **Archived work items** aren't listed (F137). Right after archiving you can restore it, and pasting its key still opens it.
- **Clone** is built from separate steps, because the API has no clone. Its fields are those the create form allows. Internal notes and restricted comments stay out of it.
- **Moving an epic** leaves its children where they are, and says so first. Jira's API needs a second task for them, and gives no way back when that fails.
- **A web link** is under linked work items, not among the attachments and their filter, because Jira's API keeps it apart too.
- **Development** has no deployments, feature flags or commit command, and no setting for how a branch name is made. The API gives deployments and feature flags by their own id, not per work item.

## Files

| File | Holds |
|---|---|
| `crates/core/src/edits/{links,time,people,files,lifecycle}.rs` | How each new kind is applied and sent |
| `crates/core/src/history.rs` | Reads the changelog into events |
| `crates/core/src/permalink.rs`, `service.rs` | Links to this site and its Confluence, internal notes |
| `crates/core/src/development.rs` | Counts of branches, commits and pull requests |
| `crates/app/src/panel/attachments.rs` | Gets uploading, deleting, grid and filter |
| `crates/app/src/panel/{links,children,parent}.rs` | Linked work items and web links, child items, the line with the parents |
| `crates/app/src/panel/top.rs` | The icon of the work type, and what the work item is doing, such as "Moving to XYZ…" |
| `crates/app/src/table.rs` | The small table that links and child items share |
| `crates/app/src/panel/{activity,history,worklog}.rs`, `crates/app/src/edit/log_time.rs` | Activity |
| `crates/app/src/panel/{people,development}.rs`, `crates/app/src/edit/share.rs` | Watch, vote, share, development |
| `crates/app/src/edit/{clone,move_item,remove}.rs` | Clone, move, archive and delete |
| `crates/app/src/settings.rs` | Personal settings |

---

### Task 1: Pending edits for links, time and people (B30)

**Files:** Create `crates/core/src/edits/{links,time,people}.rs`, `crates/core/src/history.rs`. Modify `crates/core/src/{edits,store,sync,api,ask,model,fake_jira,lib}.rs`, `crates/core/src/edits/send.rs`, `crates/core/Cargo.toml` (`sha2`, which other crates already bring in)

**Interfaces:**
- Consumes: everything of plan 4 tasks 2 and 3.
- Produces:

```rust
pub enum Change { /* as before */
    Link { kind: Value, outward: bool, other: LinkEnd }, Unlink { id: String, outward: bool, kind: Value, other: LinkEnd },   // outward: this work item "blocks" the other
    WebLink { id: Option<u64>, url: String, title: String }, RemoveWebLink { id: u64, url: String, title: String },
    LogTime(TimeEntry), EditTime { id: String, from: Value, to: TimeEntry }, RemoveTime { id: String, from: Value, left: Left },
    Watch { person: Person, on: bool }, Vote { on: bool }, Share { to: Vec<Person>, note: String } }
pub struct LinkEnd { pub id: u64, pub shown: Value }                             // `shown`: as in `issuelinks`, with key, summary, status and type
pub struct TimeEntry { pub seconds: i64, pub started: DateTime<FixedOffset>, pub note: Option<Value>, pub left: Left }
pub enum Left { Auto, Keep, Set(i64) }
pub struct WebLink { pub id: u64, pub url: String, pub title: String, pub waiting: bool }
pub struct Event { pub at: DateTime<Utc>, pub by: Person, pub field: String, pub name: String, pub from: Option<String>, pub to: Option<String> }
impl Store { pub fn web_links(&self, item: u64) -> Result<Vec<WebLink>, StoreError>;     // with waiting ones
    pub fn history(&self, item: u64) -> Result<Option<Vec<Event>>, StoreError>; }
pub trait Questions { /* as before. The first two also store their answer */
    fn web_links(&self, item: u64) -> Result<Vec<WebLink>, ApiError>;
    fn history(&self, item: u64) -> Result<Vec<Event>, ApiError>;
    fn watchers(&self, item: u64) -> Result<Vec<Person>, ApiError>;
    fn voters(&self, item: u64) -> Result<Vec<Person>, ApiError>;
    fn setting(&self, key: &str) -> Result<Option<String>, ApiError>;
    fn set_setting(&self, key: &str, value: &str) -> Result<(), ApiError>; }      // the field names in `history` are English; `Store::history` has today's
pub enum RefKind { /* as before */ LinkType }                                    // GET /rest/api/3/issueLinkType, with the other lists
```

A personal setting is written straight away by `Questions::set_setting`, the one exception to "only the sync thread writes": it isn't about a work item, and the switch shows the answer.

- [ ] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `each_shows_at_once` | per kind, `work_item` has the change: the link on both work items, logged time in the totals, `watches.isWatching` |
| `links_and_direction` | `outward` gives the JSON under "Links" for "blocks" and "is blocked by"; unlinking finds the link by its id, and one that is gone counts as done |
| `link_to_a_new_one` | a link to a work item that Jira doesn't have waits for it, and gets the real id; discarding that work item takes the link away on both sides |
| `web_links_once` | `globalId` is `jirst:` and the SHA-256 of the address, because Jira refuses one over 255 characters; an address of 300 characters works; adding the same twice gives one; `javascript:` is refused before sending |
| `time_once` | as `created_once` and `created_but_not_found_yet`, so also with the 2 minutes, with `properties` on the entry; seconds, never text; `Left` gives `adjustEstimate` `auto`, `leave` or `new` with `newEstimate` in minutes |
| `share_is_never_sent_twice` | after a lost connection it is `Unsure`, like an `Action` |
| `share_is_plain` | the note goes in `textBody` only, so `<b>` stays those characters |
| `all_time_entries` | a work item with 45 entries has them all after sync, as with comments |
| `history_reads` | status, assignee, a label, a description, a due date, a link, a sub-task, a move to another space and a field that no longer exists give an `Event`, with the names of today for fields; 1,200 changes come in pages |

- [ ] **Step 2: Implement.** Layout 10 adds `web_link(item, id, link, PRIMARY KEY(item, id))` and `history(item PRIMARY KEY, events, at)`; both go into `real_id_takes_over`. Links between work items are part of `issuelinks` in both, so applying `Link` changes two work items. An index on `edit` finds the links from the other end. An older Jirst kept only the first 20 entries of a work log, so the layout lists those work items and sync fetches them again.

- [ ] **Step 3: Try it on the test site** with `send_edits.rs`: each kind in BFOA and BFOB. Send `Share` to yourself and expect Jira's 400. Write what is new under "What Jira really does".

- [ ] **Step 4: Run all tests. Commit:** `feat: pending edits for links, time and people`.

---

### Task 2: Pending edits for files (B43)

**Files:** Create `crates/core/src/edits/files.rs`. Modify `crates/core/src/{edits,store,sync,api,ask,files,fake_jira,lib}.rs`, `crates/core/src/edits/send.rs`, `crates/core/Cargo.toml`

**Interfaces:**
- Consumes: `add_chain` and `Edit::after` of plan 4, `Files` and the picture rule of plan 3 task 4.
- Produces:

```rust
pub enum Change { /* as before */ AddFile { name: String, size: u64, from: FileFrom, mark: Option<String> }, RemoveFile { id: String, name: String } }
pub enum FileFrom { Kept(i64), Disk { path: PathBuf, modified: DateTime<Utc> }, Jira { attachment: String } }
    // up to 100 MB is kept; larger stays where it is. `Jira`: fetched just before it is uploaded again
impl Files { pub fn keep(&mut self, bytes: &[u8]) -> Result<i64, StoreError>;    // also for a file in a draft or in the create dialog
    pub fn kept(&mut self, id: i64) -> Result<Option<Vec<u8>>, StoreError>; }    // for a preview
impl FileFrom { pub fn of(path: &Path, files: &mut Files) -> io::Result<(u64, FileFrom)>; }  // size, and kept or on the disk. An error for a folder
impl Syncer { pub fn with_files(self, files: Files) -> Result<Syncer, StoreError>; }         // without it, no file can go. Also forgets what nothing names
pub enum EditError { /* as before */ TooLarge(u64) }                             // the limit of the site, in bytes
/// A picture in a text that waits for its file is a `media` node with id "jirst:<mark>". The text waits for the file, and gets the real id when that is there.
pub fn new_mark() -> String;
/// For a new work item: the text as Jira can take it now, with the name of the file where a waiting picture is. None when there is no such picture.
pub fn without_waiting(document: &Value) -> Option<Value>;
/// For a text that goes to another work item: each picture becomes a waiting one. `attachments`: id and name for each picture in order. One without gets its name as text.
pub fn bring_along(document: &Value, attachments: &[Option<(String, String)>]) -> (Value, Vec<Change>);
```

A file that isn't in Jira yet is in `attachment` with the id `edit-<id of the edit>`, and `RemoveFile` with that id takes the edit back. Setting `app.create` can hold a `FileFrom` as JSON, also as a text in JSON: `with_files` looks for `Kept` in it.

Add a file in one chain with the text that has its picture, or save a draft with the mark before it. A text on its own goes to Jira at once, with the name in place of the picture. A file with a mark that is in no text goes away with the next change to a text of that work item.

A `Jira` file is fetched, kept and then uploaded like any other. Its size is 0 until then. One over 100 MB is `Refused`, because Jirst doesn't fetch those. Files with the same name on one work item go one after the other, and none goes while it isn't clear whether another arrived. That ends when someone discards the unclear one: if Jira saves it later after all, and the next one with that name and size loses its connection too, the wrong one can count as arrived. Kept files have random ids, so a new file database never gives an old edit the bytes of another file.

A new work item with a picture in its description is this chain: `Create` with `without_waiting`, then the files, then the description as a `Field` edit that waits for all of them. `add_chain` and `change_new` make that out of a `Create` with waiting pictures, for every rich text field, and `new_item` puts it together again. A screen never sees the two halves.

One rule keeps texts and files together, on every work item: after each change to a waiting text, by `add_edit`, `add_chain`, `change_new` or `discard_edit`, that text waits for the files whose marks are in it, and an untouched file with a mark that is in no text of any edit, whatever its state, and in no draft any more is removed. Files without a mark and texts of other places, such as comments, stay as they are. When someone discards a file that a text waits for, the text gets the name of the file in place of the picture and waits no longer.

A file can arrive while its text is open in an editor. So when it arrives, its mark and media id are stored, and every text that still has the mark gets the id: waiting edits and drafts in that transaction, and a text that is saved or sent later at that moment. For a file that arrived without a readable media id, or that was discarded or removed, the name of the file is stored instead.

When a `Create` is sent and a text of its create form still waits for files, the transaction right before the request puts `without_waiting` of that text in the `NewItem`. The edit itself keeps waiting, with that text as its `from`, so discarding it later doesn't leave the name of the file behind unnoticed. So a required description that was filled in later, with only a picture, is there too.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `file_shows_at_once` | it is in the list of the work item; a removed one isn't |
| `file_is_kept` | the original is changed and removed after `AddFile`: the bytes that go to Jira are those of the moment it was added; `Kept` ones don't count for the 200 MB of plan 3 and are never cleared before they are sent |
| `nothing_stays_behind` | a kept file that no edit, no draft and no text or file in setting `app.create` names is removed at the next start |
| `large_file_from_disk` | over 100 MB it is read while sending; when it's gone or changed: `Refused` with "The file isn't there any more, or it changed" |
| `file_from_jira` | saved offline with only its id; fetched and uploaded later; a source that is gone gives `Refused` with its name |
| `too_large` | over `uploadLimit` nothing is added, and the reason names the limit |
| `file_arrives_once` | the ids of the attachments that are there are stored before the first try. After a lost connection, one with that name and size, by you, that wasn't there and belongs to no other edit counts as arrived; two files with the same name and size that you added on purpose both go. "Not there" counts only 2 minutes after the last try, because Jira can still be working on it: after a 504 on a large file that Jira saves a minute later, it is there once. Times from Jira aren't compared with our clock |
| `upload_takes_long` | no limit of 60 seconds while bytes still go out; it stops after 60 seconds without any; changes from Jira keep coming in meanwhile |
| `text_waits_for_its_pictures` | a description and a comment with two new pictures go after both files, with both media ids; when a file is refused, the text is kept and `Refused` too, with the name of the file. "Try again" on the text takes the file along |
| `picture_in_a_new_work_item` | the fake refuses a media id of another work item, as Jira does: the chain above still ends with the picture in the description; a required description with only a picture isn't empty |
| `refused_with_a_picture` | `Create` with a picture is refused: `new_item` gives the text with the picture. After `change_new` with another text, "Try again" ends with the new text and the picture, without a conflict; a picture that was taken out isn't uploaded. A normal attachment, and a comment with a picture of its own, that wait for the same `Create` still arrive |
| `text_changed_before_it_goes` | the description of a new work item with a picture, changed with `add_edit` before the `Create` goes: Jira ends with the new text, also when the new one has another picture or none |
| `required_text_with_a_picture` | refused because the description is empty; a description with only a picture is added with `add_edit`, then "Try again": the work item is made, and ends with the picture |
| `saved_after_the_file_arrived` | an editor opened before the upload ends and saved after it, a second change while the first text is `Sending`, a comment changed right after it was sent, and a draft opened after a restart: the picture is there once, and never replaced by its name |
| `two_pictures_one_refused` | the text is `Refused` and another change is made to it: the second file stays, and "Try again" sends both |
| `text_from_another_work_item` | `bring_along` with two pictures, one of which can't be found: one file goes along, the other is its name |
| `a_mark_is_never_sent` | no `media` node in a request has an id that starts with `jirst:`, for every `Change` with a text |
| `address_we_do_not_know` | a redirect of another form, or none: the file is an attachment, and the text goes with its name in place of the picture. The address isn't followed and isn't in the log |

- [x] **Step 2: Implement.** The file database gets `outgoing(id INTEGER PRIMARY KEY, bytes)`. Layout 12 of the local copy adds `mark(mark PRIMARY KEY, media, name)` and `edit.there`, the files from before the first try; at start, marks that no edit, no draft and no text in setting `app.create` holds are removed. Reading the media id asks for `attachment/content/{id}` without following the redirect, and takes the id only when it has the form of a UUID after `/file/`.

- [x] **Step 3: Send large files without holding up the rest.** An upload runs on a thread of its own, one at a time. The sync thread claims the edit, goes on with other work items, and finishes the edit when the upload reports back. The rule "only from a pending edit" stays.

- [x] **Step 4: Try it on the test site** in BFOB: a file with the network cut off, a comment with two pictures, a new work item with one in its description, and a description with a picture brought along to BFOA. Write what is new under "What Jira really does".

- [x] **Step 5: Run all tests. Commit:** `feat: pending edits for files`.

---

### Task 3: Pending edits for moving, archiving and deleting (B44)

**Files:** Create `crates/core/src/{edits,fake_jira}/lifecycle.rs`. Modify `crates/core/src/{edits,store,sync,api,ask,fake_jira,lib}.rs`, `crates/core/src/edits/send.rs`

**Interfaces:**
- Consumes: tasks 2 and 3 of plan 4, with `Questions::statuses`; `compare_ids` of plan 1. It uses nothing of tasks 1 and 2 of this plan.
- Produces:

```rust
pub enum Change { /* as before */ Move(MoveTo), Archive, Restore, Delete { subtasks: Vec<(u64, String)> } }   // those the question named, with their keys
pub struct MoveTo { pub space: Value, pub work_type: Value, pub parent: Option<u64>, pub statuses: Vec<(String, String)>, pub fields: Map<String, Value>, pub task: Option<String> }
pub enum EditError { /* as before */ Moving }
impl Edit { pub fn is_moving(&self) -> bool; }   // Jira is busy with it, so it can't be stopped any more
```

An archived work item stays in the local copy without facts: `Store::work_item` gives it with `softArchived.isArchived`, and no list or search finds it. One that waits to be deleted isn't given at all. `MoveTo::statuses` has pairs of the old and the new id. The sub-tasks in `Delete` aren't in `Change::names`, or deleting would wait for a new sub-task that Jira refused.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `each_shows_at_once` | a moved work item has its new space and type; a deleted or archived one is gone from the index and the board, with its sub-tasks |
| `move_survives_a_restart` | the `taskId` is stored before asking how far it is; after a restart it only asks; without a `taskId` it first looks whether the work item is already there, and sends again only 2 minutes after the last try |
| `move_waits_for_its_turn` | edits made before the move go first, and all find the work item by its id |
| `nothing_while_moving` | with a `Move` that is waiting or being sent, every other edit gives `Moving`, also on the sub-tasks that move along, because its fields and statuses are those of the other space. A move that is refused or discarded allows them again |
| `moved_partly` | `failedAccessibleIssues` gives `Refused` with Jira's reason, and the work item shows where it really is |
| `other_status_in_the_new_space` | `statuses` becomes `targetStatus`; required fields become `targetMandatoryFields`, with `adf` for rich text |
| `delete_only_what_was_named` | right before sending, Jira is asked for the sub-tasks. One that wasn't named gives a `Conflict` with the new list, and nothing is deleted; "Keep mine" stores the new list first. One that is gone doesn't matter |
| `delete_and_what_waits` | the other edits of that work item go away when it is gone; 404 while signed in is done; 403 brings it back with the reason |
| `children_of_a_deleted_parent` | after `Delete`, and after `compare_ids` removes a work item, its children are fetched again, because their `updated` stays the same |
| `archived_is_not_gone_for_good` | `Restore` brings it back without waiting for the next check |

- [x] **Step 2: Implement.** Between the question about sub-tasks and `DELETE` with `deleteSubtasks=true` there is still a moment in which someone can add one. Without sub-tasks, leave `deleteSubtasks` out, so Jira itself refuses then.

- [ ] **Step 3: Try it on the test site** in BFOB, where you may delete: each kind, moving to BFOA and back with a sub-task and a waiting comment, and a delete with a sub-task that `scripts/test-jira.sh` adds just before. Write what is new under "What Jira really does".

  Done on 2026-12-25 with `JIRST_LIFE=1` of the example `send_edits`: moving there and back with two sub-tasks and a waiting comment, with the answer lost, archiving and restoring. Not done: deleting through Jirst, because the agent's safety check stopped requests that delete. That part is only tested against the fake, so B35 has to try it.

- [ ] **Step 4: Run all tests. Commit:** `feat: pending edits for moving and deleting`.

---

### Task 4: Attachments (B31)

**Files:** Modify `crates/app/src/panel/{attachments,description}.rs`, `crates/app/src/edit/comment.rs`, `crates/app/src/editor/insert.rs`, `crates/app/src/create.rs`

**Interfaces:**
- Consumes: `AddFile`, `RemoveFile`, `Files::keep`, `new_mark`, `bring_along`, `RichTextEvent::{Files, Picture}`, `Files`, `safe_name`, `may_open`.
- Produces: `Shell::attach(&mut self, item: u64, files: Vec<PathBuf>, cx: &mut Context<Self>)`.

A file in a text that nobody saved yet has no edit. The local copy keeps it in the table `new_file`, by its mark: `Store::add_new_file(mark, &NewFile)`. Saving a text adds the edits for its marks by itself, so every editor can take files without knowing about uploads. `Store::file_is_kept` puts the copy in place of the original once that is made, because copying 100 MB takes too long for the screen. Sync tells how far a file is with `SyncEvent::Uploading { edit, percent }`.

Skills: `emil-gestures` for dropping, `emil-interaction-details`, `emil-break-ui`.

- [ ] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `drop_choose_paste` | files dropped on the panel, chosen with "Add attachment", and a picture or files pasted while no text field has the focus; a folder says "Jira doesn't take folders" |
| `where_it_lands` | while files are over the window, the panel says "Drop to attach to ABC-114", and an editor under the pointer "Drop to put it in the text" |
| `shows_at_once` | the file is in the list with its preview and "Uploading 40%", or "Waiting for a connection" |
| `odd_names` | characters that Jira forbids become `_`; a pasted picture is `image-20261224-214733.png` in local time |
| `picture_in_a_text` | pasted or dropped in the editor: it shows at its place at once, at most as wide as the text; saving before it is uploaded works; it is still there in a draft after a restart |
| `picture_from_another_work_item` | copied from one text and pasted in another: the picture shows and comes along; when its file is gone, its name |
| `files_of_a_new_one` | in the create dialog too, also as a picture in the description, and after a restart with the dialog in the bar, and when a refused one opens again; they go after the work item |
| `delete` | asks "Delete invoice.pdf?"; only for your own, or with permission for all; a picture that is used in the description says so |
| `list_and_grid` | the choice and the filter (All, Documents, Images, Videos) are remembered; the filter shows only when there are more than five |
| `more_actions` | "Download", "Copy link", "Delete", and "Rename in browser" |
| `download_all` | a new folder `ABC-114` in Downloads, or `ABC-114 (1)`; two files with one name become `name.pdf` and `name (1).pdf`; progress, "Stop", and at the end the folder opens; a file that fails is named, and the rest is there |

- [ ] **Step 2: Build it. Step 3: Try it on Windows** in BFOB: drop from Explorer, a screenshot with Win+Shift+S, a file of 90 MB with the network cut off halfway, a file named `naam é, 日本;x.png`, and download all.

- [ ] **Step 4: Commit:** `feat: upload and delete attachments`. Set F043 and F131 to `done`.

---

### Task 5: Links, child items and parent (B32)

**Files:** Create `crates/app/src/{table,item_picker}.rs`, `crates/app/src/edit/link.rs`, `crates/app/src/panel/{add,tables,web_links}.rs`. Modify `crates/app/src/panel/{links,children,parent,menu}.rs`

**Interfaces:**
- Consumes: `Link`, `Unlink`, `WebLink`, `RemoveWebLink`, `Shell::create`, `FieldEditor`, `search::{find_where, find_parents}`, `RefKind::LinkType`.
- Produces:
  - `ItemPicker::list(shell, look, asks, choose, window, cx)`: a list to search a work item by key, words or link. `look` says what can be chosen, usually with `search::find_where`. With `asks`, Jira is asked for a key that isn't here. `item_picker::draw` draws it. `Shell::choose_parent` is the one for a parent.
  - `ItemTable::new(name, window, cx)` and `show(setup, titles, rows, cx)`. A row is `ItemRow::new(facts, setup, names, time)`, with the fields that can be changed in `can`. It emits `ItemTableEvent`: open, edit, remove, or a new `Setup` (columns, widths and sort) for the screen to store.

Skills: `emil-forms-and-inputs`, `emil-component-design`, `emil-interaction-details`, `emil-fix-layout-shift`.

- [ ] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `add_a_link` | relation first, both directions of each type by their own name, the last used one chosen; then one or more work items by key, words or a pasted link; Enter adds |
| `not_itself_or_twice` | the work item itself and what is linked already in this way aren't offered |
| `create_linked` | "Create linked work item" opens the create dialog; the link is in `Start::then` on the new work item, and follows when it is made |
| `link_from_a_card` | "Link work item" is in `entries()`, so it is also in the menu of a card and in the palette |
| `unlink` | asks "Remove the link to ABC-3?"; both work items lose it at once |
| `web_link` | address and optional name; without a name the address shows; an address without `https://` gets it; opens in the browser; can be changed and removed |
| `web_links_offline` | the stored ones show, and new ones come in when the panel opens |
| `add_child` | "+ Child item": summary and work type, Enter adds and stays open; or choose an existing one, whose parent changes; for an epic the types of the level below, for others sub-tasks |
| `child_table` | five rows, then "Show all"; up to seven columns, chosen, sorted, moved and resized, per space and work type, remembered; the relation stays the first column for links |
| `edit_in_the_table` | status, priority, assignee and other fields that `can_edit`, without opening the child; time tracking not |
| `open_from_the_table` | a click on the key or summary opens it here, with "Back" |
| `parent_at_the_top` | "Add parent" or the parent's key; the picker offers one level up in the same or another space, but Jira refuses another space when one of the two is team-managed; "Remove parent"; not for a sub-task |
| `whole_branch` | `ABC-1 / ABC-90 / ABC-114` shows every level, and each opens |

- [ ] **Step 2: Build it. Step 3: Try it on Windows** in BFOA and BFOB, also a link between the two and a child of an epic with 200 children from `make_site`.

- [ ] **Step 4: Commit:** `feat: links, child items and parent`. Set F045, F046 and F047 to `done`.

---

### Task 6: Activity and logged time (B33)

**Files:** Create `crates/app/src/panel/{history,worklog}.rs`, `crates/app/src/edit/log_time.rs`. Modify `crates/app/src/panel/{activity,comments,menu}.rs`, `crates/app/src/{panel,palette,shortcuts}.rs`, `crates/core/src/search.rs`

**Interfaces:**
- Consumes: `Questions::history`, `Store::history`, `LogTime`, `EditTime`, `RemoveTime`, `duration`, `RichText`, `May`.
- Produces: `Typed::Key` of `search::read` with the comment or entry of the link, and `Shell::log_time(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>)`.
  `Part::link` gives the link to a comment or entry, and `activity::Deed` draws a line about something that someone did.

Learned from the test site:
- Jira's history has its own English names for the statuses of a site in another language, so a status goes by its id.
- Changing an entry of the work log is in the history as adding it once more. Deleting one gives a `WorklogId` and a `WorklogTimeSpent`.

Skills: `emil-design-foundations`, `emil-typography`, `emil-forms-and-inputs`.

- [ ] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `tabs` | All, Comments, History and Work log; Comments at first, then the one you used last |
| `history_in_words` | "Kim changed the status", with both values as lozenges; people, dates and durations in our own form; a long text shows what was added and removed; a field we don't know shows both texts |
| `history_offline` | what was fetched before, with when; otherwise "History needs a connection the first time" |
| `newest_or_oldest` | for All and for comments with the three orders of plan 3, remembered |
| `two_thousand_events` | "All" of a work item with 2,000 changes opens in under 100 ms and scrolls smoothly, because it shows 20 at a time |
| `log_time` | time spent, time left (worked out until you change it), date and time (now), description; "1,5h" shows "1h 30m" under it; the bar shows logged against estimate; `Q` opens it, as in Jira, and so does "Log time" in the palette |
| `change_an_entry` | your own, or all with permission; deleting asks what happens to the time left: give it back, keep it, or a number |
| `time_is_off` | without time tracking on the site, or without the field, there is no tab, no bar and no "Log time" |
| `reply` | "Reply" puts a comment under the newest one with a mention of the person, and says "Jira doesn't let other apps reply in a thread, so this will be a comment of its own", with "Reply in browser". |
| `comments_of_others` | edit and delete show with permission for all comments, and keep the author and the restriction |
| `copy_link` | to a comment (`?focusedCommentId=`) and to an entry (`?focusedWorklogId=`); such a link pasted in the palette opens the work item at that comment |
| `reactions` | the comment menu has "React in browser", which opens Jira at that comment |

- [ ] **Step 2: Build it. Step 3: Try it on Windows** in BFOA, and compare the times with what Jira's API gives back.

- [ ] **Step 4: Commit:** `feat: history and logged time`. Set F048, F049, F129, F135 and F136 to `done`.

---

### Task 7: Watch, vote, share and development (B34)

**Files:** Create `crates/app/src/edit/share.rs`. Modify `crates/app/src/panel/{people,development,menu}.rs`, `crates/app/src/shortcuts.rs`, `crates/core/src/development.rs`

**Interfaces:**
- Consumes: `Watch`, `Vote`, `Share`, `Questions::{watchers, voters, mentionable}`, `panel/menu.rs`, `development::read` of plan 6 task 1.
- Produces:

```rust
pub fn branch_name(key: &str, summary: &str) -> String;
```

Skills: `emil-ui-polish`, `emil-forms-and-inputs`, `emil-touch-and-accessibility`.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `watch` | the eye with a count, `W` turns it on and off, at once; with `VIEW_VOTERS_AND_WATCHERS` the list of people, with `MANAGE_WATCHERS` add and remove others |
| `vote` | "Add vote" and "Remove vote" in the menu, with the count and, with permission, who |
| `off_for_the_site` | `votingEnabled` or `watchingEnabled` false in `/rest/api/3/configuration` hides them |
| `share` | "Copy link" first, then people by name and a note; "Only people who use this site can get this"; afterwards "Sent to 2 people" only when Jira has it |
| `share_unsure` | after a lost connection "Jirst doesn't know if this was sent", with "Send again" and "Don't send" |
| `development_section` | "2 pull requests, merged", "1 branch"; a click opens the work item in the browser; with `VIEW_DEV_TOOLS` only; unreadable: "Development" with "Open in browser" |
| `git_command` | "Copy git command" gives `git checkout -b ABC-114-quote-preview`: letters, digits and `-`, at most 60 characters, without a `-` at the end, also for a Japanese summary |

- [x] **Step 2: Build it. Step 3: Try it on Windows** in BFOA. The test site has no development information, so that part is tested with made-up values only. Say so in the notes of the block.

- [x] **Step 4: Commit:** `feat: watch, vote, share and development`. Set F050, F051 and F062 to `done`.

---

### Task 8: Clone, move, archive and delete (B35)

**Files:** Create `crates/app/src/edit/{clone,move_item,remove}.rs`. Modify `crates/app/src/panel/{menu,top}.rs`, `crates/app/src/panel.rs`

**Interfaces:**
- Consumes: `add_chain`, `new_id`, `copy_fields`, `bring_along`, `Questions::pictures`, `Move`, `Archive`, `Restore`, `Delete`, `Questions::{statuses, create_form}`, `FieldEditor`.
- Produces: `Shell::{move_items, archive, delete}(&mut self, items: Vec<u64>, window, cx)`, for one or several work items, and `Shell::clone_item(&mut self, item: u64, window, cx)`.

The parent in "Move" is chosen with the parent field of `FieldEditor`, as in every other form. It searches the same way as `ItemPicker`.

Skills: `emil-forms-and-inputs`, `emil-surfaces`, `emil-interrupt-ui`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `clone` | the summary starts with "CLONE - ", and can be changed, with assignee and reporter; boxes for attachments, sub-tasks, links, comments and, for an epic, child items, only when there are any; the clone is linked with "clones" |
| `clone_in_order` | the edits are one chain: the work item, its link, then the chosen parts, with each cloned sub-task under the clone; made offline, it goes later; a refused part leaves the others alone and is named; closing Jirst halfway goes on after a restart |
| `pictures_in_a_clone` | a description and comments with pictures: their files go along through `bring_along`, also without the box for attachments, and a file never goes twice. Offline, `Questions::pictures` can't answer: a picture whose name fits exactly one attachment comes along, and the dialog says about the others "2 pictures only come along with a connection" before you clone |
| `comments_in_a_clone` | each starts with who wrote it and when, because they become yours; restricted comments and internal notes (`jsdPublic` false) are left out, and it says how many; in a service space there is no box for comments |
| `clone_what_fits` | fields that the create form doesn't have are named before you clone |
| `change_type` | the icon at the top lists the types; one whose workflow has the current status changes at once, any other, and a sub-task type, opens "Move" with the type filled in |
| `move` | space, type and, for a sub-task, the parent; then only the steps that are needed: a status for each one that isn't there, and required fields that are empty |
| `what_gets_lost` | before moving it names the fields, components and versions the new form doesn't have |
| `move_with_children` | "2 sub-tasks move along"; for an epic "Its 12 child items stay in ABC" |
| `while_moving` | "Moving to XYZ…" on the work item, which can be read but not changed until it is through or you stop a move that is still waiting; afterwards the panel shows the new key |
| `may_not_move` | without `MOVE_ISSUES` or `BULK_CHANGE`, "Move" isn't there, because Jira's API asks for both; "Move in browser" is there with only `MOVE_ISSUES` |
| `to_and_from_sub_task` | "Convert to work item" and "Convert to sub-task", both through "Move"; a work item with sub-tasks of its own can't become one, and says why |
| `delete` | "Delete" in the menu, the card's menu and the palette, with `DELETE_ISSUES`; says what is gone with it: each sub-task by key, and waiting changes; asks again when sub-tasks were added meanwhile; needs the word "Delete" typed; "Archive instead" when you may; afterwards the next card is selected |
| `archive` | with `ADMINISTER` only, and "Archive in browser" with only `ARCHIVE_ISSUES`; not for a sub-task by itself; the message has "Restore"; an archived one opened by its key shows a banner with "Restore" and can't be changed |
| `plan_without_archiving` | Jira's refusal shows with its reason, and the work item comes back |

- [x] **Step 2: Build it. Step 3: Try it on Windows** between BFOA and BFOB: clone with everything, move with a sub-task and another status, convert both ways, archive and restore in BFOA, delete in BFOB. Clone one with two pictures in its description. Count comments, files and links in Jira afterwards.

  Done on 2026-12-25 on the test site, and counted in Jira: a clone with three files, two pictures in its text, a link, a comment and a sub-task; a move with a sub-task and another status to BFOB and back; both ways of converting; archiving and restoring in BFOA; deleting one with a sub-task in BFOB. Not tried there: a move with a required field that is filled in while another one has a default, because no space of the test site has those.

  Different from this plan: a cloned sub-task or child item that misses a required field is named before you clone, and Jirst doesn't ask for it. "Move" can't say which sub-tasks get another status, so it says what happens to them.

- [x] **Step 4: Commit:** `feat: clone, move, archive and delete`. Set F052 to F055 to `done`.

---

### Task 9: Arrange fields and personal settings (B36)

**Files:** Create `crates/app/src/{settings,panel/pins}.rs`. Modify `crates/app/src/panel/fields.rs`, `crates/app/src/{shell,theme,shortcuts,palette}.rs`, `crates/core/src/{ask,details}.rs`

**Interfaces:**
- Consumes: `Questions::setting`, `Ask::set_setting`, the forms of plan 4.
- Produces: setting `app.fields.<space>.<work type>` = `{"pinned": [field ids in order]}` and `Shell::open_settings`.

Skills: `emil-gestures`, `emil-forms-and-inputs`, `emil-design-foundations`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `pin` | "Pin" in the menu of a field shows it at the top, also when empty, for every work item of that space and type; "Remove pin" puts it back; at most 50 |
| `reorder` | drag pinned fields, or "Move up" and "Move down"; other fields have no handle; Escape and a drop elsewhere change nothing |
| `starts_like_jira` | without pins: assignee, parent, priority, labels, sprint, due date, estimate and reporter are pinned; the first change stores the whole list; "Reset" brings this back |
| `hidden_fields_with_a_value` | a pinned field that is gone from the form disappears; a value is never hidden |
| `settings` | from the account menu and the palette: "Watch what I create or comment on" and "Email me about my own changes" from Jira; appearance and shortcuts from Jirst; a link to Jira for language, time zone and other emails |
| `setting_that_fails` | the switch goes back with the reason; offline the switches from Jira are off limits, with "Needs a connection" |
| `appearance` | light, dark or the system's, at once, also after a restart |

- [x] **Step 2: Build it.** `user.autowatch.disabled` is the opposite of the switch. When it isn't set, the switch shows "Your site decides" until you change it.

- [x] **Step 3: Try it on Windows** and put both settings of the test account back afterwards.

- [x] **Step 4: Commit:** `feat: arrange fields and personal settings`. Set F013 and F061 to `done`.

---

### Task 10: Service spaces and Confluence (B37)

This needs something only the owner can do: add Jira Service Management and Confluence to the test site. Both have a free plan. After that the block can start, once the blocks whose screens it changes are there. When part 2 was polished before it (B41), go through its own screens with the skills of plan 6 task 4 here.

**Files:** Create `crates/core/src/{service,permalink}.rs`. Modify `crates/core/src/{api,edits,store,ask,fake_jira,lib}.rs`, `crates/core/src/edits/send.rs`, `crates/app/src/panel/{comments,links,rich_text}.rs`, `crates/app/src/edit/{comment,form,clone}.rs`, `scripts/test-jira.sh`

**Interfaces:**
- Produces:

```rust
pub enum Change { /* as before, but AddComment with `to_customer: bool`, false for edits saved before */
    AddNote { text: String } }                                                   // an internal note
pub enum SiteLink { Item(String), Page { id: String }, Other }
pub fn read(url: &str, site: &SiteUrl) -> SiteLink;
pub trait Questions { /* as before */ fn page_title(&self, page: &str) -> Result<Option<String>, ApiError>;
    fn find_pages(&self, text: &str) -> Result<Vec<Page>, ApiError>; }
```

- [x] **Step 1: Find out how it really works**, and write it down here: which comments a customer sees after `POST /rest/api/3/issue/{id}/comment` and after `POST /rest/servicedeskapi/request/{key}/comment` with `public: false`; what `jsdPublic` says for both; what happens to `*`, `{` and `[` in the text of a note; what both do on a work item in a service space that isn't a request; whether changing a note with `PUT /comment/{id}` keeps it internal, and whether Atlassian documents a property that marks a comment as internal; and `GET /wiki/api/v2/pages/{id}` and `GET /wiki/rest/api/search?cql=` with our token. Let `test-jira.sh` take paths under `/wiki/` too.

Found on the test site on 2026-12-25:

- On a request, `POST /rest/api/3/issue/{id}/comment` makes a comment with `jsdPublic: true`, which the customer reads. The service API with `public: false` makes one with `jsdPublic: false`.
- Jira stores a property `sd.public.comment` on an internal note. Sending that property to Jira's own API also made an internal note, but neither API description has it, so ADR 0002 rules it out.
- `PUT /comment/{id}` on a note keeps it internal, with formatting. Changing a note is safe.
- A work item in a service space isn't always a request. Those without a request type give a 404 from the service API. Jira's own API works there and says `jsdPublic: true`, but no customer sees the work item. Work items made through Jira's API never get a request type, so a clone isn't a request either.
- A request has a value in the field with the schema `com.atlassian.servicedesk:vp-origin`. For the others the field is there and `null`.
- Jira reads the text of a note as its old markup. A `\` before `* _ - + ^ ~ ? { } [ ] ! | # ( )` keeps those as they are. `h1.`, `bq.`, `:D` and a `\` itself need a character without width. Addresses stay as they are. Several empty lines become one.
- `GET /wiki/api/v2/pages/{id}` gives the title, and a 404 for a page that isn't there. In the answers of the search, `content.title` is the plain title and the outer `title` is escaped for HTML. Short links (`/wiki/x/…`) hold no page id, so they stay an address.

- [x] **Step 2: Write the failing tests.** `ServiceSpace` of plan 4 stays on a request for every `AddComment` without `to_customer`. A request type that Jirst can't read counts as a request.

| Test | Asserts |
|---|---|
| `only_on_purpose` | `AddComment` to a request goes out only from "Reply to customer"; a flag, a comment on several and "Reply" there make an internal note. A clone isn't a request, so it gets normal comments, and internal notes stay behind |
| `edit_a_note` | goes through `PUT /comment/{id}`, and stays internal |
| `note_stays_inside` | `AddNote` only ever goes to `servicedeskapi` with `public: false`, also after "Try again", a restart and a lost connection |
| `note_that_shows` | when the fake gives a note back with `jsdPublic: true`, Jirst says "The customer can see your note on AB-1" at once, until someone closes it |
| `note_once` | notes take no properties: after a lost connection the same text, by you, with an id that wasn't there before the first try, counts as arrived, and Jirst warns when the customer can see it; "not there" counts only 2 minutes after the last try, also when Jira saves it a minute after a 504 |
| `choose_first` | "Add internal note" and "Reply to customer" are two buttons, as in Jira, with nothing chosen beforehand; the field has another colour and a line that says who can read it |
| `not_a_request` | on a work item that isn't a request there is one normal comment field |
| `note_is_plain` | the editor has no formatting for a note, and says why |
| `form_in_a_service_space` | the form of a transition can take a comment here too, with the same choice |
| `titles` | a link to a work item shows its key, summary and status from the local copy; one to a page of this site's Confluence shows its title, which is stored; without access or Confluence it stays an address |
| `link_a_page` | "Link Confluence page" searches by title and adds a web link; it is there only when the site has Confluence |
| `other_sites_are_left_alone` | no request goes to any other host |

- [x] **Step 3: Build it, try it on Windows** as an agent, and look at the request as a customer in the browser after each kind of comment. The test site has no customer account, so the service API's `public` was checked instead: false for notes, also after changing one, and true for replies.

- [x] **Step 4: Commit:** `feat: service comments and Confluence pages`. Set F037 and F063 to `done`.
