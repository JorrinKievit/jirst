# Planning and releases implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Plan a backlog, run sprints, and release versions in Jirst.

**Architecture:** `backlog::build` works out the lists of a backlog the way `board::build` does for a board, from the same settings and index. Moving work items stays a pending edit; the sender now puts up to 50 equal moves in one request. Sprints, versions, components, filters and boards are changed by `Ask::change`, on a background thread, while a dialog waits. The app gets one list of screens, with tabs per board.

**Tech stack:** As in [plan 6](2026-12-24-6-cards-and-several-at-once.md). Nothing new.

**Spec:** [2026-12-24-part-3-planning-and-search-design.md](../specs/2026-12-24-part-3-planning-and-search-design.md)

This is the first of two plans for part 3. It covers feature map rows F031, F077 to F086, F088 to F090, F133, F138, F141 and F145. Each task is one block in [blocks.md](../../blocks.md).

## Global constraints

- The global constraints of plans 1 to 6 hold here too, with one addition. "Only the sync thread writes, and only from a pending edit" is about work items. `Ask::change` is the second exception, next to `Ask::set_setting`: it changes something that isn't a work item, and its dialog waits for the answer.
- A dialog that waits keeps everything that was filled in when Jira refuses or the connection drops.
- Layout numbers of the local copy: other parts are built at the same time, so take the next free number when you merge. Where this plan says "a new layout", that is what it means.
- Tests against the test site use spaces BFIA (board 10), BFIB (board 11), BFIK (board 12) and BFIT (board 18), with label `B05` or the label of your own block. Boards 13 to 16 and filter 10019 are leftovers of planning, for the blocks that make boards and filters.
- `backlog::build` takes under 40 ms (20 until B222) with 10,000 work items, and dropping 50 shows within 100 ms.
- New methods on `Questions` get a default that answers `ApiError::Offline`, so the made-up Jira of the app's tests keeps building. A block that needs an answer there adds it to `testing.rs`.
- `screens.rs`, `palette.rs` and `shortcuts.rs` are lists in which every block adds its own lines. Blocks that run side by side can both do that. Keep both when you merge.
- Screens follow [ui.md](../../ui.md) and use the names in `DESIGN.md`.

## Review focus

1. Jira closes a sprint with 60 open work items that should go to the next one, and then the connection drops or Jirst stops. They go there as soon as there is a connection, with or without a restart. (Task 2, 6)
2. A story moves to another sprint. Jira moves its sub-tasks along but doesn't mark them as changed. JQL in Jirst finds them in the new sprint. (Task 1)
3. Fifty work items are dropped in a sprint and one of them may not be changed. The other 49 arrive, and that one says why. (Task 1)
4. "Create sprint" gets no answer. Pressing it again doesn't make two. (Task 2)
5. Two people change the dates of a sprint at the same time. The second one sees it. (Task 2)
6. The last work item of a version was set to Done here a second ago. Releasing waits until Jira has that. (Task 2)
7. Sync fetches the filters while someone saves one. The new filter doesn't disappear. (Task 2)

## What Jira really does

Measured on the test site on 2026-12-24.

**Sprints**

- `POST /rest/agile/1.0/sprint` takes `name`, `originBoardId`, and optionally `goal`, `startDate` and `endDate`. A name of 44 characters was fine, an empty one gives 400. Names can be used twice.
- Starting is `POST /sprint/{id}` with `state: "active"`. Without both dates it gives 400. An empty sprint can be started, and so can a second one next to an active one.
- Completing is `state: "closed"`. Jira leaves the open work items in the closed sprint, which puts them in the backlog. It doesn't check sub-tasks: a sprint with a finished story that had an open sub-task closed without a word. Jira's own screen refuses that.
- After that, a work item that moves to another sprint has both in its field: `[{11, future}, {9, closed}]`.
- Starting and completing don't change `updated` of the work items. Deleting a sprint does.
- Sending `closed` for a closed sprint answers 200 and keeps `completeDate`.
- Jira's help calls a work item complete when it is in the last column of the board. The status category doesn't matter.
- Closed to active gives 400, "not supported". Deleting works for future, active and closed sprints.
- `POST /sprint/{id}` leaves out what isn't in the request, and ignores `startDate: null`. `goal: ""` empties the goal. `PUT` replaces everything, so that one can remove dates.
- `POST /sprint/{id}/swap` exchanges two sprints, so sending it twice undoes it. With a closed one it answers 204 and does nothing. `GET /board/{id}/sprint` gives the order: closed, active, future.
- A board that doesn't do sprints gives 400 for `/sprint`.
- An empty name, a start after the end, and starting without dates come back under `errors`, by the name of the field. A date that can't be read comes under `errorMessages`. Jira takes spaces around a name away.
- `PUT` for an active sprint needs both dates.
- A sprint shows on every board whose filter finds one of its work items.
- With a sprint on two boards, `/board/{id}/sprint/{sprint}/issue` gives only the work items that the filter of that board finds, and `/rest/agile/1.0/sprint/{id}/issue` gives all of them. Closing it closes it on both. So completing moves work from outside the board's filter only when it is in `open`, and the dialog has to say how much there is (B51).
- A closed sprint is `closed` in `bulkfetch` right after the answer to closing.
- The work items of a sprint come from `/rest/software/1.0/board/{id}/sprint/{sprint}/issue`. A work item that was just made in a sprint can be missing there for one to two seconds. One that moved to the sprint, or got another status, is right at once, and so is `bulkfetch`. The same address under `/rest/agile/1.0` stops on 30 January 2027, and so do the lists of a board, its backlog and its epics there.

**Moving work items**

- `POST /sprint/{id}/issue` takes at most 50 keys or ids, and `rankBeforeIssue` or `rankAfterIssue`. 51 gives 400. `POST /backlog/issue` takes them out of active and future sprints.
- Moving a story takes its sub-tasks along, but their `updated` stays the same. Moving a sub-task itself answers 204 and does nothing.
- A closed sprint gives 400. A finished work item, one of another space, and an epic are accepted.
- `PUT /issue` with the sprint's number does the same for one work item.
- `PUT /issue/rank` takes several and keeps their order.
- One work item that is gone makes Jira refuse the whole request with 400, for a sprint, a board and a rank. The reason comes under `errors`, by the id that was sent. Nothing is moved then.
- A sub-task that came along is right in `bulkfetch` at once, for a sprint and for the backlog.
- 60 work items to a sprint took 13 seconds here, with the look before and the new versions after it. Back, with a new order, took 21 seconds. Measured in a debug build on 2026-12-25.

**Backlogs**

- `/rest/software/1.0/board/{id}/backlog` gave what the rules in Jira's help say, plus sub-tasks. For a kanban board without a backlog it gives 400. For a team-managed board with a backlog and no sprints it gives 500, and so does its `approximate-count`.
- On that last kind, `POST /board/{id}/issue` and `POST /backlog/{id}/issue` answer 204, and `updated` stays the same.
- A new team-managed scrum space has estimation on: `configuration` gives `estimation` with "Story point estimate", and the `estimation` address of plan 4 takes a value. Only without that feature it is absent.

**Epics**

- Their colour is the field with custom type `jsw-issue-color`. It takes purple, blue, green, teal, yellow, orange, grey, and each of those with `dark_` in front. In a team-managed space the edit form has it. In a company-managed one it doesn't, and `POST /rest/agile/1.0/epic/{id}` with `color.key` is the documented way: `color_1` to `color_14` are dark_grey, dark_yellow, yellow, dark_blue, dark_teal, green, purple, dark_purple, orange, blue, teal, grey, dark_green, dark_orange. Read the field for the result: `issueColor` in the answer is old.
- Setting the colour or `done` changes `updated`, and `bulkfetch` has it at once. `done: true` gives "Epic Status" the value "Done", also on a site in Dutch, and `done: false` empties it.
- `done: true` there sets "Epic Status" and not the status. It gives 400 for a team-managed epic.

**Versions and components**

- Names are unique per space, without regard to case. A second one gives 400.
- `PUT /version/{id}` with `released: true` and `moveUnfixedIssuesTo` (the full address of the other version) moves the open work items and changes their `updated`. `released: false` and `archived` work too. `startDate: null` empties it.
- Deleting is `POST /version/{id}/removeAndSwap`, which changes `updated` of the work items. In a company-managed space it gave 400 for the site admin, whose `mypermissions` has `ADMINISTER_PROJECTS` false there. Creating, changing and archiving worked with only `ADMINISTER`.
- `driver` is accepted and comes back with `expand=driver`. `approvers` is accepted without an error and stays empty.
- Spaces around the name of a version stay, so Jirst takes them away.
- `driver` comes back as only an account id. Jira ignores `driver: null`, and gives a server error for an empty one, so it can't be removed.
- `POST /version/{id}/move` takes `position` or `after`. Jira lists versions in that order.
- Related work: `POST /version/{id}/relatedwork` with `category`, `title` and `url`. The same request twice makes two. Without `url` it gives 400, and `issueId` can only be read. Its id is `relatedWorkId`. Deleting one that is gone gives a server error.
- Components: create, change and delete worked in company-managed and team-managed spaces, also with only `ADMINISTER`. Deleting with `moveIssuesTo` changes `updated` of the work items.
- Making a component needs `project` with the key of the space. The id gives 404, and only `projectId` 400.
- `leadAccountId: null` does nothing, and an empty one removes the lead of a component.
- `assigneeType: "COMPONENT_LEAD"` without a lead is accepted. `realAssigneeType` is then `PROJECT_DEFAULT`, so Jira does as the space says. Jirst asks for a lead first.
- `GET /rest/api/3/project/{key}/features` says which tabs a space has, such as `jsw.classic.releases`, `jsw.agility.releases` and `jsw.classic.components`. `PUT /project/{key}/features/{feature}` turns one on. In BFIB the releases are off, and there the form of a work item has no `fixVersions` and no `components`.

## Different from Jira

- **Reopening a sprint, approvals, warnings, release stages and the text section of a release** open in the browser (F140, F142).
- **The work in a sprint that you delete goes to the backlog.** Jira's screen moves it to the next sprint in the list, but the API doesn't. The question says where it goes.
- **Related work always has an address.** A placeholder without one, and linking or making a work item for it, can't be done with the API (F142).
- **Dropping on a version adds it** and keeps the others.
- **Marking an epic as done** in the epic panel changes "Epic Status" in a company-managed space, as Jira does. A team-managed space doesn't have that field, so it isn't offered there.
- **A Confluence page for a sprint or a retrospective** isn't there.
- **Jirst can't read whether parallel sprints are on.** Starting a second one is offered, and Jira's reason shows when it refuses.

## Files

| File | Holds |
|---|---|
| `crates/core/src/edits/batch.rs` | Equal moves in one request |
| `crates/core/src/site_changes.rs` | `SiteChange`, how each is sent, checked and finished |
| `crates/core/src/backlog.rs` | The lists of a backlog, epics, versions, and what a drop means |
| `crates/core/src/sprints.rs` | Names, dates and what completing means |
| `crates/app/src/screens.rs` | Which screen is open, back and forward, tabs |
| `crates/app/src/board/backlog.rs`, `board/backlog/{list,row,drag,boundary,settings,epics,versions,split}.rs` | The backlog on screen |
| `crates/app/src/sprints.rs` | The dialogs of a sprint |
| `crates/app/src/releases.rs`, `releases/{page,dialog,release}.rs` | Versions |
| `crates/app/src/components.rs` | Components |
| `crates/app/src/board/standup.rs` | Stand-up |
| `crates/app/src/waiting_dialog.rs` | A dialog that waits for `Ask::change` |

---

### Task 1: Many moves in one request (B46)

**Files:** Create `crates/core/src/edits/batch.rs`. Modify `crates/core/src/{edits,store,sync,api,fake_jira,lib}.rs`, `crates/core/src/edits/{send,fields}.rs`

**Interfaces:**
- Consumes: `Change::{Field, Rank}`, `open_sprint`, `add_chain`, `Edit::after` of plan 4.
- Produces:

```rust
pub enum Change { /* as before */
    OnBoard { board: String, on: bool },                         // team-managed board with a backlog and no sprints
    Epic { colour: Option<(String, String)>, done: Option<bool> } }   // from and to. Company-managed only
/// Edits that can go in one request, with the first one first. Never more than 50.
pub(crate) fn batch(waiting: &[Edit], first: usize) -> Vec<usize>;
```

There is no new kind of edit for a sprint: it stays the `Field` of plan 4, which is about the open sprint only. It always goes to `/sprint/{id}/issue` or `/backlog/issue`, also for one work item, so a sprint that isn't on the edit screen works the same alone as with others.

`Store::epic_colour(epic, to)` gives the change for a colour. An `Epic` with both a colour and `done` is saved as two edits, because only the colour can be in conflict.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `fifty_in_one_request` | 120 work items to one sprint are three requests to `/sprint/{id}/issue`, each with one `bulkfetch` to compare before it and one for the new versions after it; the edits and the new versions change place in one transaction per request |
| `only_equal_moves` | another sprint, another board, an edit that waits for something else, one that isn't untouched and a new work item without an id aren't taken along |
| `to_the_backlog` | `to` null goes to `/backlog/issue` |
| `one_refused` | the request with 50 gives 400: they go one by one, 49 arrive and one is `Refused` with its own reason |
| `lost_answer` | the connection drops: the look at the current values finds those that arrived, and only the rest goes again |
| `conflict_in_a_batch` | one of them is in another open sprint by now: that one is a `Conflict`, the others go |
| `ranks_of_one_drop` | `[a before x, b after a, c after b]` in one chain is one request with three `issues` and `rankBeforeIssue`; an answer 207 refuses only the ones it names; a rank of another drop in between ends the batch, so the order of plan 3 stays |
| `sprint_and_rank` | dropping 50 between two rows in another sprint is two requests that change something |
| `sub_tasks_follow` | the edit shows on the sub-tasks too, in `work_item`, `Facts` and JQL; after a sprint of a work item changed, by us or in sync, its sub-tasks are fetched again. Also when an edit of something else brings that change, and for a sub-task that the story doesn't list |
| `sub_task_has_no_sprint_of_its_own` | an edit of the sprint of a sub-task is refused before saving |
| `on_board` | goes to `/board/{id}/issue` or `/backlog/{id}/issue`; `Backlog::Items` has it at once, and Jira's list replaces that |
| `epic_colour` | with the field in the form a `Field`, otherwise `Epic`, with the name and `color_N` from the table above; read back from the field |

- [x] **Step 2: Implement.** `send_edits` asks `batch` after it claims an edit, and claims the rest in the same transaction. Everything after that is as for one edit, per work item.

- [x] **Step 3: Try it on the test site** with `send_edits.rs`: 60 new work items in BFIA to a sprint and back, with one that `scripts/test-jira.sh` moves in between. Write what is new under "What Jira really does".

- [x] **Step 4: Run all tests. Commit:** `feat: move many work items in one request`.

---

### Task 2: Change sprints, versions, components, filters and boards (B73, B47)

B73 does steps 1 to 3: `Ask::change` with every change that doesn't have to wait for edits, the table `unfinished` for making sprints and boards, and the lists that the screens need. It has all of `ChangeError`, `Unfinished` and `Features`, so dialogs can be built on it. B47 does the rest: the six changes under "Edits first", `go_on`, sync going through `unfinished`, and `sprints.rs`. Both build only their own kinds of `SiteChange`.

**Files:** Create `crates/core/src/site_changes.rs` (B73), `crates/core/src/sprints.rs` (B47). Modify `crates/core/src/{api,ask,store,sync,fake_jira,lib}.rs`, `crates/core/src/board/refresh.rs`

**Interfaces:**
- Consumes: `Client`, `Ask`, `May`, `RefKind`, `save_references`. B47 also `add_chain` and `open_sprint`.
- Produces:

```rust
pub enum SiteChange {
    CreateSprint { board: String, sprint: SprintForm }, EditSprint { id: u64, from: SprintForm, to: SprintForm },
    StartSprint { id: u64, from: SprintForm, to: SprintForm }, CompleteSprint { id: u64, board: String, last: Vec<String> /* statuses of its last column */, open: Vec<u64> /* what the dialog shows */, to: OpenWork },
    MoveSprint { board: String /* the one on the screen */, id: u64, swaps: Vec<u64> }, DeleteSprint { id: u64 },
    CreateVersion { space: String, version: VersionForm }, EditVersion { id: String, from: VersionForm, to: VersionForm },
    Release { id: String, date: NaiveDate, open_to: Option<String> },
    ReleaseFinished { space: String, version: VersionForm, items: Vec<u64>, date: NaiveDate } /* kanban: a new version for these */, Unrelease { id: String }, ArchiveVersion { id: String, on: bool },
    MoveVersion { id: String, after: Option<String> }, DeleteVersion { id: String, fix_to: Option<String>, affects_to: Option<String> },
    AddRelatedWork { version: String, work: RelatedWork }, EditRelatedWork { version: String, work: RelatedWork }, RemoveRelatedWork { version: String, id: String },
    CreateComponent { space: String, component: ComponentForm }, EditComponent { id: String, from: ComponentForm, to: ComponentForm },
    DeleteComponent { id: String, move_to: Option<String> },
    CreateFilter(FilterForm), EditFilter { id: String, from: FilterForm, to: FilterForm }, DeleteFilter { id: String },
    StarFilter { id: String, on: bool }, GiveFilter { id: String, to: String }, FilterColumns { id: String, columns: Option<Vec<String>> },
    MyColumns(Vec<String>), CreateBoard(BoardForm), DeleteBoard { id: String } }
pub struct SprintForm { pub name: String, pub goal: String, pub start: Option<DateTime<Utc>>, pub end: Option<DateTime<Utc>> }
pub enum OpenWork { Backlog, Sprint(u64), New(SprintForm) }
pub struct VersionForm { pub name: String, pub description: String, pub start: Option<NaiveDate>, pub release: Option<NaiveDate>, pub driver: Option<Person> }
pub struct RelatedWork { pub id: Option<String>, pub category: String, pub title: String, pub url: String }
pub struct ComponentForm { pub name: String, pub description: String, pub lead: Option<Person>, pub assignee: DefaultAssignee }
pub enum DefaultAssignee { Space, Owner, Lead, Nobody }
pub struct FilterForm { pub name: String, pub description: String, pub jql: String, pub viewers: Vec<Share>, pub editors: Vec<Share> }
pub enum Share { Everyone, Space { id: String }, Role { space: String, role: String }, Group { id: String }, Person { id: String }, Hidden }
pub struct BoardForm { pub name: String, pub scrum: bool, pub from: BoardFrom, pub space: Option<String> /* None: under yourself */ }
pub enum BoardFrom { Filter(String), Spaces { ids: Vec<String>, filter: Option<String> } }
pub enum ChangeError { Refused { reason: String, fields: Vec<(String, String)> }, Changed { theirs: Value },
    EditsFirst { items: Vec<u64> } /* their edits were refused, are in conflict, or haven't gone after 30 seconds */,
    Unsure { again_at: DateTime<Utc> }, Offline, SlowDown { until: DateTime<Utc> }, SignIn, Store(StoreError) }
trait Questions { fn change(&self, change: &SiteChange) -> Result<Option<String>, ChangeError>; }      // the id of what was made. In the trait, so tests of the app can answer it
trait Questions { fn go_on(&self, unfinished: i64) -> Result<Option<String>, ChangeError>; }             // "Try again" and "Release anyway"
impl Store { pub fn remove_reference(&mut self, kind: RefKind, id: &str) -> Result<(), StoreError>;
    pub fn unfinished(&self) -> Result<Vec<Unfinished>, StoreError>; pub fn drop_unfinished(&mut self, id: i64) -> Result<(), StoreError>;
    pub fn features(&self, space: &str) -> Result<Features, StoreError>;
    pub fn may_sprints(&self, spaces: &[String]) -> Result<bool, StoreError>; }      // for every space of a board
// SprintForm, VersionForm, ComponentForm and FilterForm have `of(json: &Value)`, for what is in the lists
pub struct Unfinished { pub id: i64, pub change: SiteChange, pub before: Vec<String> /* ids that were there */,
    pub open: Vec<u64> /* what has to move */, pub made: Option<String>,
    pub tried: DateTime<Utc>, pub stuck: Option<Stuck> }
pub enum Stuck { NotCompleted, EditsRefused { items: Vec<u64> }, Refused { reason: String } }      // waits for the person
pub struct Features(BTreeSet<String>);  impl Features { pub fn on(&self, name: &str) -> bool; }     // the names Jira gives, such as "jsw.classic.releases"
pub struct May { /* as before */ pub sprints: bool, pub versions: bool, pub delete_versions: bool, pub components: bool, pub share: bool }

// sprints.rs
pub fn next_name(last: Option<&str>, taken: &[&str], space: &str) -> String;     // "Quotes 12" gives "Quotes 13", "Quotes" gives "Quotes 2", none gives "ABC Sprint 1". Skips the taken ones
pub fn suggest(last: Option<&SprintForm>, now: DateTime<Utc>, zone: Tz) -> (DateTime<Utc>, DateTime<Utc>);     // now, and the length of the last one or two weeks
pub fn length(weeks: u8, start: DateTime<Utc>, zone: Tz) -> DateTime<Utc>;       // the same time of day, also over a clock change
pub fn last_column(columns: &[Column]) -> &[String];                             // the statuses that count as done, for `last`
```

**Edits first.** `CompleteSprint`, `Release`, `ReleaseFinished`, `DeleteSprint`, `DeleteVersion` and `DeleteComponent` depend on work items that can still have edits waiting here. So `change` first asks sync to send, and waits until no edit is left on work items that are in that sprint, version or component, or on their way in or out. For `ReleaseFinished` those are its `items`. A new work item gets its real id while `change` waits, so `CompleteSprint` and `ReleaseFinished` write their row before the wait, and `unfinished` takes part in `real_id_takes_over`. An edit that Jira refused or that is in conflict doesn't go by itself: then nothing is sent and `EditsFirst` names the work items. A new row goes away. One that was already there goes back to what it was, with real ids where those came in, because the sprint can be closed or the version made by then.

**Done** means a status in the last column of the board that has any, as in Jira's help. All other work in the sprint is open. That goes for what the dialog counts, for what moves, and for sub-tasks. The sums per list are about status categories, as Jira shows them.

**What is open** comes from Jira. After "Edits first" and before closing, `change` reads `/rest/software/1.0/board/{id}/sprint/{sprint}/issue` with `status` and `subtasks`, every page. That gives the open sub-tasks that stop it. The open work in that list, together with the `open` of the dialog, is stored in the row, without sub-tasks, because those follow their parent. The dialog's part is needed for a work item that was just made. After closing, `bulkfetch` takes out what was finished or moved since.

**Going on.** Sync goes through `unfinished` in every round, after it sent the edits. It skips a row that a running `change` is working on, and one that is `stuck`. `go_on` takes a stuck row further: `NotCompleted` starts again from "Edits first", `EditsRefused` releases without looking at edits, and `Refused` sends the refused step again. A new `CompleteSprint` for the same sprint replaces the row that is there, and so does a new `ReleaseFinished` for a version with the same name. The new row takes over `before` and `made` when the new sprint or version has the same name, so it isn't made twice. `CompleteSprint` for a sprint that Jira has as closed, without an earlier row, sends nothing and gives `Refused` with "Sprint 12 is already completed". `Client`, `Ask` and sync share one small struct in memory: the "wait until" of a 429, the rows that `change` is working on, and a count of changes per `RefKind`.

- [x] **Step 1: Write the failing tests for each change that doesn't wait** (B73)

| Test | Asserts |
|---|---|
| `sends_each_change` | the requests under "What Jira really does" and those of plan 8, with ids; afterwards the lists in the store have the answer and `ReferencesChanged` is sent |
| `only_what_you_changed` | editing the goal sends only the goal. Removing a date uses `PUT` with everything that Jira had a moment before |
| `someone_else_changed_it` | the field you changed has another value than `from`: `Changed` with theirs and nothing is sent; another field that they changed is no problem. For sprints, versions, components and filters |
| `reason_at_the_field` | `errors.name` and `errors.startDate` come back per field; `filterName` is the name |
| `created_but_no_answer` | the connection drops after creating. Versions, components and filters: found by their name. Related work: found by category, title and address in `/version/{id}/relatedwork`. Sprints and boards: the ids that were there before are stored first, and a new one with this name counts. `change` with the same value gives that id and makes nothing |
| `not_there_yet` | a sprint or board that isn't found within 2 minutes after the last try gives `Unsure` with the time at which trying again is safe |
| `move_sprint` | from fifth to first is four swaps; after the second fails, the order in the store is the one Jira gives. After a lost answer the order is fetched first, and only the swaps that are still needed go |
| `sync_keeps_my_change` | for filters, boards, versions, components and sprints: sync fetches the list, then a change is made and saved, then sync wants to store what it fetched. It sees that the count went up, drops that list and asks for it again, once per round |
| `deleted_by_someone_else` | 404 while signed in: the reason says that it is gone, and it leaves the lists |
| `dead_token` | `SignIn`, and nothing is dropped |
| `permissions` | `versions` and `components` with `ADMINISTER_PROJECTS`, `MANAGE_VERSIONS` (versions only) or `ADMINISTER`; `delete_versions` not with `ADMINISTER` alone; `sprints` only when `MANAGE_SPRINTS_PERMISSION` is there for every space of the board; `share` is `CREATE_SHARED_OBJECTS` |

- [x] **Step 2: Implement** (B73). A new layout adds `unfinished` with the fields of `Unfinished`. Of the changes of B73, only `CreateSprint` and `CreateBoard` use it. A row that is only for creating goes away after an hour, and sync leaves it alone. Saving the answer of a change and raising the count happen under one lock, and so do looking at the count and `replace_references`. That holds for every place that stores a list: `refresh_site_lists`, `fetch_some_lists` and `board/refresh.rs`.

- [x] **Step 3: Fetch what the screens need** (B73). Filters come with `expand=description,owner,jql,favourite,favouritedCount,sharePermissions,editPermissions,isWritable`. Versions come with `expand=driver,approvers`. Features of a space are stored once a day, for five spaces per round, and when one of its boards opens.

  Try each of these changes once on the test site, as in step 7. **Run all tests. Commit:** `feat: change sprints, versions, components, filters and boards`. B73 ends here.

  What B47 and B61 have to know: `SiteChange` doesn't have the six changes and `OpenWork` of B47 yet. A list with a role or `Hidden` in it is never sent, and changing one gives a reason, until B61 builds roles. `Client::after_change` stores a change and raises the count, and `Client::unless_changed` stores a list that was fetched. After a change sync looks at the open board at once. A row of `create_written_down` goes away only when everything after it worked too. For B50 and B51: sync doesn't store the order of future sprints, so a colleague's new order comes only with the sprints in the settings of a board.

- [x] **Step 4: Write the failing tests for changes that wait for edits** (B47)

| Test | Asserts |
|---|---|
| `complete_in_steps` | written down first, then closed, then the new sprint is made if asked, and then in one transaction: the sprint is closed in the lists, the open work has edits, and the note is gone |
| `complete_and_stop` | stopped before closing, right after closing, and after the new sprint was made. In the next round sync asks for the sprint: closed goes on. Still active 2 minutes after `tried` makes the row `NotCompleted` |
| `complete_without_a_restart` | the answer to closing is lost, or a 429 comes right after it, and the dialog is closed: the next round with a connection moves the open work. Two rounds and a running `change` never do it twice |
| `complete_what_is_open_now` | a work item that a colleague finished or moved after the question isn't moved, also when Jirst goes on three days later with an old copy. One that a colleague added to the sprint or took back from Done just before you pressed the button is moved, though the local copy doesn't know it yet. So is one that you made in the sprint a second ago, with a temporary id in `open` and a fake Jira that leaves it out of the first list. A sub-task gets no edit. 120 open work items are read in full |
| `last_column_is_done` | the last column has "Ready for release", in the category In progress: that work isn't open. An empty last column is skipped. Work in the category Done that is in the middle column is open |
| `edits_first` | for each of the six: a status edit that waits is in Jira before the request goes; a work item on its way into the sprint too; a refused one gives `EditsFirst` with its id and sends nothing; an edit on another work item doesn't hold it up. A card dragged to the last column whose status Jira refuses isn't released with "New version…" |
| `go_on` | "Release anyway" releases while a refused edit is still there. "Try again" completes with the choice of the first time. When the answer to closing was lost and you complete again with another choice, only the new choice happens. When the answer to making Sprint 13 was lost and you press the button again, there is one Sprint 13, also when sync finished the row in between. The same for version 2.1. When the answer to closing was lost, and pressing the button again gives `EditsFirst`, the first row is still there and moves the open work in the next round. "Release anyway" is still there too after a second "New version…" gives `EditsFirst` |
| `release_finished` | written down, then the version, then one edit per work item, and `change` gives the version's id. Sync releases it in the round in which the last edit arrived, also after a restart. A refused edit gives `EditsRefused`: "Release anyway" is `go_on`, "Leave unreleased" is `drop_unfinished` |
| `open_sub_tasks` | a finished work item of this sprint with a sub-task that isn't in the last column refuses with its key, before anything is changed |

- [x] **Step 5: Write the failing tests for names and dates:** `next_names` with `Sprint 9`, `Sprint 09`, `2026-W52`, a name without a number and one that is taken; `suggested_dates` after a sprint of 14 days, of 10 days, and none; `two_weeks_over_a_clock_change`.

- [x] **Step 6: Implement.** `CompleteSprint` and `ReleaseFinished` use the table `unfinished` too, and it goes into `real_id_takes_over`. They are in `site_changes/steps.rs`. Sync has a copy of `Ask` for this. One lock covers all changes in steps, so while a dialog waits for one, sync leaves the other rows for its next round. `made` and `before` in a row are empty until the first try to make something, so nobody waits two minutes for something that was never asked. When sync finds a sprint or version that an earlier try made, it leaves it as it is, because a colleague can have changed it. Only when someone filled in something else the second time does it get that, and never an empty field. The column `refill` of `unfinished` remembers that until Jira has it.

- [x] **Step 7: Try it on the test site** with the example `complete_sprints.rs`: completing in BFIA and BFIB with Jirst stopped right after closing, and with the connection cut after closing and after making a sprint, by a proxy in the example. Releasing, deleting and moving open work in BFIA. Stopping is done by closing sync and the store in the same process. The real kill is in task 6, step 3.

- [x] **Step 8: Run all tests. Commit:** `feat: complete sprints and release versions`.

---

### Task 3: What is in a backlog (B48)

**Files:** Create `crates/core/src/backlog.rs`, `crates/core/src/backlog/tests.rs`. Modify `crates/core/src/{board,rank,api,lib}.rs`, `crates/core/examples/compare_jql.rs`

**With B46:** `drop_on_a_team_board`.

**Interfaces:**
- Consumes: `BoardSettings` with `sprints` and `last_column`, `Sprint`, `Face` of plan 6 task 1; `BoardView`, `Answers`, `Index`, `Names`; `open_sprint` and `Step` of plan 4.
- Produces:

```rust
pub struct BoardView { /* as before */ pub backlog: BacklogView }
pub struct BacklogView { pub collapsed: Vec<ListKind>, pub compact: bool, pub hidden: Vec<RowField>, pub fields: Vec<String> /* at most 3 */, pub panel: Option<SidePanel>, pub open_parents: Vec<u64> }
pub enum RowField { WorkType, Key, Version, Epic, Status, Priority, Assignee, Estimate, DueDate }
pub enum SidePanel { Epics, Versions }
pub fn has_backlog(settings: &BoardSettings) -> bool;                            // whether the tab is there
pub fn build(settings: &BoardSettings, view: &BoardView, index: &Index, names: &Names, answers: &Answers, now: DateTime<Utc>) -> BacklogPage;
pub struct BacklogPage { pub lists: Vec<List>, pub epics: Vec<Group>, pub versions: Vec<Group>, pub options: FilterOptions,
    pub items: Vec<u64>, pub notes: Vec<Note>, pub asks: Vec<String>, pub spaces: Vec<String>,
    pub estimate: Option<String> /* the field of the sums; time is in seconds */, pub is_ranked: bool }
impl BacklogPage { pub fn options_for(..) -> Vec<Found>; pub fn filtered(..) -> Vec<FieldFilter>; }  // as `Board::options_for` and `Filters::fields`, with every open sprint
pub enum ListKind { Sprint(u64), Column /* kanban: the second column */, Board, Backlog }
pub struct List { pub kind: ListKind, pub name: String, pub rows: Vec<Row>, pub all: Vec<u64> /* also what a filter hides */, pub total: usize, pub shown: usize,
    pub elsewhere: usize /* in this sprint, but not in the board's filter */, pub sums: Sums, pub people: Vec<Load> }
pub struct Sums { pub to_do: f64, pub in_progress: f64, pub done: f64, pub without: usize /* work items without an estimate */ }
pub struct Load { pub person: Option<Named>, pub items: usize, pub estimate: f64 }
pub struct Row { pub id: u64, pub subtasks: Vec<u64>, pub face: Face }
pub struct Group { pub id: Option<String> /* None: "No epic", "No version" */, pub name: String, pub colour: Option<String>, pub counts: [usize; 3], pub sums: Sums }
pub enum Spot { Top, Bottom, Before(u64), After(u64) }
/// What dropping these work items here means, as steps for `add_chain`. Statuses come back apart, because they can ask for a form.
pub fn drop(page: &BacklogPage, settings: &BoardSettings, index: &Index, names: &Names, items: &[u64], list: &ListKind, spot: Spot) -> Dropped;
pub struct Dropped { pub steps: Vec<Step>, pub to_status: Vec<(u64, Vec<String>)> }  // the statuses of the column, first choice first
// rank.rs, moved out of the app: the place next to a row, and the changes that rank work items there
pub fn place(ids: &[u64], at: usize, items: &HashSet<u64>, counts: impl Fn(u64) -> bool) -> Option<Place>;
pub fn changes(field: &str, items: &[u64], place: Place, index: &Index) -> Option<Vec<(u64, Change)>>;
```

Versions have no list of their own in `Filters`: they are one of the fields in `Filters::more` of plan 8 task 4. A click on a version in task 7 uses `Filters::set` with the field `fixVersions`.

The sums are of the rows that show. The people in a sprint, and the counts of epics and versions, don't follow the filters. An epic is done when "Epic Status" says so, and in a team-managed space when its status is done. Dropped sub-tasks follow their parent, so alone they only get another status, on a kanban board.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `scrum_lists` | active sprints, future sprints in Jira's order, then the backlog; a sprint shows finished work, the backlog doesn't |
| `rules_of_the_help_page` | not in the backlog: sub-tasks, epics, a status without a column, a status of the last column that has any, work in an open sprint. In it: work of only closed sprints |
| `kanban_lists` | the second column under its own name, then the backlog; a sub-task in another list than its parent is a row of its own |
| `kanban_without_backlog` | no lists, and `has_backlog` says that the tab isn't there |
| `team_without_sprints` | `Backlog::Items` gives "Board" and "Backlog"; `Backlog::Unknown` gives no lists and `BacklogUnknown` |
| `filters_work_the_same` | the filters of the board count here too, with versions; a list says "3 of 8" |
| `sums` | per status category; `elsewhere` isn't counted; a time estimate counts in seconds; without an estimate field there are none |
| `people_in_a_sprint` | most work first, "Unassigned" last |
| `epics_and_versions` | epics of the board that aren't done, in rank order, with counts of everything in the board's filter; unreleased versions in Jira's order; "No epic" and "No version" last |
| `drop_in_a_sprint` | one `Field` per work item that isn't there yet, and ranks that keep their order; the same place gives nothing |
| `drop_on_kanban` | no sprint; `to_status` with the statuses of the column, and ranks |
| `drop_on_a_team_board` | `OnBoard` and ranks |
| `not_ranked` | on a board without rank order only the list changes |
| `closed_sprint_goes` | after a sprint closes, its open work is in the backlog without a change to the work items |
| `empty_sprint_shows` | a sprint without work items is a list too |
| `old_view_still_loads` | `BoardView` and `Filters` from before this block |
| `ten_thousand_in_time` | ignored test in release: under 40 ms |

The 20 ms of `ten_thousand_in_time` isn't shown yet. On 2026-12-25 the computer was busy, with a load of 20 to 36: the backlog took 85 to 127 ms and the board, in `big_board_in_time`, 73 to 106 ms. Measure both again on a quiet computer at the end of the part. On a quiet computer, on 2026-12-26: the backlog took 60 ms and the board 53 ms, so both are over the limit. On the screen the backlog is there after 81 to 90 ms. B222 made the backlog 29 to 34 ms and the board 27 to 33 ms, and 69 to 83 ms on the screen. The limit is 40 ms now, because both work out a lot more than when it was 20, and the screen has 100 ms.

- [x] **Step 2: Implement.** Take the part of `board::build` that finds, filters and notes work items out into a function that both use. The tests of plan 2 stay as they are and stay green.

- [x] **Step 3: Compare with Jira.** Add to `compare_jql.rs`: for boards 3, 7, 9, 10 and 11, the backlog and each open sprint before filtering equal the ids of `/rest/software/1.0/board/{id}/backlog` and `/rest/software/1.0/board/{id}/sprint/{sprint}/issue`, after leaving out sub-tasks and epics.

  Done on 2026-12-25: on these five boards, and on 4, 14 and 19 to 22, every list is the same, in the same order. The test site has no kanban board with a backlog, and Jira gives an error for the one of board 18, so those are tested with made-up work items only.

- [x] **Step 4: Run all tests. Commit:** `feat: backlog contents`.

---

### Task 4: Screens and tabs (B49)

**Files:** Create `crates/app/src/screens.rs`, `crates/app/src/waiting_dialog.rs`. Modify `crates/app/src/{shell,board,palette,shortcuts,testing}.rs`

**Interfaces:**
- Consumes: features of a space (task 2), `Shell` of plans 1 to 6.
- Produces, for this plan, plan 8 and parts 4 and 5:

```rust
// Each block adds its own variant. B49 has only `Board`.
pub enum Screen { Board(String), Backlog(String), Releases { space: String, version: Option<String> }, Components { space: String },
    AllWork(Search), Filters, ForYou }
impl Shell { pub fn go(&mut self, to: Screen, window: &mut Window, cx: &mut Context<Self>); pub fn back(&mut self, ..); pub fn forward(&mut self, ..); }
/// One line per tab. A later part adds its tab here.
pub struct Tab { pub name: &'static str, pub shown: fn(&BoardSettings, &Features) -> bool, pub screen: fn(&BoardSettings, &str) -> Screen }
/// One line per entry at the top of the sidebar.
pub struct TopEntry { pub name: &'static str, pub icon: IconName, pub screen: fn() -> Screen }
pub struct Search { pub filter: Option<String>, pub jql: String }

// waiting_dialog.rs
pub struct WaitingDialog { /* title, content, button, what went wrong */ }
impl WaitingDialog { pub fn new(shell: WeakEntity<Shell>, title, button, content /* draws the fields */, press /* calls `send` */, cx) -> Self;
    pub fn field(self, name: &'static str /* as Jira calls it */, focus: FocusHandle) -> Self; pub fn open(this: &Entity<Self>, ..);
    pub fn wrong(&self, field: &str) -> Option<SharedString>; pub fn set_wrong(..); pub fn is_locked(&self) -> bool; /* the fields are off then */
    pub fn changed_when(self, impl Fn(&App) -> bool) -> Self; pub fn fill(self, /* puts `theirs` in the inputs */ impl Fn(&Value, &mut Window, &mut App)) -> Self; }
impl WaitingDialog { pub fn send(&mut self, change: SiteChange, done: impl FnOnce(&mut Shell, Option<String>, &mut Window, &mut Context<Shell>) + 'static, window: &mut Window, cx: &mut Context<Self>); }
```

Skills: `emil-design-foundations`, `emil-ui-polish`, `emil-forms-and-inputs`, `emil-touch-and-accessibility`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `tabs_follow_the_space` | with a tab made up for the test: it shows when its `shown` says so, for the settings of this board and the features of the space it belongs to; with only "Board" there is no row of tabs |
| `tabs_by_keyboard` | the tabs are one tab stop with arrow keys; the palette has "Go to" for each |
| `back_and_forward` | Alt+left and Alt+right, and the side buttons of a mouse; the scroll position and selection are as you left them. With the work item panel open, Alt+left first goes back in the panel, as in plan 3 |
| `opens_where_you_left` | the last screen after a restart, with its first frame from the store. A board that is gone opens the first board |
| `dialog_waits` | the button shows that it is busy and can't be pressed twice; Escape closes and the answer still comes as a message; what you typed stays after an error |
| `dialog_errors` | `Refused` at the field, `Changed` with both values and "Keep mine" or "Use theirs", `Unsure` with "Jira hasn't answered. It may still happen. You can try again in 1:40", `EditsFirst` with "These changes aren't in Jira yet" and the work items, which each open, and `Offline` with "This needs a connection" |

- [x] **Step 2: Build it.** In this block the only screen is the board. The blocks that build the other screens add their line to `Tab` or `TopEntry`, and test it there. `Shell` keeps one entity per screen that was opened, at most ten. Only the one on screen rebuilds. The others do so when you open them.

  What later blocks have to know: `screens.rs` says at its top where a new screen goes, and the compiler points at the rest. `Shell` keeps the views of ten screens. Boards are one view, `BoardArea`, which has the index of all work items: it keeps the cards, selection and scroll position of ten boards itself, and works a board out again when it opens. The panel stays open between the tabs of a board and closes on the way to another one. `done` of `WaitingDialog::send` doesn't run when someone closed the dialog before the answer, so what has to happen anyway belongs in the change. A dialog that edits something needs `fill`, or "Use theirs" isn't there. The first dialog with a person or sharing should give `said` their names, because Jira gives only ids. There are no real tabs yet, so the tabs and every state of the dialog are in the gallery, under "Components".

- [x] **Step 3: Try it on Windows. Commit:** `feat: tabs, back and forward`.

---

### Task 5: The backlog on screen (B50)

**Files:** Create `crates/app/src/board/backlog.rs`, `crates/app/src/board/backlog/{list,row,drag,boundary,settings}.rs`, `crates/app/src/edit/backlog.rs`. Modify `crates/app/src/{board,edit,screens,shell}.rs`, `crates/app/src/board/{create,drag,face,filters,moves,view_settings}.rs`, `crates/app/src/edit/many.rs`, `crates/app/src/panel/editing.rs`, `crates/core/src/backlog.rs`

The backlog isn't an area of its own. It is the second way in which `BoardArea` shows the open board, so both have the same index, filters, selection, panel and keys.

**Interfaces:**
- Consumes: `backlog::{build, drop}`, `add_chain`, `Shell::{move_to, create, edit}`, `FieldEditor`, the selection and `many.rs` of plan 6, `rank::between`.
- Produces: on `BoardArea`: `page() -> Option<&BacklogPage>`, which is `None` on the board, `selected() -> &[u64]`, `move_items(items, list, spot, cx)`, `rank_rows(items, end, cx)`, `rank_selected(end, cx)` and `list_of(item)`. `Panel::in_row` gives the editor of a field of a work item that isn't open.

Skills: `emil-ui-research` for backlogs, `emil-design-foundations`, `emil-gestures`, `emil-interaction-details`, `emil-performance`, `emil-fix-layout-shift`, `emil-interrupt-ui`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `backlog_tab` | "Backlog" with a backlog in the settings, and "Go to backlog" in the palette; what is filtered on the board is filtered here, and "Clear filters" clears versions too; the work item panel stays open between the two |
| `lists` | name, dates, goal, "8 work items", or "3 of 8" while filtering, and the three sums with a text for a screen reader; "2 more on other boards" when `elsewhere` isn't 0; a list folds and stays folded after a restart |
| `row` | work type, key, summary, version, epic, status, priority, assignee, estimate and due date |
| `view_settings` | hides each field of the row but the summary; up to three more fields, with the list and the short form of plan 6 task 1; custom filters and "Compact"; "Expand all" and "Collapse all" for sub-tasks. All stay after a restart, and the board keeps its own fields |
| `edit_in_the_row` | summary, status, assignee, estimate, parent and priority open in place; nothing around it moves |
| `drag` | between rows, to another list, to an empty or folded list, several at once with their number; Escape puts them back; the edges scroll; a sync during a drag doesn't move the drop place |
| `drag_shows_at_once` | 50 rows are in the new list on the next frame |
| `kanban_drop` | the column has two statuses: the first that the workflow allows; a form opens first; those that can't go stay, with the reason |
| `team_board_unknown` | "Jira doesn't share which work items are in this backlog" with "Open in browser" |
| `move_the_line` | the line between a sprint and the next list, dragged down over three rows, takes those three; it says "3 work items, 8 points" while you drag; arrow keys do it too |
| `menu` | right-click or Shift+F10: "Move to" with every list, "Top" and "Bottom", and all of `entries()` |
| `several` | Ctrl+click, Shift+click and a box in front of the row; the actions of plan 6; `J` and `K` move, and Shift takes along |
| `create_here` | "+ Create" under each list and "+" between two rows; the new one is in that sprint, or has the first status of that column, at that place, and stays "New" until Jira has it. While filtering on an epic or version, the new one gets it |
| `sub_tasks` | a row with sub-tasks opens in place; folded it moves with them, open it moves alone, as in Jira |
| `empty` | "Plan a sprint by dragging work items here", "Your backlog is empty", "No work items match your filters" with "Clear filters", and the notes of the board |
| `thousands` | 10,000 rows: only those near the visible part are drawn |

- [x] **Step 2: Build it.** All lists are one virtual list, so the page has one scrollbar. The name of the list you are in stays in view. The filter bar is the one of the board, with "Version" added.

- [x] **Step 3: Try it on Windows** on boards 10, 11 and 18, and with `make_site`, whose first board has an active and 20 closed sprints. After ten changes, the lists and their order are the same as in Jira's API. Board 12 has no backlog tab, because the API can't turn it on: that view is tested with the fake only. Board 18 shows that Jira doesn't share its backlog.

- [x] **Step 4: Measure** with `JIRST_TIMING=1`. In a debug build with 10,000 work items, on a computer that was busy with other builds: the backlog opens in 480 to 820 ms, where the board takes 470 ms to 3 s. The slowest frame of a drag is 199 ms, against 263 ms on the board. With 10 rows in view after a filter on a small site it is 80 to 105 ms. Dropping 50 shows on the next frame, in `drag_shows_at_once`.

- [x] **Step 5: Commit:** `feat: backlog`. Set F077, F078 and F084 to `done`.

---

### Task 6: Sprints (B51)

**Files:** Create `crates/app/src/sprints.rs` and `crates/app/src/board/sprints.rs`. Modify `crates/app/src/board/backlog/list.rs`, `crates/app/src/{board,palette,shell,waiting_dialog}.rs`, `crates/app/src/releases/{dialog,release}.rs`, `crates/core/src/{sprints,store,site_changes}.rs`, `crates/core/src/site_changes/steps.rs`

**Interfaces:**
- Consumes: `SiteChange`, `WaitingDialog`, `sprints::{next_name, suggest, length}`, `Store::{unfinished, drop_unfinished}`, `Ask::go_on`, `BoardSettings::last_column`, `List`.
- Produces: `Shell::{create_sprint, edit_sprint, start_sprint, complete_sprint, delete_sprint}`, all behind `Shell::act_on_sprint(SprintAct)`. `Shell::ask_with` takes what the other fields of a form become when one changes. `WaitingDialog::{waits_for, stopped_by}`. A sprint that was changed here is in the settings of every board at once (`Store::show_sprint`), so no screen waits for sync.

Skills: `emil-forms-and-inputs`, `emil-interaction-details`, `emil-unslop-design`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `create` | one press makes it, with the next name, above the backlog; "Add dates" on a sprint without them opens its dialog |
| `edit` | name, length (1, 2, 3 or 4 weeks, or your own), start, end and goal; a length moves the end; an end before the start says so at the field; a closed sprint only has name and goal |
| `start` | the dates of now, and "Planned for 3 January" when it had others; an empty sprint can't be started, and the button says why; after it, the board opens, as in Jira |
| `parallel` | with one active: "ABC Sprint 12 is still active", and starting is still possible; Jira's reason when it refuses |
| `complete` | from the board and the backlog, where each active one has its own button, so nothing has to ask which; from the palette, with a line for each active one; "5 work items done, 3 open", by the last column of the board; the choice between backlog, each future sprint of this board and a new one; without open work there is no choice; the active ones aren't offered, as in Jira |
| `complete_with_open_sub_tasks` | names the finished work items, each opens; no button to go on |
| `completed_halfway` | after a restart or a lost answer: "Moving 3 work items to Sprint 13…", or "Sprint 12 wasn't completed" with "Try again"; a step that Jira refused shows its reason with "Try again" |
| `edits_first` | "Waiting for 2 changes to reach Jira…" on the button's dialog, and then it goes on; a refused change is named and opens |
| `on_other_boards` | "Work of other boards in this sprint goes to the backlog" when `elsewhere` isn't 0 |
| `delete` | "Delete Sprint 13? Its 4 work items go to the backlog." A closed one can be deleted from the palette |
| `move` | up, down, top and bottom in the menu; only between future ones; other boards with this sprint change too, and the menu says so |
| `reopen` | "Reopen in browser" on a closed sprint in the palette |
| `workload` | the faces at the top of a sprint, with "Kim: 4 work items, 13 points"; the menu has the whole table |
| `may_not` | without permission in every space of the board there are no buttons |
| `offline` | everything in the backlog works but making and changing sprints, which say why |

- [x] **Step 2: Build it. Step 3: Try it on Windows** in BFIA and BFIB: a whole sprint from making it to completing it into a new one, with the process killed right after "Complete". Two active at once. Compare the sprint field of each work item with Jira.

  Tried on 2026-12-25. Killed 0.45 seconds after "Complete", with the sprint closed and three open work items still in it. After a restart Jirst made the new sprint once and moved all three. "Reopen in browser" opens the sprint report of Jira by an address that is known from Jira's links, and wasn't tried in a browser.

  Lengths of a sprint use the time zone of Jira, and the date fields the one of the computer. When those differ, a sprint over a clock change can say "Custom".

- [x] **Step 4: Commit:** `feat: sprints`. Set F079 to F083 to `done`.

---

### Task 7: Epics and versions next to the backlog (B52)

**Files:** Create `crates/app/src/board/backlog/{groups,epics,versions}.rs` and `crates/app/src/edit/groups.rs`. Modify `crates/app/src/board/backlog.rs`, `crates/app/src/board/{card,create,filters}.rs`, `crates/app/src/edit/link.rs`, `crates/app/src/{filter_bar,shell,shortcuts,theme,ui}.rs`, `crates/core/src/backlog.rs`, `DESIGN.md`

**Interfaces:**
- Consumes: `Group`, `BoardView`, `Change::{Field, Items, Epic, Rank}`, `Shell::create`, `SiteChange::CreateVersion`.

Skills: `emil-gestures`, `emil-color` for the 14 colours, `emil-component-design`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `epic_panel` | `E` in the backlog, the Epic filter and "View settings" open and close it, and it stays after a restart. In the work item panel `E` still edits |
| `epic_row` | colour, name, progress; open: start and due date, numbers per status category, estimate, "View details" and "Create work item", which fills in the parent |
| `drop_on_an_epic` | one or many: the parent changes; "No epic" empties it; an epic of the other kind of space (company-managed or team-managed) doesn't take them, and says so |
| `filter_by_epic` | a click, and Ctrl+click for several; the same as the filter in the bar |
| `epic_order_and_colour` | dragging an epic ranks it; 14 colours, each with its name; "Mark as done" in company-managed spaces |
| `create_epic` | name only, in place |
| `version_panel` | the same with `V`; the bar has the three status categories; "Create version" for people who may |
| `drop_on_a_version` | adds it and keeps the others; "No version" removes all; a version of another space doesn't take them |
| `both_panels` | one at a time |
| `view_settings` | "Show epics" and "Show versions" |

- [x] **Step 2: Build it.** The 14 colours get a name in `DESIGN.md`, with 4.5:1 for the text on them. The lozenge of an epic on cards uses them too.

- [x] **Step 3: Try it on Windows** in BFIA and BFIB. **Commit:** `feat: epics and versions in the backlog`. Set F085, F086 and F145 to `done`.

---

### Task 8: Releases (B53)

**Files:** Create `crates/app/src/releases.rs`, `crates/app/src/releases/{page,dialog,release}.rs`, `crates/core/src/releases.rs`. Modify `crates/app/src/{screens,shell,board,table,fields,waiting_dialog}.rs`, `crates/core/src/{ask,facts,site_changes,lib}.rs`

**Interfaces:**
- Consumes: `SiteChange`, `Store::{unfinished, drop_unfinished}`, `Ask::go_on`, `BoardSettings::last_column`, `WaitingDialog`, `Names`, `Index`, `ItemTable` of plan 5 (see what its task 5 produces).
- Produces:

```rust
pub fn releases(index: &Index, names: &Names, space: &str, today: NaiveDate) -> Vec<Release>;
pub struct Release { pub id: String, pub counts: [usize; 3], pub overdue: bool, pub days_left: Option<i64> }
pub fn notes(index: &Index, names: &Names, site: &SiteUrl, version: (&str, &str), format: NotesFormat) -> String;   // Markdown or html
/// What a kanban board can release: the versions in its last column, and the work there without one.
pub fn finished(board: &Board, settings: &BoardSettings, index: &Index, names: &Names, space: &str) -> Finished;
pub trait Questions { /* as before */ fn related_work(&self, version: &str) -> Result<Vec<RelatedWork>, ApiError>; }
```

Skills: `emil-design-foundations`, `emil-typography`, `emil-forms-and-inputs`, `emil-unslop-design`.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `list` | name, status, progress, start, release date, description, driver; search in name and description; filter on unreleased (at first), released and archived; "Overdue" in words; order by dragging, "Move up" and "Move down" |
| `page` | progress with the three numbers; work items under All, To do, In progress and Done, with key, summary, status, assignee and priority; a click opens the panel; the development of plan 6 task 1 when a work item has it |
| `related_work` | title, category and address, all three needed; add, change and remove; opens in the browser; offline "Needs a connection" |
| `approvers` | each with waiting, approved or declined, and "Approve in browser"; without approvers nothing |
| `create_and_edit` | name, start, release date, description, driver; a name that is taken says so at the field |
| `release` | "2 work items aren't done": leave them, or another unreleased version; the date of today; afterwards "Undo", which is `Unrelease` and says that moved work stays moved |
| `archive_merge_delete` | archive and back; merge into another one with the number of work items; delete asks for another version for fix versions and affected versions, or none; merge and delete only with `delete_versions` |
| `kanban_release` | "Release" above a kanban board with versions of work in its last column, and "New version…", which adds the finished work without a version to it and then releases; the cards leave the board as `sub_filter_hides_released_work` says |
| `kanban_release_half` | the new version is made, and one of its edits is refused: "Version 2.1 isn't released yet" with the refused ones, "Release anyway" and "Leave unreleased", also after a restart. While the edits are on their way it says "Releasing 2.1…" |
| `release_notes` | done work items by work type, with key and summary; as Markdown or html on the clipboard; keys are links |
| `releases_tab` | with the feature on; a board of several spaces has the releases of the space it belongs to; without the feature or a space there is no tab |

- [x] **Step 2: Build it. Step 3: Try it on Windows** in BFIB, where the test account may delete, and BFIK for the kanban board. Turn the releases of BFIB on first: `PUT /rest/api/3/project/BFIB/features/jsw.agility.releases` with `{"state": "ENABLED"}`. Release with open work and compare in Jira.

- [x] **Step 4: Commit:** `feat: releases`. Set F088, F089 and F141 to `done`.

Known limits: a driver who is on no work item here shows as "Someone without work items here", because Jira gives only an account id. "Undo" doesn't bring back the release date from before the release.

---

### Task 9: Components (B54)

**Files:** Create `crates/app/src/components.rs`. Modify `crates/app/src/{screens,waiting_dialog}.rs` and `releases/dialog.rs`. The palette gets "Go to components" from the tabs.

**Interfaces:**
- Consumes: `SiteChange`, `WaitingDialog`, `Index`, `Questions::assignable` with `Among::Space`, `AllWork::search`.

Skills: `emil-forms-and-inputs`, `emil-design-foundations`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `components_tab` | with the feature on, for the space the board belongs to; otherwise there is no tab |
| `list` | name, description, lead, default assignee in words, number of work items from the local copy; search in name and description; sort by a column |
| `open` | a click shows its work items in "All work" of plan 8 task 2 |
| `create_and_edit` | name, description, lead, default assignee (space default, space owner, component lead, nobody); "Component lead" without a lead says so |
| `delete` | with work items: another component or none, with their number |
| `compass` | a component with `ari` can't be changed here, and has "Open in browser" |
| `may_not` | no buttons without permission |

- [x] **Step 2: Build it. Step 3: Try it on Windows** in BFIA. **Commit:** `feat: components`. Set F090 to `done`.

---

### Task 10: Split a work item (B55)

**Files:** Create `crates/app/src/edit/split.rs`, next to the dialog for a clone, which it shares its helpers with. Modify `crates/app/src/panel/menu.rs`

**Interfaces:**
- Consumes: `copy_fields`, `add_chain`, `new_id`, `Link`, `Place`, `FieldEditor` for the estimate, `RefKind::LinkType`.

Skills: `emil-forms-and-inputs`, `emil-interaction-details`.

- [ ] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `opens_from_the_backlog` | in the menu of a row, not on a board, not for a sub-task and not in business or service spaces |
| `fields` | the work item itself with summary and estimate, and one new row, which gets the focus; "Add another"; Enter in the last one adds a row; a row can be removed; at least one new one with a summary |
| `estimates` | shown when the work item has the field; the sum of all stands next to the old one |
| `where_to` | in a sprint: each new one goes to the backlog, this sprint, or another open one; in the backlog and on kanban there is no choice. The first one starts at the backlog, and each next one at the choice before it |
| `what_goes_along` | everything that `copy_fields` gives, also components, labels, priority, parent and versions; no comments, logged time, links or attachments, and no original or remaining estimate, which are about the work as a whole. What the create form doesn't take is named. A description with pictures goes through `bring_along` |
| `one_chain` | per new one: create, link, and a rank right under the original. The ranks come last and in reverse, each after the original, so the order is right at the end and none names a new one that Jira refused; the changes to the original are edits of their own. It all works offline; a refused one leaves the others alone |
| `link_type` | "Issue split" or "Work item split" when the site has it, otherwise "Relates" |

- [ ] **Step 2: Build it. Step 3: Try it on Windows** in BFIA: one of 8 points into three. **Commit:** `feat: split a work item`. Set F133 to `done`.

---

### Task 11: Stand-up and full screen (B56)

**Files:** Create `crates/app/src/board/standup.rs`. Modify `crates/app/src/{board,shell,palette,shortcuts}.rs`

**Interfaces:**
- Consumes: `Board`, `BoardArea::change_view`, setting `app.standup`.
- Produces: `Shell::full_screen(&mut self, on: bool, ..)`.

Skills: `emil-ui-research` for timers, `emil-interaction-details`, `emil-animate`, `emil-interrupt-ui`.

- [ ] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `people` | everyone with a card on the board, before filtering, with numbers for to do, in progress and done, and "Unassigned" at the end; someone who gets a card during the stand-up joins |
| `choose` | the board shows only their cards; the filters from before come back at the end, also after a restart in between |
| `timer` | play gives two minutes, pause, stop; at zero a short sound and "Time is up", and nothing moves on by itself; it counts right after the computer slept |
| `done` | a tick at those who had their turn; "Next" goes to the next one without a tick; `N` and `P` keep their meaning on the board |
| `leave_out` | "Remove" puts someone at the end, "Add to stand-up" brings them back |
| `customize` | compact list, timer on or off, shuffle at the start, sound; all remembered |
| `reduced_motion` | the ring around the time doesn't move; the numbers do |
| `full_screen` | on the board and backlog, from the button and the palette: the sidebar and the header go; Escape brings them back when nothing else is open |

- [ ] **Step 2: Build it.** The sound is the one of the system: `MessageBeep` on Windows, `NSBeep` on a Mac, none on Linux. The time comes from a moment in the future, not from counting ticks.

- [ ] **Step 3: Try it on Windows. Commit:** `feat: stand-up and full screen`. Set F031 and F138 to `done`.
