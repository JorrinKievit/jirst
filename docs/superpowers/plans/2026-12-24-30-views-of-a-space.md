# Views of a space implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** See a space as a summary, list or calendar and change work items there, plus goals, synced blocks and templates.

**Architecture:** `rows` and `spans` in `jirst-core` are pure functions on the `Index`: one makes ordered rows with parents and groups, the other works out start and end dates. The list, calendar, timeline (plan 31) and plans (plan 32) all draw what they return. Changes are the pending edits of parts 1 to 3.

**Tech stack:** As in the plans of part 3. Nothing new.

**Spec:** [2026-12-24-part-5-timelines-and-plans-design.md](../specs/2026-12-24-part-5-timelines-and-plans-design.md)

This is the first of three plans for part 5. The numbers start at 30, because parts 3 and 4 were planned at the same time. It covers feature map rows F015, F064, F065, F109 to F111, F200 and F204. Each task is one block in [blocks.md](../../blocks.md).

## Global constraints

- The global constraints of the plans of parts 1 to 3 hold here too.
- Tests against the test site use spaces BSVA (team-managed, board 19), BSVC (company-managed, scrum, board 22) and BSVB (business), with label `B07` or the label of your own block.
- `rows`, `spans`, `summary`, `month` and `paint` take no store and no clock. `now` and the time zone come in as arguments.
- Blocks of parts 3 and 4 run at the same time as those of this part and change some of the same core files. Keep both sides when you merge, and give a new layout of the local copy the next free number.
- **The days of a sprint.** When a sprint ends on the day on which another sprint of its board starts, its last day is the day before, unless that is before its own first day. Every screen and rule takes them from `sprint_days`.
- A day is a day in the time zone of the account. Start and due dates have no time zone and are never converted.
- What only Jirst knows says "Only you see this".
- With 10,000 work items in a release build: `rows` and `spans` under 20 ms each, opening a view under 100 ms.
- Screens follow [ui.md](../../ui.md) and use the names in `DESIGN.md`.

## Review focus

1. A child has a parent that a filter hides, or that is in another space. The child still shows. (Task 1, 3)
2. Rows are grouped by label, and a work item has two labels. It shows in both groups, counts once in the total, and is changed once. (Task 1, 3)
3. A work item has a start date after its due date, which Jira accepts. Nothing crashes, and the calendar shows it on its due date. (Task 1, 5)
4. A drag on the calendar crosses the night the clock changes. Both dates move by whole days. (Task 5)
5. A synced block is in a description that someone edits here for another reason. The block goes back exactly as it came. (Task 6)

## What Jira really does

Measured on the test site on 2026-12-24.

- `GET /rest/api/3/project/{id}/features` gives `jsw.classic.summary`, `jsw.classic.list_view`, `jsw.classic.calendar` and `jsw.classic.roadmap` in a company-managed space, and `jsw.agility.summary`, `jsw.agility.list_view` and `jsw.agility.calendar` in a team-managed one, each `ENABLED` or `DISABLED`. A team-managed space doesn't list its timeline. A business space gives 400, and has no board.
- "Start date" is a custom field with type `datepicker` and the English name "Start date". On a Dutch site it is called "Startdatum", with `untranslatedName` "Start date". It is on the screens of new spaces of all kinds.
- Jira accepts a start date after the due date.
- `statuscategorychangedate` is a field with the moment a work item got its present status category. For a finished one, that is when it was finished.
- The type of a work item has `hierarchyLevel`: 1 for an epic, 0 for a story, -1 for a sub-task.
- A business space can have the field "Category" with custom type `jwm-category`.
- `PUT /version/{id}` with only `releaseDate` keeps the rest, and `startDate: null` empties it. A start after the release gives 400.
- `POST /rest/agile/1.0/sprint/{id}` with only `startDate` works, also for an active sprint. A start after the end gives 400.
- A description with `bodiedSyncBlock` or `syncBlock` and a made-up `resourceId` is accepted and comes back the same. `renderedFields` has only a comment in its place.
- `goals_search` on a site where nobody opened Goals gives the error "Could not find activation id record". The site's cloud id comes from `query Q { tenantContexts(hostNames: [...]) { cloudId } }`. A GraphQL request needs an operation name.
- `goals_linkWorkItem` takes `input: { goalId, workItemId }`, but it isn't what Jira itself uses. See Task 7.

## Different from Jira

- **A child whose parent isn't in the list** shows at the top level. Jira leaves out children with a parent in another space.
- **Configured columns stay.** Jira forgets them when you load the page again.
- **Related spaces** are those where someone with work here was assignee, reporter or creator of a work item that changed in the last 30 days. Jira counts every action, which the API doesn't give.
- **What happened lately** shows the 50 work items that changed last, with the fields whose history part 4 keeps. A change to another field, such as the description or the start date, isn't in it.
- **Sprints and releases on the calendar** are on or off for you. In Jira an administrator decides for everyone.
- **Format rules** on "is not" and "doesn't contain" skip an empty field, as in JQL. On a paragraph field they only know "Empty" and "Filled", because the text of those isn't kept in memory.
- **Block templates** that a team made in Confluence aren't there. Your own and the built-in ones are.
- **Categories** are chosen like any other option. Adding or changing the options themselves opens the browser.

## Files

| File | Holds |
|---|---|
| `crates/core/src/rows.rs` | Work items to ordered rows with parents and groups |
| `crates/core/src/spans.rs` | Start and end of each work item, and where they came from |
| `crates/core/src/summary.rs` | The numbers of a summary |
| `crates/core/src/month.rs` | Work items, sprints and versions to the weeks of a month |
| `crates/core/src/format.rs` | Format rules |
| `crates/core/src/goals.rs` | Goals and Atlassian projects, through GraphQL |
| `crates/core/src/adf/synced.rs` | Synced blocks in a text |
| `crates/app/src/space.rs` | The tabs, and what a space without a board opens |
| `crates/app/src/space/{summary,list,calendar,timeline,views}.rs` | One file per view, and saved views |
| `crates/app/src/space/list/format.rs` | The panel with format rules |
| `crates/app/src/editor/templates.rs` | Templates in the editor |

---

### Task 1: Rows, dates and tabs (B200)

**Files:** Create `crates/core/src/{rows,spans}.rs`, `crates/app/src/space.rs`. Create empty `crates/app/src/space/{summary,list,calendar,timeline}.rs` and `crates/core/src/{summary,month,format,timeline}.rs`, with their line in `lib.rs`. Modify `crates/core/src/{facts,board,store,sync,api,model,fake_jira,lib}.rs`, `crates/core/examples/make_site.rs`, `crates/app/src/{screens,shell}.rs`

This block does the core first: steps 1 and 2.

**With B45:** `app.list.*`, `app.timeline.*` and `app.views.*` in `real_id_takes_over`.

**With B49:** the tabs: steps 3 and 4, `Features::off`, `tabs_from_jira`, `space.rs`, `screens.rs` and `shell.rs`.

**Interfaces:**
- Consumes: `Index`, `Facts` with `links`, `Names`, `Answers`, `Sprint` of [plan 6](2026-12-24-6-cards-and-several-at-once.md); for the tabs `Screen`, `Tab` and `Features` of [plan 7](2026-12-24-7-planning-and-releases.md).
- Produces:

```rust
// board.rs
/// What the board's filter finds, before the sub-filter, the backlog and hiding, in its own order, with the ones that aren't copied last. Err: Jira has to answer first, or refused: look in `answers`.
/// Plan 20 uses it too, as `reports::items_of`.
pub fn items_of(settings: &BoardSettings, index: &Index, names: &Names, answers: &Answers, now: DateTime<Utc>) -> Result<Vec<u64>, NotLocal>;

// rows.rs
#[derive(Serialize, Deserialize, Clone)] #[serde(default)]                       // its Default has `nested` on
pub struct RowsView { pub group: Option<String> /* field id */, pub sort: Option<Sort>, pub nested: bool, pub hide_done: bool, pub closed: Vec<String> }
pub struct Sort { pub field: String, pub down: bool }                            // None: by rank
pub enum Row { Group { id: String, name: Arc<str>, value: Option<Named>, count: usize, open: bool },
    Item { id: u64, depth: u8, children: usize, open: bool, muted: bool /* only here because a child matches */ },
    Rest { count: usize, open: bool } }                                          // "3 work items without a parent", only when `lone_last`
pub struct Rows { pub rows: Vec<Row>, pub total: usize /* each work item once, without muted ones */, pub done_hidden: usize }
/// `items` is everything in scope, `matches` what the filter leaves. None: no filter.
pub fn rows(items: &[u64], matches: Option<&HashSet<u64>>, view: &RowsView, lone_last: bool, index: &Index, names: &Names) -> Rows;
pub fn closing(row: &Row, under: Option<&str>) -> String;                        // what goes in `closed` for this row. `under`: the id of the group it is in
pub struct Column { pub field: String, pub width: Option<f32> }

// spans.rs
pub enum From { Own, Sprint, Version, Children }
pub struct Span { pub start: Option<(NaiveDate, From)>, pub end: Option<(NaiveDate, From)>, pub open_start: bool, pub open_end: bool }  // open: a child has no date at that side
pub struct DateRules { pub start: String, pub end: String /* field ids */, pub parents: Vec<From>, pub others: Vec<From> }   // tried in this order, per side. `parents`: level 1 and up
/// Always over everything in scope, before any filter, so filtering never changes a date.
pub fn spans(items: &[u64], rules: &DateRules, index: &Index, names: &Names, zone: Tz) -> HashMap<u64, Span>;
pub fn sprint_days(sprints: &[Sprint], zone: Tz) -> HashMap<u64, (NaiveDate, NaiveDate)>;
pub fn start_field(fields: &[Reference]) -> Option<String>;                      // by type and English name. Two of them: the one with the lowest id
pub enum Grip { Whole, Start, End }                                              // where a bar or an entry is held

// where plan 7 keeps `Features`
impl Features { pub fn off(&self, names: &[&str]) -> bool; }                     // Jira said DISABLED for one of these. So it also keeps those names. A tab of this part shows unless it is off
// app screens.rs
pub enum Screen { /* as before */ Summary { space: String, board: Option<String> }, SpaceList { space: String, board: Option<String>, only: Option<(String, Vec<u64>)> /* a title and its work items */ },
    Calendar { space: String, board: Option<String> }, Timeline { space: String, board: Option<String> } }   // `board`: whose tabs are shown
pub struct Tab { /* as before, but both functions take `Option<&BoardSettings>`: a business space has no board */ }
// each view in crates/app/src/space/
pub const READY: bool = false;                                                   // its tab is there once this is true
```

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `children_under_their_parent` | three levels, each in the order of `sort`; a closed parent hides everything below it; `children` counts direct ones that are in `items` |
| `parent_that_isnt_there` | a child whose parent isn't in `items` is at depth 0; with `lone_last` those that could have a parent are under `Rest`, at the end |
| `parent_loop` | A under B under A, as damaged data could have: `rows` shows both once, `spans` gives them their own dates, and both end |
| `sorts_and_keeps_families` | sorting by due date sorts the top level, and children within their parent; empty comes last going up; ties go by rank |
| `by_rank` | without `sort`, the order of `ORDER BY Rank` in JQL |
| `groups` | by status, assignee, priority, sprint, type, label, option, version and number; groups in the order of Jira's list, or by name; "None" last; a work item with two labels is in two groups and once in `total` |
| `group_and_parent` | grouped, a child is under its parent only when both are in that group |
| `hide_done` | leaves out status category done, but not the finished parent of open work |
| `flat` | with `nested` off every work item is at depth 0, sub-tasks too |
| `ten_thousand_rows_in_time` | ignored test in release: under 20 ms, grouped and nested |
| `own_dates` | both, only one, none, and a start after the end: `Span` has what is there and never swaps them |
| `dates_of_children` | earliest start and latest end of the direct children, each with its own dates or else those of its children, as in Jira: a story that ends on the 10th with a sub-task that ends on the 20th gives its epic the 10th; own dates win per side; `open_end` when a child has no end; a child outside `items` doesn't count |
| `dates_of_a_sprint` | by `sprint_days`; Sprint 12 ends and Sprint 13 starts on 17 January: 12 has the 16th as its last day; a sprint of one day keeps it; with several sprints the active one, else the first future one, else the last closed one; a sprint without dates gives nothing |
| `dates_of_a_version` | start and release date; with several versions the earliest release |
| `order_of_the_rules` | `[Own, Sprint, Children]` takes the first that has something, per side |
| `start_date_field` | found as "Startdatum" with `untranslatedName` "Start date"; `Target start` isn't it; two of them give the lowest id; missing gives `None` |
| `tabs_from_jira` | each name under "What Jira really does"; `DISABLED` hides; a missing name, 400, 403 and 404 show; asked for when plan 7 asks for them |

- [x] **Step 2: Implement.** `items_of` is the part that `build` starts with now; `build` calls it. `make_site` gives epics start and due dates, two in three children too, six sprints and four versions with dates, and 300 "blocks" links.

- [x] **Step 3: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `tabs_of_a_board` | with `READY` overridden in the test: Summary, Board, Backlog, Timeline, Calendar, List, Reports, Releases, Components, without the ones that are off or not built; Alt+left goes back to the last one |
| `opens_where_you_were` | per space the tab you used last, also after a restart |

- [x] **Step 4: Build the tabs.** This task adds all four to the list of tabs, with an empty view behind each and `READY` false. Later blocks fill in their own file and turn it on, so they don't touch each other's. Until the list is there, a business space keeps opening the browser.

  What later blocks have to know:
  - Set `READY` in your own file of `crates/app/src/space/`, give its view what it needs in `make` of `screens.rs`, and the tab, the palette and "Back" follow. Tests turn all of them on with `space::tests::ALL_READY`.
  - `Shell::go` with a screen without a `board` shows the tabs of the space itself. On the test site, a business space has no board in Jira's list, so it has no row in the sidebar that can be clicked, only its name. B202 makes that name open the list, in `shell.rs` and `palette.rs`.
  - A board outside a space has only the timeline, because the others show a space.
  - Clicking a board opens the tab that was used last in its space, also when that was above another board.
  - In a flat list, `hide_done` also hides a finished parent of open work, because nothing is below it there.
  - `Rest` holds everything without a parent that is below the highest level in scope. So without epics there is no `Rest`.
  - Grouped or sorted by sprint, a work item counts for the sprint it is in now, as `spans` does, and not for the closed ones before it.

- [ ] **Step 5: Run all tests. Commit:** `feat: rows, dates and tabs of a space`.

  Measured on 2026-12-25 with 10,000 work items in a release build, while other blocks were building: `spans` 11 ms, `rows` 29 ms grouped by label and sorted by date. That doesn't show the 20 ms for `rows`. In the same run `big_board_in_time`, which has the same target, took 95 ms. Run `ten_thousand_rows_in_time` again at the end of the part, when the computer is quiet. On a quiet computer, on 2026-12-26: `spans` 4.8 ms, `rows` 9.8 to 11.6 ms.

---

### Task 2: Space summary (B201)

**Files:** Create `crates/core/src/summary.rs`, `crates/app/src/space/summary.rs`. Fill in what B200 left empty.

**Interfaces:**
- Consumes: `BarChart`, `PieChart`, `Store::history_of`, `Entry` and `SyncEvent::HistoryChanged` of [plan 20](2026-12-24-20-reports.md).
- Produces:

```rust
/// In place of a field, for a filter on dates: what was created, updated, due or finished then.
pub const DATES: &str;
pub struct Summary { pub cards: [Vec<u64>; 4] /* completed, updated, created, due: a click opens exactly these */, pub statuses: Vec<Slice>, pub priorities: Vec<Slice>, pub work_types: Vec<Slice>,
    pub people: Vec<Slice>, pub epics: Vec<Progress>, pub related: Vec<(String, usize)> }
pub struct Slice { pub of: Option<Named>, pub items: Vec<u64> }
pub struct Progress { pub item: u64, pub children: Vec<u64>, pub to_do: usize, pub in_progress: usize, pub done: usize }
/// The filters are those of `FilterBar`. Err: one has something that is gone.
pub fn summary(items: &[u64], filters: &[FieldFilter], index: &Index, names: &Names, now: DateTime<Utc>, zone: Tz) -> Result<Summary, NotLocal>;
pub fn lately(all: &[(u64, Vec<Entry>)], most: usize) -> Vec<(u64, &[Entry])>;     // newest first, everything that someone did at once together
// notices.rs, log.rs and sync.rs
impl Store { pub fn words_of(&self, item: u64, change: &[Entry]) -> Result<String, StoreError>;     // "changed the status to Done"
    pub fn without_history(&self, items: &[u64]) -> Result<Vec<u64>, StoreError>; }
impl SyncHandle { pub fn want_history(&self, items: Vec<u64>); }                 // both sets of history, before those of others
```

Skills: `emil-design-foundations`, `emil-typography`, `emil-color`, `emil-unslop-design`, and `dataviz` for the charts if part 4 left something open.

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `four_cards` | completed by `statuscategorychangedate`, updated, created, and due from today to 6 days on; "in the last 7 days" is 7 whole days with today, in the account's time zone; finished work isn't due |
| `done_only_two_weeks` | the status overview leaves out work finished more than 14 days ago; the other parts count everything |
| `people_and_epics` | work per person counts open work, "Unassigned" last; progress counts direct children, and epics without children show as empty |
| `filters` | each filter by itself and two together; `dates` keeps what was created, updated, due or finished in it, and replaces the 7 days of the cards and the 14 of the status overview |
| `related_spaces` | the rule under "Different from Jira"; only for a business space |
| `newest_first` | `lately` over 50 work items: newest first, and changes made at one moment stay in Jira's order |

- [x] **Step 2: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `shows_without_a_connection` | everything; while histories are still being read, "What happened lately" says that it isn't complete |
| `click_a_number` | `only` of `Screen::SpaceList`: opens the list with exactly those work items, "12 completed in the last 7 days" at the top, and "Clear" shows all again |
| `lately` | "Kim changed the status to In review", with the work item below it and "5 min ago" beside it, newest first, 20 at a time |
| `nothing_yet` | a space without work items says "No work items yet" with "Create" |
| `numbers_for_a_screen_reader` | each chart has its numbers as text |
| `narrow` | at 900 px the cards are two by two and the charts below each other |

- [x] **Step 3: Build it, and try it on Windows** with BSVA, BSVC, BSVB and `make_site`, light and dark. Compare each of the four numbers with a JQL count from the API.

  Done in the three spaces, light and dark, also at 900 pixels wide. The four numbers were equal to Jira's in each of them. With a space of 10,000 work items from `make_site`, working out the summary took 302 ms in a debug build on Windows. In WSL, in a release build with a load of 30 from other builds, `summary` took 28 to 39 ms, and the rows of the list took 21 to 29 ms at the same time. The test asks for 20 ms, so measure again at the end of the part.

- [x] **Step 4: Commit:** `feat: space summary`. Set F015 to `done`.

---

### Task 3: List (B202)

**Files:** Create `crates/app/src/space/views.rs`. Fill in `crates/app/src/space/list.rs`. Modify `crates/app/src/all_work/{table,cell}.rs`, `crates/app/src/{all_work,create,shell,palette}.rs`

**Interfaces:**
- Consumes: `WorkTable`, `FilterPanel` and `Basic` of [plan 8](2026-12-24-8-search-and-filters.md), `rows`, `Shell::create`, `Start`, `Shell::edit`, `Change::{Field, Rank}`, `entries()`.
- Produces: `WorkTable::show_rows(&mut self, rows: rows::Rows, tree: Tree, cx: &mut Context<Self>)`. `Tree` says where someone can make a work item. The columns go through `set_columns`, with `tree::work()` first. And

```rust
pub struct ListView { pub rows: RowsView, pub columns: Vec<Column>, pub filter: Basic, pub jql: Option<String> /* in place of `filter` */ }   // setting `app.list.<space id>`
/// Saved views. `kind`: "list", "timeline" or "plan". Setting `app.views.<kind>.<space, board or plan id>`.
pub struct SavedView<T> { pub name: String, pub view: T }
pub struct Views<T> { /* an Entity: the menu with saved views */ }
impl<T: Serialize + DeserializeOwned + PartialEq + Clone> Views<T> { pub fn new(kind: &'static str, id: &str, copy: LocalCopy) -> Self; pub fn set_now(&mut self, now: T, cx: &mut Context<Self>); }   // sends Chosen(T)
```

The list uses `FilterBar` with the words next to it, as "Basic" in "All work" does, in place of `FilterPanel`.

Skills: `emil-gestures` for rows, `emil-performance`, `emil-forms-and-inputs`, `emil-interaction-details`, `emil-touch-and-accessibility`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `work_column` | type, key and summary in one first column that can't be moved or removed, with the arrow and the depth |
| `business_space` | a click in the sidebar opens the list here with its own tabs, and no longer the browser |
| `open_and_close` | the arrow, Right and Left on the row, and "Open all" and "Close all"; remembered |
| `change_a_cell` | every kind that `can_edit`; Tab goes right, Enter goes down, as in Jira; the row stays in place until the next refresh when its new value would move it |
| `create_at_the_bottom` | "+ Create": summary and type, Enter creates and stays open; without types that need a parent |
| `create_in_a_group` | the value of the group is filled in; for a group that can't be set that way, such as resolution, there is no "+ Create" |
| `create_a_child` | "+" on a row makes one a level lower, under it |
| `drag_by_rank` | between two rows gives a `Rank` edit; a line shows where; sorted or grouped, the row can go under another parent but gets no rank, and the list says "Sort by rank to change the order" |
| `drag_to_a_parent` | on a row one level up gives a parent edit; a row that can't be its parent says why; a sub-task only under another work item of its space |
| `select_many` | boxes, Ctrl and Shift, and a box on a parent takes only that row; everything of F056 works, up to 1,000 |
| `clear_a_value_in_two_groups` | removing one of two labels takes the row out of that group only |
| `hide_done` | in the menu, with "12 finished items hidden" and "Show" at the end |
| `search_and_filter` | words in summary and description, a whole key, the filters of part 3, and JQL in their place, which can't leave the space; matching children show with their parent, which is muted when it doesn't match itself |
| `saved_views` | save, open, rename, reorder, make it the first, delete, and "Save changes" when something changed; "Only you see these. Jira doesn't share its own views." |
| `business_columns` | "Category" shows, groups and can be chosen; adding options opens the browser |
| `ten_thousand` | opens under 100 ms, scrolls smoothly, only rows near the visible part are drawn |
| `for_a_screen_reader` | each row says its type, key, name and whether it is open or closed (the kit's table is always a grid, without levels) |

- [x] **Step 2: Build it.** Let the table of part 3 take rows with a depth and headings of groups. Its other users must not change: their tests stay green.

- [x] **Step 3: Try it on Windows** in BSVA, BSVC and BSVB: create in a group, move a child to another parent, change a due date, rank a row and compare the rank with the API. With `make_site`: open, group, sort. Write the debug numbers here.

  Done in the three spaces, light and dark, also at 720 by 600. Parents, dates, ranks and new work items are in Jira as on screen. A business space has no board, so sync never fetched its forms and its groups had no "+ Create". Now it fetches those of the space that is open too. `make_site` puts 250 work items in a space, so this was measured with 2 spaces of 10,000 (`SPACES` 2 and `WORK_ITEMS` 20,000). In a debug build, while other blocks were building, working out the rows took 142 ms to open, 108 ms to group and 100 ms to sort. A frame took 105 to 250 ms, and 50 to 150 ms in a list of 5. The target of 100 ms is for the release build, at the end of the part.

- [x] **Step 4: Commit:** `feat: list of a space`. Set F109 to `done`. F200 follows when the timeline and plans have views too.

---

### Task 4: Format rules (B203)

**Files:** Create `crates/core/src/format.rs`, `crates/app/src/space/list/format.rs`. Modify `crates/app/src/space/list.rs`, `DESIGN.md`, `crates/app/src/theme.rs`

**Interfaces:**
- Consumes: `Facts`, `CardColour`, `ListView`, `FilterOn` and `FilterField` of the filter panel. `Names` has the time zone and the category of a status.
- Produces:

```rust
pub struct FormatRule { pub colour: CardColour, pub whole_row: bool, pub field: String, pub when: When }    // setting `app.format.<space id>`: a list, first wins
pub enum When { Is(Vec<Option<Choice>>), IsNot(Vec<Option<Choice>>) /* `None` is an empty field, as in a filter */, Empty, Filled,
    Contains(String), Not(String) /* text */, Equals(f64), Above(f64), Below(f64),
    On(Day), Before(Day), OnOrBefore(Day), After(Day), OnOrAfter(Day) }
pub enum Day { Fixed(NaiveDate), Today(i32) /* days from today */ }
pub fn choices(field: &FilterOn) -> Vec<WhenKind>;                               // which conditions fit a field, the usual one first
pub fn paint(rules: &[FormatRule], columns: &[&str], item: &Facts, names: &Names, today: NaiveDate) -> Vec<Option<CardColour>>;   // one per column
pub enum Misfit { Field, Choice(String), Unused(String) }
pub fn misfit(rule: &FormatRule, names: &Names, index: &Index) -> Option<Misfit>;   // what the panel says about a rule that no longer fits
```

Skills: `emil-color`, `emil-forms-and-inputs`, `emil-interaction-details`.

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `examples_of_jiras_help` | red row when due is before today, grey row when a status is blocked, yellow cell when nobody is assigned, green row when the estimate is empty, blue cell when the priority is highest |
| `first_rule_wins` | the two rules in Jira's help, in both orders: yellow row over green cell, and the cell green inside a yellow row |
| `every_field_of_jira` | each field in the list on Jira's help page has at least one condition |
| `long_text` | "Contains" on a description: the fact is `Long`, so the field is offered only with "Empty" and "Filled" |
| `rule_that_no_longer_fits` | a deleted field or option paints nothing, and the rule says so in the panel |

- [x] **Step 2: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `add_change_remove` | "Format rules" in the menu opens the panel; a colour, row or cell, field, condition and value; "Save rule" applies at once; one is changed at a time |
| `order` | drag, or "Move up" and "Move down"; the list follows while dragging |
| `readable` | every colour in light and dark has at least 4.5:1 with all text on it, also with the pointer on the row and when it is selected |
| `after_a_restart` | the rules are still there, and "Only you see these rules" is in the panel |

- [x] **Step 3: Build it, and try it on Windows** with the five examples on BSVA, light and dark.

- [x] **Step 4: Commit:** `feat: format rules`. Set F110 to `done`.

---

### Task 5: Calendar (B204)

**Files:** Fill in `crates/core/src/month.rs`, `crates/app/src/space/calendar.rs`

**Interfaces:**
- Consumes: `spans`, `Grip`, `Store::week_start`, `Shell::{edit, create}`, `Start`, `SiteChange::{EditSprint, EditVersion}` through `Ask::change`, `FilterPanel`, `May`.
- Produces, also used by plan 32:

```rust
pub struct CalendarView { pub first_day: Option<Weekday>, pub weekends: bool, pub sprints: bool, pub versions: bool, pub spaces: Vec<String> /* whose versions show too */, pub filter: Basic }   // setting `app.calendar.<space or plan id>`
pub enum Entry { Item(u64), Sprint(u64), Version(String) }
pub struct Piece { pub entry: Entry, pub line: usize, pub first: usize, pub last: usize /* day of the week, 0 to 6 */, pub begins: bool, pub ends: bool }
pub struct Week { pub monday_or_first: NaiveDate, pub pieces: Vec<Piece> }
pub fn month(entries: &[(Entry, NaiveDate, NaiveDate)], month: NaiveDate, first_day: Weekday) -> Vec<Week>;
pub fn shift(at: DateTime<Utc>, days: i64, zone: Tz) -> DateTime<Utc>;            // for a sprint: the same time on the clock
pub fn moved(span: (Option<NaiveDate>, NaiveDate), grip: Grip, days: i64) -> (Option<NaiveDate>, NaiveDate);
```

Skills: `emil-gestures`, `emil-interaction-details`, `emil-color`, `emil-touch-and-accessibility`, `emil-interrupt-ui`.

- [ ] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `weeks_of_a_month` | 4 to 6 weeks with days of the months next to it; first day Sunday, Monday and Saturday; February of a leap year |
| `pieces_over_weeks` | an entry of 10 days gives a piece per week with `begins` and `ends`; two that overlap never share a line, and an entry keeps its line within a week |
| `order_in_a_day` | sprints, then versions, then the longest work items, then by rank |
| `moving` | whole keeps the length; an edge can't pass the other one; without a start only the end moves, and pulling out the left edge gives it one |
| `sprint_over_a_clock_change` | a sprint from 15 March 2027 09:00 to 26 March 17:00 in Europe/Amsterdam moved by 7 days keeps 09:00 and 17:00 on the clock, and the days on screen move by 7 |
| `start_after_due` | shows on the due date |

- [ ] **Step 2: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `only_with_a_due_date` | a work item with only a start date is under "Unscheduled work", as in Jira |
| `drag_to_a_day` | one or two edits, and it is there on the first frame after the drop; Escape and losing focus put it back |
| `next_month_while_dragging` | holding it at the left or right edge turns the page after 600 ms |
| `create_on_a_day` | a click gives the due date, dragging over days gives both; summary and type; Enter creates; it is there at once as "New" |
| `more_than_fits` | "+3 more" opens a list of that day |
| `colours` | grey, blue and green by status category, red when late and not done, always with a text in the tooltip and for a screen reader |
| `unscheduled` | a list with search and filters for assignee, priority and status; drag from it onto a day; drag back to it empties the due date |
| `sprints_and_versions` | a click shows status, dates, progress and space; dragging says "Saving…" and stays only when Jira took it; without permission there is nothing to grab |
| `releases_of_other_spaces` | in a business space, "Software release dates" in "View settings" chooses up to 5 other spaces, only for you; their versions show with the name of their space |
| `no_start_field` | without a start date field, or without it on the form of that type, only the due date can be dragged, with the reason as tooltip |
| `keyboard` | arrows go by day, Enter opens, `T` goes to today, Page up and down by month; "Move to a date" in the menu of an entry does what dragging does |
| `view_settings` | first day of the week (the site's when nothing is chosen), weekends, sprints and releases |

- [ ] **Step 3: Build it, and try it on Windows** in BSVA, BSVC and BSVB: drag, stretch, create, unschedule, move a sprint of board 22 and the version of BSVA. Compare the dates with the API. Set the test window's time zone aside: the account's counts.

- [ ] **Step 4: Commit:** `feat: calendar of a space`. Set F111 to `done`.

---

### Task 6: Synced blocks and templates (B205)

**Files:** Create `crates/app/src/editor/templates.rs`, `crates/core/src/adf/synced.rs`. Modify `crates/core/src/{adf,editor,store}.rs`, `crates/app/src/panel/rich_text.rs`, `crates/app/src/editor/{element,insert}.rs`

**Built like this:** `Template`, `built_in` and the setting are in `crates/core/src/templates.rs`, so `try_editor` can send them to Jira. `synced_block` gives a document in which the names of pictures already took their place. The screen gets it through `Around::synced`. Without a selection, "Save as template" takes the whole text.

**With B45:** the table `synced` in `real_id_takes_over`, and search finds the words of a source.

**Interfaces:**
- Consumes: `Node::Whole`, `Editor`, `Act::Paste`, `adf::read`.
- Produces:

```rust
pub enum Block { /* as before */ Synced { id: String, blocks: Option<Vec<Block>> } }   // None: a copy, whose content is elsewhere
/// The content of the source with this id, from the stored descriptions. Also when what comes after the last `/` in `id` is the source's id. An empty id finds nothing.
impl Store { pub fn synced_block(&self, id: &str) -> Result<Option<(u64, Value)>, StoreError>; }
pub enum Act { /* as before */ Unsync { node: u64, content: Vec<Node> } }
pub struct Template { pub name: String, pub document: Value }                    // setting `app.templates`
pub fn built_in() -> Vec<Template>;                                              // decision (DACI), status update, meeting notes, bug report, release steps
```

Skills: `emil-surfaces` for the frame, `emil-forms-and-inputs`, `emil-interaction-details`.

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `source_shows_its_content` | `bodiedSyncBlock` reads as `Synced` with blocks, nested content included; its words are found by search |
| `copy_finds_its_source` | by the same id, and when the id of the copy has more in front of it, as in `x/10234/<id>`; not found gives `None` |
| `found_after_a_change` | a new version of the source's description is used at once; a removed source is `None`; removing a clone of the source changes nothing |
| `blocks_in_a_circle` | the source of A has a copy of B, and that of B a copy of A: a copy inside the content of a copy shows as a link, so it ends; an empty id, `/` and an id of one letter that isn't stored find nothing |
| `still_whole_in_the_editor` | both kinds are one block that can be moved and removed and comes out byte for byte the same; typing inside isn't possible |
| `unsync` | the copy becomes normal nodes with the content, as one step to undo; `media` in it becomes the name of the file, because the picture belongs to the other work item |
| `templates_are_valid` | every built-in one is `same` after `Editor::new` and `document`, and Jira takes it |

- [x] **Step 2: Implement.** A small table `synced(id, item, PRIMARY KEY (id, item))` is written with each description, so nothing has to search all texts. A clone has the same id as its original. The one with the lowest id of a work item counts, and the next takes over when that one goes.

- [x] **Step 3: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `frame` | "Synced" above the content; for a copy also "From ABC-90", which opens it |
| `copy_without_a_source` | "This text lives in another place. Open in browser" |
| `change_opens_the_browser` | "Edit in browser" on both kinds, and `/sync` in the editor offers "Create synced block in browser" |
| `template_from_the_menu` | `/` finds templates by name, next to the other blocks; "Templates" lists them all with a preview; Enter puts it in the text |
| `own_template` | "Save as template" on a selection asks for a name; rename and delete in the list; "Only you see your own templates" |

- [x] **Step 4: Build it, and try it on Windows** with the block on BSVA-2 and a source that you send to BSVA-3 with `scripts/test-jira.sh`. Send each built-in template to a description and compare.

- [x] **Step 5: Commit:** `feat: synced blocks and templates`. Set F065 to `done`. Its notes say that no block made by Jira itself was seen.

---

### Task 7: Goals and Atlassian projects (B206)

The test site has Goals and Projects since 2026-12-25, with "B206 goal" and "B206 project". What that showed: an administrator turns them on under Apps, Platform experiences, and every person needs access to the apps Goals and Projects. Without access, `goals_goalTypes` gives an empty list and `projects_create` answers "Access Denied" with `success: false`, not an error. A new site has the goal types "Objective" and "Key result".

**Files:** Create `crates/core/src/goals.rs`, `crates/app/src/fields/goals.rs`, `crates/core/src/fake_jira/goals.rs`. Modify `crates/core/src/{api,ask,facts,forms,rows,store,sync,fake_jira,lib}.rs`, `crates/core/src/edits/{create,send,stored}.rs`, `crates/core/src/jql/bind.rs`, `crates/app/src/{fields,sample_fields}.rs`, `crates/app/src/fields/choice.rs`, `crates/app/src/panel/fields.rs`, `crates/app/src/all_work/cell.rs`

**Interfaces:**
- Produces:

```rust
pub struct Goal { pub id: String, pub key: String, pub name: String, pub url: String, pub status: Option<String>, pub target: Option<NaiveDate>, pub owner: Option<Person> }
pub enum HomeKind { Goal, Project }                                              // every function here takes which of the two
pub enum FieldKind { /* as before */ Goals, AtlassianProject }
pub trait Questions { /* as before */ fn goals(&self, kind: HomeKind, text: &str) -> Result<Vec<Goal>, ApiError>;   // words, a key or a link
    fn goal_types(&self) -> Result<Vec<Named>, ApiError>; fn create_goal(&self, name: &str, kind: &str) -> Result<Goal, ApiError>; }   // waits for Jira, like a sprint
impl Client { fn graphql(&self, name: &str, query: &str, variables: &Value) -> Result<Value, ApiError>; fn goals_by_id(&self, kind: HomeKind, ids: &[String]) -> Result<Vec<Goal>, ApiError>; }   // POST /gateway/api/graphql, `errors` in a 200 is an error
```

There is no `Change::LinkHome`. A project is a `Change::Field`, because Jira's REST API takes it. Goals are a `Change::Items`, which goes out as one GraphQL request with all links and unlinks in it.

Skills: `emil-forms-and-inputs`, `emil-component-design`, `emil-interaction-details`. When this block comes after the polish block, it also does step 1 of that one for its own parts.

- [x] **Step 1: Find out how it really works**, and write it down here: the value of the field on a work item with one and with two goals; whether linking changes `updated`; the form of `workItemId` (`ari:cloud:jira:<cloud id>:issue/<id>` is the usual one); what `goals_search` gives with a dead token and as someone without Goals; whether `editmeta` lists the field once it is on the screen. Do the same for the field "Atlassian project". Use only operations that are on Atlassian's documentation pages for [Goals](https://developer.atlassian.com/platform/goals/graphql/) and [Projects](https://developer.atlassian.com/platform/projects/graphql/).

Measured on 2026-12-25 and 26:

| Question | Answer |
|---|---|
| The fields | Goals has the custom type `goals`, and Atlassian project `atlas-project`. Their names are translated, and so is `items` in the schema of Goals ("Doelen"), so only the custom type tells what a field is |
| The value | A project is `{"id": "ari:cloud:townsquare:<cloud id>:project/<uuid>"}` without a name. Goals are a list of the same objects, and `null` when there are none |
| Linking a project | `PUT /rest/api/3/issue/{id}` takes the id as a plain string, and `null` clears it. An object is refused with 400. `updated` changes and the change is in the history. `projects_addJiraWorkItemLink` works too, but Jira shows it 2 to 6 seconds later. Jirst uses the REST API |
| Linking a goal | Jira's REST API answers 204 and does nothing. `townsquare { createRelationships }` and `deleteRelationships` work, with the work item as `from` and the goal as `to`, at most 50 at once. Jira's own page uses them too, and they are in Atlassian's documentation. The field shows it within 2 seconds, and `updated` changes. `goals_linkWorkItem` answers `INTEGRATION_DISABLED` on the same site |
| Several goals, one refused | `success: false` with one error, and `relationships` lists the ones that were done. A goal or work item that is gone gives 404 with `INVALID_USER_PERMISSIONS` |
| `workItemId` | `ari:cloud:jira:<cloud id>:issue/<id>` |
| Unlinking a goal that isn't linked | `success: true` |
| Errors | A change gives `{success, errors: [{message, extensions: {statusCode, errorType}}]}` inside `data`. A question gives `errors` next to `data`. Both come with HTTP 200 |
| Dead token | HTTP 401, so `SignIn` |
| Without access to Goals | `goals_goalTypes` gives an empty list |
| `editmeta` | Lists the field once it is on the screen, with only `set` as operation and no allowed values. `createmeta` lists both fields |
| Search | `name LIKE "..."` finds a part of a name, in capitals or not. `\"` and `\\` stay text. Archived ones are left out. `goals_byKey` and `projects_byKey` give 404 for a key that doesn't exist |
| Queries | `Goals = "<id>"` works. The key and the name find nothing, so the filter puts the id in the query |
| Making a project | `projects_create(input: {containerId, name})`, with `containerId` as a `String!`. The answer has the project, with status `pending` |
| Using a new project | Jira refuses it on a work item with 400 for 1.2 to 2 seconds. Jirst waits 3 seconds before it goes on |
| A project of the parent | The field of a child item is `null`, and a query for the project finds only the parent. Jirst looks it up in the local copy, in the panel only |

For the tests the field Goals was added to three screens of BSVC (10080, 10081 and 10082). BSVA has no goals field in its layout.

- [x] **Step 2: Write the failing tests**

| Test | Asserts |
|---|---|
| `goals_of_a_work_item` | the measured value gives the ids; names come from the store, and are asked for once a day |
| `link_and_unlink` | shows at once; both requests; already linked or unlinked counts as done; after a lost connection it looks at the field first |
| `refused_link` | GraphQL answers 200 with `errors`: `Refused` with that text |
| `dead_token_on_graphql` | is `SignIn`, never an empty list |
| `retry_after_as_a_time` | the gateway gives a moment, not seconds: `SlowDown` until then |
| `site_without_goals` | "Could not find activation id record": the field shows "Your site doesn't use Goals yet" with "Open in browser", and nothing keeps asking |
| `search_text_is_quoted` | a quote and a backslash in what someone types stay text in `searchString` |
| `goals_everywhere` | a column with name and status, a group, a filter, and cells that can be changed |
| `create_goal` | name and type, then linked; offline the list has no row to create one, and says why |
| `paste_a_link` | the address of a goal finds it by its key |
| `goals_follow_a_new_work_item` | goals that are filled in for a new work item are linked right after Jira made it |
| `atlassian_project` | the field with custom type `atlas-project`: shows name and status, search with `projects_search`, link and unlink with Jira's REST API; a column, group and filter like goals; "Post an update" opens the browser |

- [x] **Step 3: Build it, and try it on Windows** in BSVA and BSVC. A goal was linked and unlinked in BSVC on 2026-12-26.

- [x] **Step 4: Commit:** `feat: goals and Atlassian projects`. Set F064 and F204 to `done`.
