# JQL and boards implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Open any software board and see the cards Jira shows, filtered, grouped and coloured as you like, without waiting on Jira.

**Architecture:** `jirst-core` keeps a small in-memory `Index` of the fields JQL needs. A JQL engine answers queries from it, and `board::build` turns board settings, your view of the board and the index into columns, swimlanes and cards. Queries the engine doesn't know go to Jira once, and the answer is stored. The app only draws what `build` returns.

**Tech stack:** As in [plan 1](2026-12-23-1-sign-in-and-sync.md), plus chrono-tz 0.10.

**Spec:** [2026-12-23-part-1-boards-design.md](../specs/2026-12-23-part-1-boards-design.md)

This is the second of three plans for part 1. It covers feature map rows F006, F007, F016 to F022 and F126. Each task is one block in [blocks.md](../../blocks.md). Dragging, the work item panel, shortcuts, the command palette and pending edits are in plan 3.

## Global constraints

- The global constraints of plan 1 hold here too.
- Nothing in this plan writes to Jira.
- A query either gets the answer Jira would give, or goes to Jira. The engine never guesses.
- Every difference with Jira that we can't avoid is named on the board itself.
- With 10,000 work items in a release build: `board::build` under 40 ms (20 until B222), switching boards or applying a filter under 100 ms, reading the `Index` at start under 300 ms.
- Screens follow [ui.md](../../ui.md) and use the names in `DESIGN.md`.

## Review focus

1. Someone's Jira is in Dutch. `status = Done` must match the status that Jira calls "Gereed" on screen. (Task 1, 2)
2. A sprint starts or a version is released. Jira doesn't mark their work items as changed, but the board must follow. (Task 1, 3)
3. The board's filter belongs to a colleague and isn't shared. The board still opens. (Task 3)
4. A board is opened for the first time without a connection, or while the first copy is still running. It says so and doesn't look empty. (Task 3, 4)
5. A filter hides every card, or a saved filter names a label that no card has any more. The board says why it is empty and offers "Clear filters". (Task 5)

## What Jira really does

Measured on the test site on 2026-12-24, with `jql/match`, `jql/parse` and `search/jql`. The spaces BTWO, BTWS, BTWT and BTWK there hold the made-up data of block B02, and BELV with the fields and filters that start with "B11" that of B11. Leave them: the tests against Jira use them. `crates/core/src/jql/answers.json` has Jira's answers to almost 700 queries.

**Matching**

- Names match without regard to case. A value matches the name or the id: `status = Done`, `status = 10004`.
- Status and work type match on `untranslatedName`. The translated name doesn't match. `/rest/api/3/resolution` only gives the translated name, while JQL wants the English one.
- `!=`, `not in`, `<` and `>` never match an empty field. `labels != x` skips work items without labels.
- `NOT` turns the operator around: `NOT assignee = a` is `assignee != a`, so it also skips empty fields. `NOT (a OR b)` is `NOT a AND NOT b`. `NOT due > x` is `due <= x`.
- `in (a, EMPTY)` also matches empty fields. `not in (a, EMPTY)` matches filled fields that aren't `a`.
- An unknown value matches nothing with `=`, and every filled field with `!=`. An unknown field, a wrong operator or a bad date matches nothing, also after `NOT`.
- `space` isn't a field on the test site. `GET /field` lists the names that work as `clauseNames`: `project`, `spaceJira`, `worktype`, `cf[10041]`, `Story Points`, `Story Points[Number]`.
- `key > BTWO-5` compares numbers within that space. A key that doesn't exist matches nothing.
- `parentEpic = X` gives X itself, its children and their sub-tasks. It is the exception on empty fields: `parentEpic != X` and `NOT parentEpic = X` give everything else, also work items without a parent.
- `is EMPTY` on `parentEpic`, `project`, `key`, `hierarchyLevel` and `lastViewed` matches nothing. The API gives no value for `lastViewed`.
- `sprint = "BTWS"` finds every sprint with that in its name.
- `statusCategory` takes the ids 2, 4 and 3, the keys `new`, `indeterminate` and `done`, and the names `To Do`, `In Progress` and `Done`.
- `resolution = Unresolved` is the same as `resolution is EMPTY`.
- `fixVersion = 10000` finds the version with that id and the one with that name. `filter = 10001` takes the name first. `sprint = 2` takes only the id, and `sprint = "2"` also looks in the names.
- With several statuses, work types or components of one name, other capitals sometimes find only one of them. `type = Bug` found one that `type = bug` missed.
- `releasedVersions()` and `unreleasedVersions()` leave out archived versions. On custom version fields they often find nothing. `sprint = openSprints()` finds nothing either, only `in` works.
- `filter != X` gives everything that X doesn't, also with empty fields. `NOT filter = X` turns the query of X around.
- The API leaves a custom field out of a work item that doesn't use it. JQL still finds the value it had.

**Dates**

- Times are in the time zone of the account (`timeZone` in `myself`).
- `"2026-12-24"` is midnight at the start of that day. Also valid: `/` for `-`, a time as `HH:mm`, and one digit for month, day or hour.
- Relative: an optional `-` and one or more of `w`, `d`, `h`, `m`, such as `"-4w 2d"`. The `-` counts for all of them. With `+` or without the space it is invalid. `-61d` is exactly 61 times 24 hours, also when the clock changed in between.
- Date fields such as `due` compare whole days: `due <= "71h"` takes the day it is in 71 hours. A due date with a time in it is invalid.
- `startOfDay("-1")` counts in its own unit, on the calendar. In functions, `M` is months and `m` is minutes, `y` and `"+1"` work too, and there is only one number. The start or end comes first: `startOfDay(20h)` is 20:00 today. `startOfHour` doesn't exist. `endOf...` is one millisecond before the next period.
- The first day of the week is a site setting that the API doesn't give. It was Sunday on the test site.

**Order**

- Without a direction, `created`, `updated`, `resolved`, `due`, `priority`, `status` and `type` go down. `key`, `summary`, `assignee` and `Rank` go up.
- Empty comes last going up and first going down.
- Priority and status sort by their place in Jira's list, type by name. The site has only one person, so we don't know how several assignees sort. The last tiebreak is always the key, from high to low. Summaries sort by character without regard to case, so `é` comes after `z`.
- `Rank` puts sub-tasks right after their parent, in their own rank order, also when the parent isn't in the results.
- An unknown field after `ORDER BY` is ignored. A query without `ORDER BY` gives the highest key first, unless it uses a filter with one. Then it takes that order, if all filters in it that have an order have the same.

**Boards**

- Changing rank, or moving a work item to another sprint, changes `updated`, so sync picks it up. Starting a sprint, releasing a version, and renaming a version or component don't.
- A `kanban` board lists its backlog as the first column, also when the backlog is off. Then that column has no statuses.
- `GET /filter/{id}` gives the filter of a team-managed board. `filter/search` leaves it out.
- `/rest/software/1.0/board/{id}/issue` ignores the sub-filter and gives sub-tasks too. It gives epics as well, except on scrum boards. It takes `jql` together with the filter of the board, and up to 5,000 work items per page.
- A team-managed board has type `simple`. `/features` tells whether `jsw.agility.backlog` and `jsw.agility.sprints` are on. With only the backlog on, `/backlog` gave an error on the test site, and no field on the work item tells where it is.
- Epics are never on a scrum board.

## Different from the design

- **Rank isn't fetched again when a board opens.** A new rank changes `updated`, so sync already brings it in.
- **A reopened sprint** counts as closed until its board is opened or one of its work items changes. Asking for every closed sprint would cost too many requests.
- **A renamed person or option of a custom field** keeps its old name here until its work items change. The API has no single list of them. While both names are around, the query goes to Jira.
- **`space` works only where Jira knows it.** The design has it next to `project` everywhere. We take the names from the site, so we never answer a query that Jira itself wouldn't.
- **Version order (`fixVersion < 2.0`), sprint names, resolution names, votes and time tracking go to Jira.** Ids, `openSprints()` and `Unresolved` are answered locally.
- **Hidden values aren't found.** If a custom field isn't used for a work type any more, JQL still finds the old value. The API doesn't show it, so we can't know. `compare_jql` leaves such work items out and prints how many.
- **"Only mine" and "Recently updated" are custom filters of the board**, as in Jira. Team-managed boards don't have them.
- **Sub-tasks are shown in the card of their parent** on boards with one space, and as cards of their own on boards with several. Jira does this since the new board view. A setting per board changes it.
- **Finished work is hidden 14 days after its last change**, as Jira's help describes for kanban boards. Any edit starts the 14 days again. Scrum boards don't hide it.
- **Profile pictures come in part 2** (F127), because many are hosted outside Atlassian. Until then an assignee is a circle with initials.

## Files

| File | Holds |
|---|---|
| `crates/core/src/facts.rs` | The fields JQL and cards need, per work item, and the `Index` of all of them |
| `crates/core/src/jql.rs` | What the rest of core uses: `Query`, `Bound`, errors |
| `crates/core/src/jql/parse.rs` | Text to `Query` |
| `crates/core/src/jql/bind.rs` | Looks up names, dates and functions |
| `crates/core/src/jql/eval.rs` | Matching and sorting |
| `crates/core/src/jql/dates.rs` | Relative dates and `startOf...` |
| `crates/core/src/board.rs` | `BoardSettings`, `BoardView`, `build` |
| `crates/core/src/board/refresh.rs` | The part of sync that fetches settings and Jira's answers for one board |
| `crates/core/examples/compare_jql.rs` | Compares our answers with Jira's |
| `crates/app/src/board.rs` | The board on screen |
| `crates/app/src/board/card.rs`, `filters.rs`, `view_settings.rs` | Card, filter bar, settings of this board |

`store.rs`, `sync.rs`, `api.rs`, `model.rs`, `fake_jira.rs`, `make_site.rs` and `shell.rs` get changes.

---

### Task 1: The local copy knows what JQL asks for (B10)

**Files:** Create `crates/core/src/facts.rs`. Modify `crates/core/src/{api,model,store,sync,fake_jira,lib}.rs`, `crates/core/examples/make_site.rs`

**Interfaces:**
- Consumes: `Store`, `Syncer`, `Client`, `RefKind` from plan 1.
- Produces:

```rust
// model.rs
pub enum RefKind { /* as before */ Version, Component, Sprint }   // Version json has projectId and released, Sprint json has state

// facts.rs
pub struct Named { pub id: Arc<str>, pub name: Arc<str> }       // a label has its text in both
pub enum Fact { Text(Arc<str>), Long, Number(f64), Time(DateTime<Utc>), Date(NaiveDate), Items(Box<[Named]>) }
pub struct Facts { pub id: u64, pub key: Arc<str>, /* fields sorted by id */ }
impl Facts {
    pub fn of(item: &WorkItem) -> Facts;
    pub fn get(&self, field: &str) -> Option<&Fact>;             // by field id, such as "customfield_10019"
    pub fn first(&self, field: &str) -> Option<&Named>;          // status, issuetype, priority, assignee, parent
}
pub struct Index { /* by id, and key to id */ }
impl Index {
    pub fn load(store: &Store) -> Result<Index, StoreError>;
    /// Reads these work items again. Forgets the ones that are gone.
    pub fn reload(&mut self, store: &Store, keys: &[String]) -> Result<(), StoreError>;
    pub fn item(&self, id: u64) -> Option<&Facts>;
    pub fn by_key(&self, key: &str) -> Option<&Facts>;
    pub fn children(&self, id: u64) -> &[u64];
    pub fn iter(&self) -> impl Iterator<Item = &Facts>;
    /// Every id that some work item has in this field, such as all its sprints.
    pub fn ids_in(&self, field: &str) -> impl Iterator<Item = &Arc<str>>;   // by field id, for any field with items
    /// The same with names. Something that was renamed comes once per name, in `ids_in` too.
    pub fn named_in(&self, field: &str) -> impl Iterator<Item = &Named>;
}

// sync.rs
impl Syncer {
    /// Versions, components and sprints. Part of `refresh_references`, and also called by itself.
    pub fn refresh_space_lists(&mut self) -> Result<(), SyncError>;
    pub fn find_week_start(&mut self, now: DateTime<Utc>) -> Result<(), SyncError>;
}

// store.rs
impl Store {
    pub fn references_in_order(&self, kind: RefKind) -> Result<Vec<Reference>, StoreError>;  // Jira's order
    /// Adds or updates these, and leaves all others alone. Tells whether that changed anything.
    pub fn save_references(&mut self, some: &[Reference]) -> Result<bool, StoreError>;
    /// Replaces the versions or components of one space, and leaves other spaces alone.
    /// Tells whether that changed anything.
    pub fn replace_in_space(&mut self, kind: RefKind, space_id: &str, all: &[Reference]) -> Result<bool, StoreError>;
    pub fn time_zone(&self) -> Result<Option<chrono_tz::Tz>, StoreError>;
    pub fn week_start(&self) -> Result<Option<chrono::Weekday>, StoreError>;
}

// api.rs
impl Client {
    pub fn versions(&self, space_id: &str) -> Result<Vec<Reference>, ApiError>;
    pub fn components(&self, space_id: &str) -> Result<Vec<Reference>, ApiError>;
    pub fn sprint(&self, id: &str) -> Result<Reference, ApiError>;
    /// Which of these work items each query finds. A query that Jira can't read finds nothing.
    pub fn matches(&self, ids: &[u64], queries: &[String]) -> Result<Vec<Vec<u64>>, ApiError>;
}
```

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `facts_by_shape` | `"2026-12-24"` is a `Date`, `"2026-12-24T20:59:18.731+0100"` a `Time`, `5.5` a `Number`, a user `Items([accountId, displayName])`, an option `Items([id, value])`, `["a","b"]` two `Items`, and a document or a text over 255 bytes `Long`. `summary` is always `Text`, also when it is `2026-12-24` or 90 Japanese characters |
| `empty_is_absent` | `null`, `[]` and `""` give `None` |
| `comments_stay_out` | a work item with 200 comments has no fact for `comment`, `worklog`, `subtasks` or `issuelinks` |
| `old_copy_gets_facts` | a file with layout 1 opens as layout 2, with facts for every stored work item, the sprints, versions and components of those work items in the lists (what a list already has wins), and nothing else changed |
| `facts_follow_the_work_item` | saving a newer version changes the facts, an older version doesn't, and removing it removes them |
| `reload_moves_and_forgets` | after a key change the old key finds nothing; after a removal `children` of its parent is shorter |
| `references_keep_jiras_order` | priorities come back as Jira listed them, `references` still sorts by name |
| `released_version_is_noticed` | a version is released, no work item changes, and the next `refresh_references` stores `released: true` |
| `started_sprint_is_noticed` | the same for a sprint that goes from `future` to `active` |
| `new_sprint_and_version_are_known_at_once` | after the first copy, and after a change that brings an unknown sprint, version or component, the lists have it in the same round, without a request |
| `closed_sprints_are_not_asked_for` | a sprint that is `closed` in a work item is in the list as `closed`, without a request |
| `reopened_sprint_is_noticed` | a work item brings a sprint as `active` that the list has as `closed`: the list says `active`, and it is asked for again |
| `many_lists_are_fetched_in_parts` | 50 spaces take three rounds, a 429 repeats only that part, a 500 skips only that list, and a new refresh waits |
| `failing_list_or_check_leaves_the_other_lists_alone` | the lists before and after a failing one are stored, also when the check for changes fails |
| `slow_lists_dont_hold_up_removals` | a 429 on a list comes after the removals of that round |
| `one_space_at_a_time` | replacing the versions of one space leaves those of the others |
| `lists_tell_when_they_change` | `refresh_space_lists` sends `ReferencesChanged` when a version, component or sprint changed, and nothing otherwise |
| `missing_sprint_is_no_error` | a 404 for one sprint leaves the others and the round intact |
| `finds_the_week_start` | for a fake that starts on Sunday, and one on Monday, `week_start` is right, on every weekday passed as `now`, also for a work item of a year ago |
| `remembers_the_time_zone` | `Europe/Amsterdam` from `myself` is in the store after one round; an unknown name gives `None` |

- [x] **Step 2: Implement facts.** Decide by the shape of the JSON, not by the field's type. Ids come from `id`, `accountId` or `key`, names from `name`, `displayName` or `value`. For `parent` the name is its key. Leave out `lastViewed`, `votes`, `watches`, `comment`, `worklog`, `subtasks`, `issuelinks`, `timetracking`, `progress` and `aggregateprogress`. Share equal strings, so 10,000 work items take under 100 MB.

- [x] **Step 3: Implement layout 2.** Table `facts(id INTEGER PRIMARY KEY, data TEXT NOT NULL)`, written in the transaction that writes the work item. Column `position INTEGER NOT NULL DEFAULT 0` in `reference`. Going from layout 1 to 2 fills `facts` and the lists of step 4 in one transaction. This happens when the app opens and took 1.3 s for 25,000 work items. `Index::load` reads only `facts`, so it never decrypts descriptions. A change to what `Facts::of` keeps needs a new layout number.

- [x] **Step 4: Implement the new lists** in `refresh_space_lists`. Versions and components: `GET /rest/api/3/project/{id}/version` and `/components` for each copied space. Jira puts whole sprints, versions and components in a work item, as they are at that moment. So saving a work item adds those that the lists don't have, and then sends `ReferencesChanged`. That is where all sprints come from, and it needs no request. `projectId` is added from the space of the work item. A sprint from a work item has `boardId`, and one from `/sprint/{id}` has `originBoardId`. Sprints: `GET /rest/agile/1.0/sprint/{id}` for each one in the list that isn't `closed`. A 403 or 404 for a sprint or a space skips it and keeps what is stored. If a work item says that a closed sprint is open, the list takes that over, because sync doesn't ask for closed sprints. Do this after the first copy too. A site with hundreds of spaces needs a thousand requests, so `Syncer::round` fetches and stores at most 40 lists, after the removals, and the next round goes on where it stopped. `refresh_space_lists` does all of them at once. After a 429 it repeats that part. After another error it stores what it has and skips only the list that failed, until the next refresh. A new refresh waits until the last one is done.

- [x] **Step 5: Implement time zone and first day of the week.** `check_sign_in` stores `timeZone` as setting `me.time_zone`. For the week, take one stored work item, created on day D in that time zone. For i = 0 to 7, ask `created >= startOfWeek("Nd")` with N = D minus (today minus i), in days, all in one `POST /rest/api/3/jql/match` (at most 10 queries and 50 ids). The week started on today minus the highest i that matches. If i = 7 matches, or i = 0 doesn't, our clock is wrong and the day stays unknown. Take a work item that was created between 2:00 and 22:00, because a clock change in between can shift midnight by an hour. Store it as `me.week_start`, once per 24 hours. An error here isn't shown. A new time zone or first day sends `ReferencesChanged`. Without a stored work item, or after an error, leave it unknown.

- [x] **Step 6: Give `make_site.rs` real boards.** Work items get a status, work type, priority, assignee (12 people and none), up to 3 labels, a parent, a rank and dates. One in ten is a sub-task. Board 1 finds all 10,000. Statuses, priorities and work types get references.

- [x] **Step 7: Run all tests. Commit:** `feat: facts for JQL in the local copy`.

---

### Task 2: JQL engine (B11)

**Files:** Create `crates/core/src/jql.rs`, `crates/core/src/jql/{parse,bind,eval,dates}.rs`, `crates/core/examples/compare_jql.rs`

**Interfaces:**
- Consumes: `Index`, `Facts`, `Fact`, `Store` from task 1.
- Produces:

```rust
pub fn parse(text: &str) -> Result<Query, JqlError>;             // JqlError { at: usize, message: &'static str }
pub struct Query { pub clause: Option<Clause>, pub order: Vec<Order> }
/// What names in a query refer to. Made from the references in the store.
pub struct Names { /* fields, statuses, work types, priorities, versions, components, sprints, filters, spaces, account id, zone, week */ }
impl Names { pub fn load(store: &Store, account_id: &str) -> Result<Names, StoreError>; }
/// Jirst can't answer this. `part` is the piece that Jira has to look at, such as `membersOf()`.
pub struct NotLocal { pub part: String }
impl Query { pub fn bind(&self, names: &Names, index: &Index, now: DateTime<Utc>) -> Result<Bound, NotLocal>; }
impl Bound {
    pub fn matches(&self, item: &Facts) -> bool;
    /// Going through all sort keys once is much faster than comparing two work items at a time.
    pub fn sort(&self, items: &mut Vec<&Facts>, index: &Index);
}

// api.rs
impl Client {
    /// The sub-filter and custom filters of a board. For `compare_jql`; B12 reads all settings.
    pub fn board_queries(&self, board_id: &str) -> Result<Vec<String>, ApiError>;
}
```

- [x] **Step 1: Write the failing parser tests**

```rust
#[test] fn binds_and_before_or() {
    assert_eq!(show("type = Bug or type = Epic and due is empty"), "(type = Bug OR (type = Epic AND due IS EMPTY))");
    assert_eq!(show("!a=1 && not (b=2 || c=3)"), "(NOT a = 1 AND NOT (b = 2 OR c = 3))");
}
#[test] fn reads_values_like_jira() {
    for (text, value) in [("l = a.b", "a.b"), ("l = High-ish", "High-ish"), ("l = -5", "-5"), ("l = 日本", "日本"),
                          (r#"l = "a \"b\" \u0041""#, "a \"b\" A"), ("l = 'it\\'s'", "it's"), (r"l = a\ b", "a b")] {
        assert_eq!(first_value(text), value, "{text}");
    }
}
#[test] fn refuses_what_jira_refuses() {
    for text in ["status = In Progress", "l = a/b", "l = a@b", "l = and", "l in ()", "l in (a,)", "l <> a", "l = \"a",
                 "l = a and", "l = a, b", "l = a order by", "(l = a"] {
        assert!(parse(text).is_err(), "{text}");
    }
}
```

`reads_every_operator` covers `=`, `!=`, `<`, `>`, `<=`, `>=`, `~`, `!~`, `in`, `not in`, `is`, `is not`, `was`, `changed` and their predicates, field names in quotes, `cf[10041]`, `Name[Type]`, nested lists, functions with and without arguments, `null`, and `ORDER BY` alone. `EMPTY` in quotes is a normal value. `deep_nesting_is_an_error` gives 10,000 opening brackets and expects an error, not a crash.

- [x] **Step 2: Implement the parser** by hand, recursive descent, at most 100 levels deep, together with the filters in it. No parser library.

- [x] **Step 3: Write the failing matching tests.** One table test, `answers_like_jira`, with the queries and answers under "What Jira really does". Its data is a copy of the 38 made-up work items in BTWO, BTWS and BELV. Get the expected keys once from `jql/match` with a fixed list of at least 120 queries. Store the queries, the keys and the time of asking, which is `now` in the test. Replace the account id and name with a made-up person before anything goes into the repo. Next to it:

| Test | Asserts |
|---|---|
| `translated_status` | `status = Done` matches the status with name "Gereed" and untranslated name "Done"; `status = Gereed` is `NotLocal` |
| `goes_to_jira` | each query in step 4's list gives `NotLocal`, also deep inside `AND`, `OR` and `NOT` |
| `saved_filter_inside_a_query` | `filter = 10001` works by id and name; a filter that contains itself, or that we don't have, is `NotLocal` |
| `days_in_the_accounts_time_zone` | at 23:30 UTC, `startOfDay()` for Europe/Amsterdam is the next day; on both days that the clock changes, a day has 23 or 25 hours |
| `week_functions_need_the_week_start` | unknown first day gives `NotLocal`, Sunday and Monday give different answers |
| `unknown_sprint_or_version` | `openSprints()` and `unreleasedVersions()` are `NotLocal` while a work item has a sprint or version that `Names` doesn't have |
| `old_sprints_stay_local` | work items with one closed and one active sprint: `openSprints()` and `closedSprints()` are answered here |
| `unknown_key` | `parentEpic = OLD-5` and `key = OLD-5` are `NotLocal` when the index doesn't have OLD-5 |
| `renamed_component` | after a rename the new name matches and the old one is `NotLocal`, without a change to the work item |
| `sorts_like_jira` | the orders under "Order", with empty fields, ties and sub-tasks |

- [x] **Step 4: Implement `bind`.** Move `NOT` inward first, as described above. `NotLocal` for:
  - a field that isn't in `clauseNames` of `/field`, except `parentEpic`, `filter` with its aliases, and `hierarchyLevel`, which aren't listed there;
  - `~`, `!~`, `was`, `changed`, and every function outside `currentUser`, `now`, `startOf...`, `endOf...`, `openSprints`, `closedSprints`, `futureSprints`, `releasedVersions`, `unreleasedVersions`, `standardWorkTypes`, `subtaskWorkTypes` and the old names of the last two (`standardIssueTypes`, `subTaskIssueTypes`);
  - a status, work type, priority, space, version, component, person or option that we can't find; a person looked up by email; sprint and resolution names always;
  - anything with a date while the time zone is unknown, and `startOfWeek` and `endOfWeek` while the first day of the week is;
  - any name or function of a status, work type, priority, space, version, component or sprint while `Index::ids_in` has an id that `Names` doesn't;
  - a value that is the id of one and the name of another, and a name that several have in other capitals than the query;
  - a person whose name changed or that two people have;
  - `=` and `!=` with a function that stands for several, such as `openSprints()`, and any function on a custom version field;
  - `is` with anything but `EMPTY`, and `=` with a list;
  - `parentEpic` of something above the level of epics;
  - `endOfMonth` with months that ends before the last day, and a time that the clock skips or has twice;
  - a key or id of a work item in `key`, `parent` or `parentEpic` that the index doesn't have: it can be an old key, or a work item that isn't copied;
  - `is EMPTY` and `is not EMPTY` on `parentEpic`, `project`, `key` and `hierarchyLevel`;
  - `<` and `>` on anything but dates, numbers, keys, priorities and `hierarchyLevel`;
  - two fields with the same name, unless `Name[Type]` picks one;
  - a field type not in this list: status, statusCategory, issuetype, priority, resolution, project, assignee, reporter, creator, version, component, labels, created, updated, resolved, due, parent, key, hierarchyLevel, sprint, and Jira's own custom fields of type user, version, label, option, option list, number, date and datetime. Custom fields of apps can have values that Jira finds in another way than it shows them. So `timespent` and the other time tracking fields, `votes`, `watchers` and `lastViewed` go to Jira;
  - an invalid date or an operator the field doesn't have;
  - `ORDER BY` with a field outside `Rank`, `created`, `updated`, `resolved`, `due`, `priority`, `status`, `type`, `key`, `summary`, `assignee`, and `assignee` while several people have work items.

  Labels need no lookup: they can't be renamed, so a label that no stored work item has matches nothing. Statuses, work types, priorities, spaces, versions and components are looked up in `Names` and compared by id, because the names inside work items can be old or translated. People and options are looked up in the index. An account id that isn't there finds nothing, and so does any option of a field that is empty everywhere.

- [x] **Step 5: Implement matching and sorting.** Sprint states and released versions come from `Names`, not from the work item, because the state in there can be old.

- [x] **Step 6: Compare with Jira.** `compare_jql.rs` makes a copy in a temporary folder, as `copy_site.rs` does, and only reads from Jira. For every query of `answers_like_jira`, every saved filter, sub-filter and custom filter on the site, it asks `jql/match` about up to 200 work items: 50 ids and 10 queries per request, waiting when Jira says so. It puts the signed-in account in place of the made-up person. It prints per query "same", "goes to Jira", or the number of differences, never keys or text from Jira. It exits with an error if there is a difference, or if a query of `answers_like_jira` that we answer in the test goes to Jira here.

Run: `JIRST_SITE="$(cat ~/.config/jirst/test-site)" JIRST_EMAIL="$(cat ~/.config/jirst/test-email)" JIRST_TOKEN_FILE=~/.config/jirst/test-token cargo run -p jirst-core --example compare_jql`. Expected: no differences.

- [x] **Step 7: Measure.** `cargo bench` isn't set up and isn't needed: an ignored test `ten_thousand_in_time` matches and sorts 10,000 generated work items with a query of five clauses. Run with `--release -- --ignored`. Expected: under 5 ms.

- [x] **Step 8: Run all tests. Commit:** `feat: JQL engine`. Set F006 and F007 to `done`.

---

### Task 3: What is on a board (B12)

**Files:** Create `crates/core/src/board.rs`, `crates/core/src/board/refresh.rs`. Modify `crates/core/src/{api,store,sync,fake_jira,lib}.rs`

**Interfaces:**
- Consumes: `Index`, `Names`, `parse`, `Bound`.
- Produces:

```rust
pub enum BoardKind { Kanban, Scrum, Team { sprints: bool, backlog: bool } }
pub enum LimitCounts { None, All, WithoutSubtasks }
pub struct Column { pub name: String, pub statuses: Vec<String>, pub min: Option<u32>, pub max: Option<u32> }
pub struct CustomFilter { pub id: u64, pub name: String, pub jql: String }
pub struct Sprint { pub id: u64, pub name: String, pub goal: Option<String>, pub end: Option<DateTime<Utc>> }
pub enum Backlog { None, Statuses(Vec<String>), Items(Vec<u64>), Unknown }   // Statuses of a kanban board, empty while its backlog is off
pub struct BoardSettings { pub id: String, pub kind: BoardKind, pub filter: Option<String>, pub sub_filter: Option<String>,
    pub columns: Vec<Column>, pub limits: LimitCounts, pub custom_filters: Vec<CustomFilter>,
    pub active_sprints: Vec<Sprint>, pub backlog: Backlog, pub rank_field: String }

/// How this person looks at this board. Stored as setting `app.board.<id>`; unknown or damaged JSON gives the default.
#[derive(Serialize, Deserialize, Default)] #[serde(default)]
pub struct BoardView { pub filters: Filters, pub swimlanes: Swimlanes, pub queries: Vec<NamedQuery>, pub colours: Colours,
    pub hide_done_after: HideDone, pub subtasks: Option<Subtasks>, pub epics: Option<bool>,
    pub collapsed_columns: Vec<String>, pub collapsed_lanes: Vec<String> }
pub struct Filters { pub text: String, pub assignees: Vec<Option<String>>, pub parents: Vec<Option<String>>,
    pub labels: Vec<Option<String>>, pub work_types: Vec<String>, pub sprints: Vec<u64>, pub custom: Vec<u64> }  // None: "Unassigned", "No parent", "No label"; work types by name, the rest by id
pub enum Swimlanes { None, Assignee, Epic, Stories, Priority, Queries, Space }
pub struct NamedQuery { pub name: String, pub jql: String }
pub enum HideDone { After(u16) /* days, default 14 */, Never }
pub enum Subtasks { InParent, AsCards }

pub enum Answer { Ids { ids: Vec<u64>, at: DateTime<Utc> },     // in Jira's order
    Refused { message: String } }                                // Jira's own words, for the screen only
pub struct Answers { /* by query; the board's own filter is the query "" */ }
pub fn build(settings: &BoardSettings, view: &BoardView, index: &Index, names: &Names, answers: &Answers, now: DateTime<Utc>) -> Board;

pub struct Board { pub columns: Vec<ColumnHead>, pub lanes: Vec<Lane>, pub options: FilterOptions, pub notes: Vec<Note>,
    pub hidden_done: usize,
    pub asks: Vec<String>,       // queries that Jira has to answer; "" is the board's own filter
    pub spaces: Vec<String> }    // ids of the spaces its work items are in
/// By name, `None` last. Every team-managed space has its own "Task", so work types come once per name.
pub struct FilterOptions { pub assignees: Vec<Option<Named>>, pub parents: Vec<Option<Named>>, pub labels: Vec<Option<Named>>, pub work_types: Vec<Named> }
pub struct ColumnHead { pub name: String, pub total: usize, pub shown: usize, pub counted: usize, pub limit: Limit }
pub enum Limit { Fine, Over, Under }
pub struct Lane { pub id: String, pub title: String, pub item: Option<u64>, pub count: usize, pub cells: Vec<Vec<Card>> }  // one cell per column
pub struct Card { pub id: u64, pub subtasks: Vec<u64>, pub parent_key: Option<Arc<str>>, pub colour: Option<CardColour> }
pub enum Note { AnsweredByJira { part: String, at: DateTime<Utc> }, BacklogUnknown,
    NeedsJira { jql: String, part: String }, Refused { jql: String, message: String },   // jql is "" for the board's own filter
    EpicsLeftOut { count: usize }, OnlyCopiedSpaces, NotCopied { count: usize },
    HiddenValues { field: String } }                             // a query looks at this custom field, see "Different from the design"

pub enum CardColour { Red, Orange, Yellow, Green, Teal, Blue, LightBlue, Purple, Grey }
pub enum Colours { Off }                                         // task 5 adds the rest

// sync.rs
pub struct OpenBoard { pub id: String, pub asks: Vec<String>, pub spaces: Vec<String> }
impl SyncHandle { pub fn open_board(&self, board: Option<OpenBoard>); }
pub enum SyncEvent { /* as before */ BoardChanged { id: String },    // new settings, answers or sprints are stored; versions and components send ReferencesChanged
    BoardFailed { id: String, reason: String } }                 // Jira doesn't give the settings of this board

// refresh.rs
impl Syncer {
    pub fn refresh_board(&mut self, id: &str) -> Result<(), SyncError>;
    pub(crate) fn ask_jira(&mut self, id: &str, asks: &[String]) -> Result<(), SyncError>;
}
// store.rs
impl Store {
    pub fn board_settings(&self, id: &str) -> Result<Option<BoardSettings>, StoreError>;
    pub fn board_answers(&self, id: &str) -> Result<Answers, StoreError>;
    pub fn board_view(&self, id: &str) -> Result<BoardView, StoreError>;
    pub fn set_board_view(&mut self, id: &str, view: &BoardView) -> Result<(), StoreError>;
}
```

Only the sync thread talks to Jira. It already waits when Jira asks for that, stops at a dead token and closes the store before signing out, so boards get all of that too.

- [x] **Step 1: Write the failing tests for `build`**

| Test | Asserts |
|---|---|
| `cards_per_column_in_rank_order` | statuses decide the column; an unmapped status isn't on the board; order follows the filter's `ORDER BY` |
| `kanban_backlog_is_not_on_the_board` | the first column of a `kanban` board never shows; its statuses are left out |
| `column_without_statuses_stays` | an empty column elsewhere is shown |
| `sub_filter_hides_released_work` | with `fixVersion in unreleasedVersions() OR fixVersion is EMPTY`, a card disappears once its version is released |
| `scrum_shows_active_sprints_only` | cards of two active sprints show, future and closed ones don't; without an active sprint the board has no cards |
| `epics` | never on scrum and team-managed boards; on kanban boards they are cards while the backlog is off and not while it is on, because Jira doesn't share that setting; `view.epics` overrides both. Left out by that guess: `EpicsLeftOut` with their number, and no note once `view.epics` is set |
| `finished_work_is_hidden_after_14_days` | status category done and `updated` over 14 days ago: hidden and counted in `hidden_done`; not on boards with sprints; 14 days exactly still shows |
| `limits` | `max` 4 with 5 cards is `Over`, `min` 2 with 1 is `Under`; `WithoutSubtasks` doesn't count sub-tasks; a filter changes `shown`, never `limit` |
| `subtasks_go_in_their_parent` | one space: in the parent's card, whatever their own status; several spaces: own cards with `parent_key`; a sub-task whose parent isn't on the board gets its own card |
| `filters_combine` | within one field any value, between fields all; custom filters all; text finds key and summary, ignoring case |
| `subtask_that_matches_keeps_its_parent` | filtering on a sub-task's assignee shows the parent's card with only that sub-task; a parent that matches keeps all of them |
| `finished_subtasks_stay_with_their_parent` | an old finished sub-task still shows in the card of its parent, and goes with it when that is hidden; an unfinished one gets its own card |
| `team_backlog_is_not_on_the_board` | work items in `Backlog::Items` and their sub-tasks are left out |
| `options_come_from_the_board` | only people, parents, labels and types that are on the board, before filtering, plus any that are chosen now |
| `query_needs_jira` | an unknown part of the board's own filter gives `NeedsJira` and no cards; with a stored answer `AnsweredByJira` and those cards; a sub-filter, custom filter or swimlane query without an answer hides or groups nothing and gives `NeedsJira`; a filter that is off gives no note; a query that `parse` can't read goes to Jira too |
| `query_that_jira_refuses` | `Refused` with Jira's message; the query hides nothing, and the other queries work |
| `spaces_that_arent_copied` | with chosen spaces every board has `OnlyCopiedSpaces`; ids in an answer that the index doesn't have give `NotCopied` with their number |
| `hidden_values` | one `HiddenValues` per custom field that a query on the board looks at, and none for Jira's own fields such as `status`. `Bound` has to tell which fields those are |
| `asks` | every query that is on and that Jira has to answer is in `asks`, once, also when an answer is stored |
| `unreadable_filter` | `filter: None` uses the answer for `""` |
| `swimlanes` | each kind of lane, in the order below, with empty lanes left out |

Lane order: assignees and spaces by name with "Unassigned" last; epics and stories by rank, then "Work items without parent" and "Other work items"; priorities high to low; queries as listed, each card in the first that matches, then "Everything else". For `Stories`, sub-tasks are cards and their parent is the title of the lane.

- [x] **Step 2: Implement `build`.** It is a pure function: no store, no clock. Bind each query once per call, and read each work item once: most of the time goes into looking up fields. A sub-task counts for the sprint and backlog of its parent, and for the epic of its parent in filters and swimlanes. `Names` doesn't have the chosen spaces yet. Add them for `OnlyCopiedSpaces`.

- [x] **Step 3: Write the failing tests for `refresh_board` and `ask_jira`**

| Test | Asserts |
|---|---|
| `reads_settings_of_each_kind` | kanban, scrum, team-managed with and without sprints, with the JSON shapes from the test site |
| `filter_of_someone_else` | a 400, 403 or 404 on the filter gives `filter: None`, and `ask_jira` with `""` stores all ids of the board |
| `local_board_asks_nothing` | with empty `asks` there is no `/issue` request |
| `opens_during_the_first_copy` | `open_board` between two pages of the first copy is answered before the next page |
| `open_board_stays_fresh` | a sprint started or a version released by someone else is in the store within 5 minutes, with `BoardChanged` for the sprint and `ReferencesChanged` for both; without a change there is no event |
| `completed_sprint_is_closed` | a stored active sprint of this board that is missing from `/sprint?state=active` is asked for by id, and stored as `closed` |
| `one_bad_query` | a 400 for `foo = 1` is stored as `Refused`, the query next to it gets its answer, and the round goes on; the bad one is asked again only when the board opens, or when `asks` or its filter changes. A 403 or 500 for one query leaves the ones after it alone too |
| `new_filter_needs_new_answers` | another filter on the board makes all its answers due. A filter that we can't see can change unnoticed, so then they are asked again with every refresh of the settings |
| `lists_of_many_spaces_dont_hold_up_sync` | a board with 100 spaces and a 429 halfway: each round checks for changes first, and goes on with the lists where it stopped |
| `last_answer_stays_without_a_connection` | turning a filter off and on again while offline keeps its last answer |
| `new_work_type_brings_the_lists` | a work item with a work type, status, priority or space that the lists don't have makes sync fetch them in that round, or once the last time is 5 minutes ago. Also during the first copy. Without that, a new kind of epic would be a card |
| `slow_board_lets_the_rest_go_first` | after a 429 on the open board, the next round does the rest of sync first and then that board, which goes on with the queries that have no answer yet. The first copy isn't stopped either |
| `answers_of_an_old_filter_are_gone` | another filter on the board deletes its answers in the same transaction |
| `server_error_on_the_settings_leaves_the_answers_alone` | a 500 while `myself` works is about this board: tried again after 5 minutes, and its queries are still asked |
| `lists_that_wait_stay_in_front` | the versions and components of the last spaces of a large board also get their turn |
| `bad_board_during_the_first_copy` | a 400, 403, 404 or 500 for a board between two pages sends `BoardFailed`, also when it has settings, and the first copy finishes |
| `waits_with_the_rest` | while Jira asked us to wait, `open_board` sends no request, and a 429 on a board request makes all of sync wait |
| `closed_board_is_left_alone` | after `open_board(None)` there are no more requests for it |
| `asks_custom_filters_within_the_board` | `summary ~ x` goes to `/rest/software/1.0/board/{id}/issue` with that `jql` and `fields=id` |
| `team_backlog` | backlog on and sprints off: ids from `/backlog` become `Backlog::Items`; an error there gives `Backlog::Unknown` |
| `failure_keeps_the_old_settings` | `Offline` halfway changes nothing in the store |
| `dead_token_keeps_answers` | an empty answer from an anonymous Jira doesn't replace the stored one |
| `settings_come_in_by_themselves` | after the first copy, each sync round fetches the settings of up to 5 boards that have none yet; a board that fails is tried again an hour later |

- [x] **Step 4: Implement both.** `open_board` puts the board in a slot shared with the sync thread and wakes it, like the stop flag does. Sync looks at the slot at the start of a round, between pages, and before each board that it fetches in the background. It fetches the settings when a board opens and every 5 minutes after that, or every minute for `Backlog::Items`. It asks Jira's answers when `asks` changes, and again after changes came in, at most once a minute. Ask each query by itself. `SignIn`, `SlowDown`, `Stopped` and errors of the store end the round as they do now. Any other error concerns only this board: it never ends the first copy or a round, isn't shown as "Sync failed", and the board is tried again after `RETRY_PART` or when it is opened again. After `Offline`, `myself` tells a server error about one board from a lost connection. Without a connection, try the open board again 5 seconds later, which is in the next round or a few pages on. A failure of the settings stays on the screen when the answers work again, so `BoardFailed` comes once more after that `BoardChanged`. After a failure, the next refresh that works always sends `BoardChanged`, also without a change.

  Requests for settings: `/rest/agile/1.0/board/{id}/configuration`, `/quickfilter`, `/features` (only type `simple`), `/sprint?state=active` (only with sprints), `/rest/api/3/filter/{id}`. For a `kanban` board the first column becomes `Backlog::Statuses`, also when it has none. Save everything in one transaction, after `myself` proved that Jira still knows us. The active sprints go into the references with `save_references`. The versions and components of `spaces` go to the front of the lists that sync still has to fetch, every 5 minutes, because a board can have hundreds of spaces. When any of this changes a version, component or sprint, also send `ReferencesChanged`, whichever board is open. Layout 3 adds `board(id TEXT PRIMARY KEY, settings TEXT NOT NULL)` and `answer(board_id, jql, ids, message, at, PRIMARY KEY(board_id, jql))`, where a refused query has a `message` and no `ids`. Answers for queries that are no longer in `asks` are deleted once Jira answered the ones that are.

- [x] **Step 5: Compare with Jira.** On the test site, for every board: before hiding, sub-filter and backlog, the ids that `build` starts from equal the ids of `/rest/software/1.0/board/{id}/issue`, in the same order. `compare_jql.rs` does this.

- [x] **Step 6: Measure.** Ignored test `big_board_in_time`: a board with 10,000 cards, 12 assignee lanes and 2 custom filters builds in under 20 ms with `--release`. The fastest of 20 took 18.6 and 20.4 ms in two runs on a computer that was also building other blocks, and 31 ms in a busier one. Measure again at the end of the part, when nothing else runs.

- [x] **Step 7: Run all tests. Commit:** `feat: board contents`.

---

### Task 4: The board on screen (B13)

**Files:** Create `crates/app/src/board.rs`, `crates/app/src/board/{card,tests}.rs`. Modify `crates/app/src/{shell,ui,testing}.rs`, `crates/core/src/{store,sync,jql/bind}.rs`, `crates/core/examples/make_site.rs`

**Interfaces:**
- Consumes: `build`, `SyncHandle::open_board`, `SyncEvent::BoardChanged`, `Store::board_settings`, `Index`, the card and column styles of B09.
- Produces: `BoardArea` with `pub fn open(&mut self, board_id: &str, cx: &mut Context<Self>)`, `pub fn board(&self) -> Option<&Board>`, `pub fn change_view(&mut self, change: impl FnOnce(&mut BoardView), cx: &mut Context<Self>)`, `pub fn select(&mut self, card: Option<u64>, cx: &mut Context<Self>)` and `BoardEvent::Selected(u64)`. Plan 3 opens the work item panel from it. `BoardEvent::Watch` goes to `SyncHandle::open_board`, because `Shell` has the handle. `LocalCopy` in `shell.rs` is the store that both use, and closing it waits for whoever is reading the index.

Skills: `emil-design-foundations`, `emil-surfaces`, `emil-performance`, `emil-ui-polish`, `emil-break-ui`, `emil-fix-layout-shift`.

- [x] **Step 1: Write the failing screen tests.** They fill a store and send `SyncEvent`s by hand, as the tests of `Shell` do now.

| Test | Asserts |
|---|---|
| `shows_the_last_board_at_start` | cards from the store are there on the first frame that has the index, without any request |
| `a_change_moves_the_card` | after `WorkItemsChanged`, the card is in its new column, and the scroll position of every column is the same |
| `first_time_offline` | "Jirst hasn't opened this board before. It needs a connection once." with "Try again" |
| `board_that_fails` | `BoardFailed` without stored settings: "Jira can't open this board", the reason, "Try again" and "Open in browser"; while the status is `Offline`, the text of `first_time_offline` wins |
| `follows_a_release` | a version is released in the store, `ReferencesChanged` comes in, and the card with that version disappears |
| `release_found_by_another_board` | A's refresh stores a release while B is open, and the card disappears from B |
| `changes_while_loading` | a `WorkItemsChanged` that comes in while the index loads is on the board once it is loaded |
| `during_the_first_copy` | cards that are in show; below them "Still copying work items. Some cards may be missing." until the first copy is done |
| `empty_boards_say_why` | no active sprint: "No active sprint"; no work items: "No work items on this board"; `NeedsJira` for the board's own filter: "Waiting for Jira to answer this board's filter", and offline "Jira has to answer this board's filter, and there is no connection"; `Refused`: "Jira doesn't accept this board's filter" with its message |
| `notes_are_visible` | "Jira answered part of this board 5 min ago" with the part in the tooltip, "Jira doesn't share which cards are in the backlog, so they are all here", "3 epics aren't shown" with "Show them", "Only the spaces you copied are here", "4 work items aren't copied yet", "Waiting for Jira to answer a filter" and "Jira doesn't accept a filter", both with the query in the tooltip. `BoardFailed` with stored settings: "Jirst couldn't refresh this board. It may be out of date." with the reason in the tooltip and "Try again", until the next `BoardChanged` |
| `limits_are_not_only_colour` | a column over its limit reads "5, max 4" for a screen reader and on screen |
| `hidden_done` | "12 finished items hidden" under the last column, with "Show" |
| `thousands_of_cards` | with 10,000 cards, only cards near the visible part are drawn |
| `switching_twice_fast` | opening A, B and A again ends on A, and a late `BoardChanged` for B doesn't change the screen |

- [x] **Step 2: Load the index** on a background thread at start, then keep it in `BoardArea`, the only one that uses it so far. Collect the keys of every `WorkItemsChanged` that comes in while it loads, and reload them right after. After that, on `WorkItemsChanged` reload those keys, and rebuild at most every 100 ms. On `ReferencesChanged` load `Names` again and rebuild. Rebuild every minute too, because "last 24 hours" moves.

- [x] **Step 3: Build the board.** Column names stay in view while you scroll down, with their count ("7", or "3 of 7" while filtering). Columns are at least 240 px wide and the board scrolls sideways. A column can be collapsed. Each column is a virtual list. A card shows summary, parent, then work type, key, priority and assignee, as in Jira. The lines about the board are below the columns, so a line that comes in never moves a card. Summaries wrap to at most 4 lines. A card with sub-tasks shows "1 of 3 done", which opens the list in the card. Scrum boards show the sprint's name, goal and days left. A click selects a card. A click on the key opens the work item in the browser.

- [x] **Step 4: Connect sync.** `open` draws from the store first. With stored settings it calls `open_board` only after the first build, because `asks` is empty before that and answers outside `asks` are deleted. Without stored settings it calls `open_board` at once. When a build gives other `asks` or `spaces`, call it again. Forget the failure of an earlier visit: sync says `BoardFailed` again if it still fails. `BoardChanged` for the open board loads its settings, its answers and `Names`, and rebuilds. For another board it does nothing.

- [x] **Step 5: Try it on Windows** with the test site and with `make_site`: all five boards, light and dark, 900 px and full width. Compare the cards per column with what the API gives for each board. Change a status with `scripts/test-jira.sh` and see the card move within 20 seconds.

- [x] **Step 6: Measure** with `make_site` and `JIRST_TIMING=1`, which also prints the time from opening a board to its first frame. Debug build on Windows, from the click to the first frame: 97 to 193 ms for a board of 10,000 cards, 14 to 31 ms for the boards of the test site. The board that opens at start waits for the index: about 570 ms with 10,000 cards, 63 ms on the test site. The release build is measured at the end of part 1.

- [x] **Step 7: Commit:** `feat: boards`. Set F016, F017 and F018 to `done`.

---

### Task 5: Filters, swimlanes and card colours (B14)

**Files:** Create `crates/app/src/board/{filters,lanes,view_settings}.rs`. Modify `crates/core/src/{board,jql/bind}.rs`, `crates/app/src/{board,theme,ui}.rs`, `crates/app/src/board/card.rs`, `DESIGN.md`

**Interfaces:**
- Consumes: `BoardArea::change_view`, `FilterOptions`, `Swimlanes`, `parse`, `Query::bind`.
- Produces:

```rust
pub enum ColourBy { Off, WorkType, Priority, Assignee, Queries }
pub struct Colours { pub by: ColourBy, pub work_types: BTreeMap<String, CardColour>, pub priorities: BTreeMap<String, CardColour>,
    pub assignees: BTreeMap<String, CardColour>, pub queries: Vec<ColourQuery> }   // maps hold only what was changed
pub struct ColourQuery { pub jql: String, pub colour: CardColour }
```

A struct, because Jira keeps the colours of each way when you switch between them.

Skills: `emil-forms-and-inputs`, `emil-component-design`, `emil-interaction-details`, `emil-touch-and-accessibility`, `emil-unslop-design`.

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `default_colours` | tasks blue, sub-tasks light blue, bugs red, stories purple, epics orange; priorities take the nearest colour to Jira's `statusColor` that a higher one doesn't have, because Jira's are two reds and two greys; people get one that stays the same between starts |
| `first_matching_query_gives_the_colour` | `type = Bug` red before `assignee = x` green: that person's bugs are red; no match is grey |
| `old_view_still_loads` | JSON without the new fields or with unknown fields loads the rest |

- [x] **Step 2: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `filter_bar` | text field, assignee circles, then Parent and Label only when the board has any, Work type with two or more as in Jira, and Sprint only with two or more active sprints |
| `more_people_than_fit` | six circles, then "+7" with a searchable list |
| `filters_stay_after_a_restart` | the same filters and cards |
| `custom_filters_are_buttons` | in Jira's order, the first five as buttons and the rest under "More filters"; two on at once show cards that match both |
| `nothing_matches` | "No cards match your filters" with "Clear filters" |
| `gone_label_can_be_cleared` | a chosen label that no card has is still listed as chosen |
| `lanes_collapse` | one lane, all lanes, and it stays after a restart |
| `lane_query_with_a_mistake` | shows the message of `JqlError` under the field and keeps the last good lanes |
| `lane_query_for_jira` | "Jira answers this one" next to the field; the cards come after the answer; `Refused` shows Jira's message under the field |
| `settings_are_only_mine` | the panel says "Only you see these settings. Jira doesn't share its own with other apps." |

- [x] **Step 3: Build the filter bar** above the columns. Typing filters on each keypress. Choosing a value applies at once. "Clear filters" shows while any filter is on.

- [x] **Step 4: Build "View settings"**, a panel on the right: group by (None, Assignee, Epic, Sub-task, Priority, Queries, Space), hide finished work after (1, 7, 14, 28 or 60 days, or never), sub-tasks in their parent or as cards, epics as cards (kanban with backlog only), card colours. Queries can be added, renamed, reordered and removed. The first time you choose Queries, the list holds "Expedite" with the site's highest priority. Jira starts with `priority = Blocker`, which most sites don't have.

- [x] **Step 5: Draw swimlanes and colours.** A lane has its title, its count and a button to collapse it. The titles of the columns stay in view above the lanes. Lanes are part of one virtual list, so 500 lanes scroll as smoothly as one. A lane draws only its cards in view. The colour is a thin strip on the left of the card, never the only sign of something.

- [x] **Step 6: Try it on Windows** as in task 4, for each kind of swimlane and colour, with the keyboard alone as well.

- [x] **Step 7: Commit:** `feat: board filters, swimlanes and card colours`. Set F019 to F022 and F126 to `done`.
