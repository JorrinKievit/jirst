# Editing and creating implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Change every field of a work item and create new ones, with a real rich text editor, without waiting on Jira.

**Architecture:** The editor is a tree of blocks in `jirst-core` that knows nothing about the screen; the app draws it with GPUI Kit's `text::editor_host`. Fields and new work items are new kinds of pending edits on the machinery of plan 3. Edits can wait for each other, and a new work item gets a temporary id before it is saved, so others can point to it at once. One set of field editors is used by the panel, the create dialog, the form of a transition and, in plan 6, several work items at once.

**Tech stack:** As in [plan 3](2026-12-24-3-work-items-and-edits.md). For the editor also `unicode-segmentation` (letters as people see them) and `emojis` (names such as `:smile:`).

**Spec:** [2026-12-24-part-2-creating-and-editing-design.md](../specs/2026-12-24-part-2-creating-and-editing-design.md)

This is the first of three plans for part 2. It covers feature map rows F030, F040 to F042 and F057 to F060. Each task is one block in [blocks.md](../../blocks.md).

## Global constraints

- The global constraints of plans 1 to 3 hold here too.
- Tests against the test site use spaces BFOA (company-managed, scrum, board 7) and BFOB (team-managed, kanban, board 8), with label `B04` or the label of your own block.
- Only what Jira says you may edit gets an editor. Fields come from `editmeta` and `createmeta`, never from a list of our own.
- What an editor doesn't understand is kept and sent back as it came.
- Values are sent by id. Names are only for the screen.
- Durations are sent as minutes or seconds, never as text with a decimal in it.
- Sending edits takes at most 20 seconds of a sync round. Then changes from Jira come in, and sending goes on in the next round, which starts at once.
- Until block B37, no comment is sent to a work item in a service space, whatever screen it comes from: Jira would show it to the customer. The core refuses it.
- New methods of `Questions` have a default that answers `ApiError::Offline`, and `Change::words` describes every kind of edit. So a block that adds kinds or questions in `jirst-core` doesn't have to touch the app, and can run next to a screen block.
- Blocks of this plan run at the same time as others. The numbers of layouts here only show in which order the plan was written: take the next free number when you merge, and name the test after what it opens.
- Screens follow [ui.md](../../ui.md) and use the names in `DESIGN.md`.

## Review focus

1. Someone fixes a typo in a description that holds a table with merged cells, an add-on's macro and a picture. All three are the same afterwards. (Task 1, 5)
2. "Create" is pressed, the connection drops, and Jirst restarts. The work item is in Jira once, in the status that was chosen. (Task 3)
3. A new work item is dragged to another column and gets a comment before Jira has made it. Both arrive on the real one. (Task 3)
4. Two people add a label at the same time. Both labels stay. (Task 2)
5. Someone types with an input method for Japanese, or with a dead key for "é". The letters end up in the text once. (Task 4)

## What Jira really does

Measured on the test site on 2026-12-24.

**Creating**

- `POST /rest/api/3/issue` takes `properties` and `transition` next to `fields`. When the transition fails, the work item is still made: the answer is 201 with `transition.status` 400 and the reason. That answer can get lost, so Jirst doesn't use `transition` here and moves it afterwards.
- `bulkfetch` with `properties: ["jirst.edit"]` gives the property back. JQL can't search on it: `issue.property[jirst.edit].id = m1` finds nothing and gives no error.
- Search finds a new work item within a second or two, but not at once.
- `GET /rest/api/3/issue/createmeta/{space}/issuetypes/{type}` gives the fields sorted by id, so the order an admin chose is lost. It leaves out the estimate and time tracking.
- `bulkfetch` gives it as `properties["jirst.edit"].id`, next to the key and id. Five seconds after a lost answer, search on `creator` and `project` found the new work item.
- Making one and fetching it takes 1 to 1.5 seconds, and about a second more with a move to another status. In a company-managed space, no transition leads to a status of another workflow, so that move is refused and the work item stays in its first status.
- The test account can't delete work items in BFOA.
- A summary over 255 characters or with a line break gives 400. So does a label with a space.
- A field outside the list gives 400 for the whole request, except some that Jira takes anyway, such as `environment`.

**Editing**

- `PUT /rest/api/3/issue/{id}` with the value it already has changes nothing, also not `updated`. It takes 0.5 seconds.
- `null` empties a field. A field can't be in `fields` and `update` in one request.
- `update` with `add` and `remove` works for labels, and `editmeta` lists the same operations for components, versions and lists of options. Removing a label that isn't there is fine.
- A component sent by a name that doesn't exist is created. Send ids.
- The documented way to remove a parent, `update.parent.set.none`, answers 204 and does nothing. `fields.parent: null` works.
- A sub-task can get another parent in the same space. It can't lose its parent.
- `timetracking.originalEstimate: "1.5h"` was stored as 15 hours: the account is Dutch, and there the point isn't a decimal. `90` means 90 minutes, from `defaultUnit` in `/rest/api/3/configuration`.
- The estimate of a scrum board is refused by `PUT /issue` when it isn't on the screen of the work item. `PUT /rest/agile/1.0/issue/{id}/estimation?boardId=` takes it. The board's configuration names the field. A team-managed board has no `estimation` there, and this address gives 400 for it.
- `issuetype` has no operations in `editmeta`, but its `allowedValues` are right.
- `expand=editmeta` on a work item gives only the fields that `fields` asks for, so the form needs a request of its own.
- People are taken by `accountId`, groups by `groupId`, a choice within a choice as `{"id", "child": {"id"}}`, a sprint as its number.
- The first of the original and remaining estimate also becomes the other one. An empty original estimate becomes the remaining one too, so `0m` is the only way to take it away.
- On some work types, Jira leaves an estimate that isn't on the screen out of every work item, also after it was changed. On the test site that is so for Task in BFOA and not for Story. `GET` on the `estimation` address does give it, so an edit compares with that. The new estimate would disappear from Jirst once it is saved, so the panel asks that address too when the copy has no estimate.
- The `estimation` address gives 400 for a work item that was made a moment ago, until Jira's search knows it.
- Adding something that a list has, or removing what it doesn't have, is fine.
- `jql/autocompletedata/suggestions` gives a label in quotes when it has something special in it.

**Rich text**

- Jira keeps a document as it was sent, except that table cells get an empty `attrs`. An empty document is stored as one, not as no value.
- A picture in a text needs the id of Atlassian's media store. `GET /rest/api/3/attachment/content/{id}` redirects to an address with that id in it: `/file/{media id}/binary`. A `media` node with that id and `collection: ""` is accepted in a description and a comment. An id that doesn't exist gives 400 `ATTACHMENT_VALIDATION_ERROR`.
- That id is accepted only on the work item that has the attachment. Creating, editing or commenting with it on another one gives the same 400 for the whole request. So a text with a new picture goes after the file, and a new work item is first made without the picture.
- 33,000 characters in a description are accepted.
- The colour of a custom panel comes back in capitals. `adf::same` knows that.
- A picture from another site (`external`), a caption, an expand in a table cell and columns next to each other (`layoutSection`) are accepted in a description.

## Different from Jira

- **Quick create shows the fields you chose**, and at first assignee, priority, labels and parent. Jira takes the order an admin made, which the API doesn't give.
- **Team offers the teams that some copied work item has.** The list of all teams needs an API that asks for the organisation's id.
- **Goals, projects from Atlassian Home and forms** show their value and open in the browser.
- **Pictures in a new work item** come a moment after it. Until then, Jira shows the name of the file in the text.
- **"View changes" (Ctrl+Alt+Z)** belongs to live editing and isn't there.

## Files

| File | Holds |
|---|---|
| `crates/core/src/editor.rs`, `editor/{tree,line,act,lists,table,typing,paste,html,steps,history}.rs` | The document while you edit it: selection, changes, undo |
| `crates/core/src/edits/fields.rs` | How each kind of field is applied, compared and sent |
| `crates/core/src/edits/create.rs` | New work items, their temporary ids, and edits that wait for others |
| `crates/core/src/duration.rs` | `2d 4h 30m` to seconds and back |
| `crates/app/src/editor.rs`, `editor/{element,look,blocks,table,toolbar,insert,popup,clipboard}.rs` | The editor on screen |
| `crates/app/src/panel/{top,parent,links,children,people,development,activity}.rs`, `panel/menu.rs` | One file per part of the panel, and its "..." menu |
| `crates/app/src/fields.rs`, `fields/{choice,people,date,text,time}.rs` | One editor per kind of field |
| `crates/app/src/create.rs`, `create/dock.rs` | The create dialog and the bar it goes to |
| `crates/app/src/board/create.rs` | "+ Create" on the board |

---

### Task 1: The document while you edit it (B25)

**Files:** Create `crates/core/src/editor.rs`, `crates/core/src/editor/{tree,line,act,lists,table,typing,paste,html,steps,history,tests}.rs`, `crates/core/examples/try_editor.rs`. Modify `crates/core/src/{adf,lib}.rs`, `crates/core/src/adf/markdown.rs`, `crates/core/Cargo.toml`

**Interfaces:**
- Consumes: `adf::{from_markdown, same, is_safe_link}`, `Marks` of plan 3 task 1. It can run next to every other block: only one line in `lib.rs` can clash.
- Produces:

```rust
pub struct Editor { /* a tree of nodes. Every one has a key that stays the same while it exists, also over undo */ }
pub struct Spot { pub text: u64, pub at: usize }                     // bytes, always between two letters as people see them. In a `Whole`: 0 before it, 1 after it
pub struct Selection { pub anchor: Spot, pub head: Spot }            // a `Whole` is selected from 0 to 1
pub enum Node { Text(Arc<TextNode>), Holder(Arc<HolderNode>), Whole(Arc<WholeNode>) }   // `key`, `children`, and `is`: the same version of the same node
pub struct TextNode { pub key: u64, pub kind: TextKind, pub line: Line, /* its JSON */ }
pub struct HolderNode { pub key: u64, pub kind: Holder, pub children: Vec<Node>, /* its JSON without the content */ }
pub struct WholeNode { pub key: u64, pub name: String, pub raw: Value }   // a rule, picture, card, columns, or what we don't know. Draw it with `adf::read`
pub struct Line { pub text: String, pub spans: Vec<Span>, pub atoms: Vec<Atom> }   // a line break is a "\n", every other atom one U+FFFC. A "\n" is in `atoms` too when Jira gave it attributes
pub struct Span { pub range: Range<usize>, pub marks: Marks }        // only the parts with marks
pub struct Atom { pub at: usize, pub inline: Inline }
pub enum TextKind { Paragraph, Heading(u8), Code { language: Option<String> }, Task { done: bool }, Decision }
pub enum Holder { Bullets, Numbers { first: u64 }, Item, Tasks, Decisions, Quote, Panel(PanelKind), Expand { title: String }, Table, Row, Cell { header: bool, columns: u16, rows: u16 } }
pub enum Act { Type(String), Compose { text: String, replaces: Option<Range<usize>> }, Enter, LineBreak, Back(By), Forward(By),
    Mark(Mark), Link(Option<String>), Kind(TextKind), Wrap(Option<Holder>), Indent, Outdent, ClearFormatting,
    Change(Spot, Inline),                                            // the date, status or link there becomes this one, and keeps its marks and other attributes
    Insert(Inline), InsertBlock(NewBlock), Paste(Vec<Node>), PastePlain(String), Check(u64), Title(u64, String), Table(TableAct), Remove(u64),
    Leave { below: bool } }                                          // to a paragraph below or above the outermost block, such as with Down in a table at the end
pub enum Mark { Bold, Italic, Underline, Strike, Code, Sub, Sup, Colour(Option<String>), Background(Option<String>) }
pub enum By { Letter, Word, Line }
pub enum NewBlock { Table { rows: u16, columns: u16 }, Panel(PanelKind), Expand, Rule, Code, Picture { media: String, name: String, width: u32, height: u32 } }
pub enum TableAct { RowAbove, RowBelow, ColumnLeft, ColumnRight, DeleteRow, DeleteColumn, HeaderRow, HeaderColumn, DeleteTable }
impl Editor {
    pub fn new(document: Option<&Value>) -> Editor;
    pub fn plain(text: &str) -> Editor;                              // one line without formatting, such as a summary. Read it from the text of `nodes`
    pub fn document(&self) -> Option<Value>;                         // None when there is nothing in it
    pub fn nodes(&self) -> &[Node];
    pub fn act(&mut self, act: Act, now: Instant);
    pub fn act_over(&mut self, from: Spot, act: Act);                // chosen from a menu: what was typed since `from` goes away in the same step
    pub fn undo(&mut self) -> bool;  pub fn redo(&mut self) -> bool;
    pub fn selection(&self) -> Selection;  pub fn select(&mut self, selection: Selection);
    pub fn step(&self, from: Spot, by: By, forward: bool) -> Spot;   // up and down need the layout, so the app does those
    pub fn marks(&self) -> Marks;                                    // of the selection, for the toolbar
    pub fn copy(&self) -> Copied;                                    // { plain: String, html: String, nodes: Vec<Node> }
    pub fn typed_before(&self, sign: char) -> Option<(Spot, String)>; // "/ta", "@ki" and ":smi" right before the caret
    pub fn composing(&self) -> Option<(u64, Range<usize>)>;          // to underline
    pub fn stop_composing(&mut self);                                // when the input method is done without a last `Type`
    pub fn changed(&self) -> bool;                                   // compared with what it started with, by `adf::same`
}
pub fn read_paste(plain: &str, html: Option<&str>) -> Vec<Node>;     // Markdown, or the html of a browser or office program
```

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `comes_out_as_it_went_in` | for the description of BTHR-4, the document under step 4 and 500 made-up trees with random kinds, attributes and unknown nodes, `document` equals the input, with unknown attributes and `localId`. Damaged nodes stay as they were |
| `the_rest_stays` | after typing a letter in one paragraph, every other node is byte for byte the same JSON |
| `unknown_is_whole` | `extension`, `syncBlock` and a made-up kind are `Whole`; typing next to them, moving and removing them works; typing in them doesn't |
| `markdown_while_typing` | each row of Jira's Markdown table converts at the moment Jira does it, such as `**x**` after the last star and `- ` after the space; undo right after gives back the characters |
| `not_markdown` | nothing converts in code; `2 * 3 * 4`, `snake_case_name` and `:` in a time stay |
| `enter_and_backspace` | Enter splits a paragraph, starts a new list item, leaves the list or quote on an empty line, and starts a paragraph after a heading; Backspace at the start undoes a heading, then a list level, then joins; neither can break a table |
| `selection_over_blocks` | deleting, typing over and marking a selection from the middle of a list to the middle of a table cell keeps the table whole |
| `lists` | Tab and Shift+Tab nest and un-nest with the children, at most 6 deep; bullets, numbers and tasks turn into each other; `first` stays |
| `tables` | every `TableAct`, with cells over two rows and columns; the last row or column removes the table |
| `letters_as_people_see_them` | arrows and Backspace take a family emoji, a flag and "é" of two characters as one |
| `composing` | `Compose` replaces its own text until it is done, and makes one step to undo |
| `undo_steps` | typing is one step per pause of 500 ms or per word; every other act is one step; 1,000 steps are kept |
| `paste` | Markdown, html from a web page, a Word table and a list from Google Docs keep headings, lists, links, tables and marks; scripts, styles, remote pictures and links that aren't safe are left out; pasting into code gives plain text |
| `copy_and_paste_is_the_same` | copying nodes and pasting them gives equal nodes, also `Whole` ones |
| `never_a_broken_document` | 100,000 random acts on made-up documents never panic, and each result fits Atlassian's published JSON schema, which is next to the tests. Acts that shouldn't remove anything keep all words. A tenth of them in a debug build |
| `nothing_gets_lost`, `composing_next_to_a_letter` | an expand with an empty body keeps its title; an accent that is composed leaves the letter before it alone |
| `one_line_without_formatting`, `from_a_menu` | what a summary and the `/` menu need |
| `huge_html` | ignored test in release: 1 MB of odd html is read in under 2 s |
| `never_too_deep` | lists pasted in each other many times give JSON that can still be read back |
| `thirty_thousand_letters` | ignored test in release: one `Type` in a document of 30,000 characters takes under 2 ms |

- [x] **Step 2: Implement the tree, `new` and `document`.** Every node keeps the raw JSON it came from and gives that back until it changes. A changed node keeps the attributes we don't know.

  What may be in what comes from Atlassian's schema (`Place::takes`). A block that is put where Jira doesn't take it splits the list or panel around it, and what is pasted in a table cell becomes what does fit. A new table in a table cell does nothing. A list with a task that holds several blocks (`blockTaskItem`) stays in one piece.

- [x] **Step 3: Implement the acts, undo and paste.** Undo stores the nodes an act replaced, not the whole document. Nodes share what didn't change, so finding out what that was is comparing pointers. Read html with a small reader of our own for the tags in the `paste` test, and treat every other tag as its text. When the html has no formatting, as from a code editor, the text is read as Markdown. Pasted Markdown can also have tables and task lists, which `from_markdown` leaves as text.

- [x] **Step 4: Compare with Jira.** Add to an example `try_editor.rs`: open a copy of the description of BTHR-4 (BTHR-8, with a picture of its own), change one letter, send it, and compare what Jira gives back with `adf::same`. Do the same for a document with a table, panel, action items, expand, emoji, date, status, link to a work item, underline and text colour. Expected: equal, apart from the empty `attrs` of table cells.

- [x] **Step 5: Run all tests. Commit:** `feat: edit rich text`.

---

### Task 2: Pending edits for fields (B26)

**Files:** Create `crates/core/src/edits/fields.rs`, `crates/core/src/{duration,forms}.rs`, `crates/core/examples/send_fields.rs`. Modify `crates/core/src/{edits,store,sync,api,ask,facts,board,fake_jira,lib}.rs`, `crates/core/src/edits/{send,stored}.rs`, `crates/core/src/board/refresh.rs`

**With B19:** `edit/pending.rs` shows `Change::words` instead of a match of its own, and `edit/{form,assignee}.rs` use the new `FieldKind` and `Among`. Done with B26.

**With B20:** `edit/comment.rs` keeps its draft under the place `comment`.

**With B68:** search finds the new values too.

**Interfaces:**
- Consumes: `Change`, `Edit`, `add_edit`, `Questions`, `FormField`, `FieldKind` of plan 3; `BoardSettings` of plan 2.
- Produces:

```rust
// edits.rs
pub enum Change { /* as before */
    Field { field: String, name: String, from: Value, to: Value },              // values as Jira gives them, with their names. Null: empty
    Items { field: String, name: String, add: Vec<Value>, remove: Vec<Value> },
    Estimate { board: String, field: String, from: Option<f64>, to: Option<f64> } }
impl Change { pub fn words(&self) -> String; }                                  // "Priority: Low to High", for the list of pending edits
/// The sprint a work item is in now: the one that isn't closed.
pub fn open_sprint(item: &WorkItem, names: &Names) -> Option<u64>;
pub enum EditError { /* as before */ ServiceSpace }                              // its Display is the sentence people see, so a later kind needs nothing in the app

// forms.rs, except the drafts and `work_time`. `space` and `work_type` are ids, because a space can get another key
impl Store {
    pub fn work_time(&self) -> Result<WorkTime, StoreError>;
    pub fn form(&self, space: &str, work_type: &str, purpose: Purpose) -> Result<Option<Form>, StoreError>;
    pub fn may(&self, space: &str) -> Result<Option<May>, StoreError>;
    /// `place`: "comment", "comment:<id>" while changing one, or the id of a field.
    pub fn draft(&self, item: u64, place: &str) -> Result<Option<Draft>, StoreError>;
    pub fn set_draft(&mut self, item: u64, place: &str, draft: Option<&Draft>) -> Result<(), StoreError>;
}
pub enum Draft { Markdown(String), Document(Value) }
pub enum Purpose { Create, Edit }
pub struct Form { pub fields: Vec<FormField>, pub statuses: Vec<StatusRef>, pub at: DateTime<Utc> }   // every status of this work type
pub struct May { pub create: bool, pub edit: bool, /* and so on, one bool per permission below */ }
pub struct BoardSettings { /* as before */ pub estimate: Option<String> }        // `estimation.field.fieldId`

// ask.rs
pub struct FormField { /* as before */ pub default: Option<Value>, pub operations: Vec<String> }
pub enum FieldKind { /* as before */ People, Cascade(Vec<(Named, Vec<Named>)>), Group, Groups, Versions(Vec<Named>), Components(Vec<Named>), Sprint, Team, Parent, WorkType(Vec<Named>), Time, Url,
    Security(Vec<Named>), Restriction, Classification }
pub enum Among<'a> { Item(&'a str), Space(&'a str) }                             // keys. A new work item has no key, so its space
pub struct SprintChoice { pub id: u64, pub name: String, pub active: bool, pub board: String /* its name */, pub board_id: u64 }
impl SprintChoice { pub fn json(&self) -> Value; }                              // for a `Field`
pub struct Level { pub id: String, pub name: String, pub colour: Option<String>, pub description: Option<String> }
pub trait Questions { /* as before, but. `space` and `work_type` are ids. Sync stores what the forms, statuses, sprints and levels say, a moment later */
    fn assignable(&self, among: Among, text: &str) -> Result<Vec<Person>, ApiError>;
    fn mentionable(&self, among: Among, text: &str) -> Result<Vec<Person>, ApiError>;
    fn edit_form(&self, item: u64) -> Result<Vec<FormField>, ApiError>;         // also stores it for its space and work type
    fn create_form(&self, space: &str, work_type: &str) -> Result<Vec<FormField>, ApiError>;
    fn work_types(&self, space: &str) -> Result<Vec<Named>, ApiError>;          // that you can create there
    fn statuses(&self, space: &str) -> Result<Vec<(Named, Vec<StatusRef>)>, ApiError>;       // per work type
    fn may(&self, space: &str) -> Result<May, ApiError>;
    fn labels(&self, text: &str) -> Result<Vec<String>, ApiError>;
    fn groups(&self, text: &str) -> Result<Vec<Named>, ApiError>;
    fn sprints(&self, space: &str) -> Result<Vec<SprintChoice>, ApiError>;      // active and future, also empty ones
    fn levels(&self) -> Result<Vec<Level>, ApiError>; }                         // classification

// duration.rs
pub struct WorkTime { pub hours_per_day: f64, pub days_per_week: f64, pub unit: Unit }    // from /rest/api/3/configuration
pub fn read(text: &str, time: &WorkTime) -> Option<i64>;                         // seconds
pub fn write(seconds: i64, time: &WorkTime) -> String;
```

A sprint is a `Field`. Its `from`, `to` and the look before sending are about the open sprint only. The closed sprints stay in the field while the edit waits and after it is applied, so `closedSprints()` keeps finding the work item.

Time tracking is one field to Jira and two here: `timeoriginalestimate` and `timeestimate`, both of kind `Time`, with seconds as their value. Every form splits it that way, also the form of a transition. Whoever sends such a form puts them back together as `timetracking` with `originalEstimate` and `remainingEstimate` in minutes. None and 0 are the same, because Jira can't take an original estimate away.

Permissions, from `GET /rest/api/3/mypermissions?projectId=&permissions=`: `CREATE_ISSUES`, `EDIT_ISSUES`, `ASSIGN_ISSUES`, `TRANSITION_ISSUES`, `SCHEDULE_ISSUES`, `DELETE_ISSUES`, `MOVE_ISSUES`, `LINK_ISSUES`, `CREATE_ATTACHMENTS`, `DELETE_OWN_ATTACHMENTS`, `DELETE_ALL_ATTACHMENTS`, `ADD_COMMENTS`, `EDIT_OWN_COMMENTS`, `EDIT_ALL_COMMENTS`, `DELETE_OWN_COMMENTS`, `DELETE_ALL_COMMENTS`, `WORK_ON_ISSUES`, `EDIT_OWN_WORKLOGS`, `EDIT_ALL_WORKLOGS`, `DELETE_OWN_WORKLOGS`, `DELETE_ALL_WORKLOGS`, `MANAGE_WATCHERS`, `VIEW_VOTERS_AND_WATCHERS`, `VIEW_DEV_TOOLS`, `SET_ISSUE_SECURITY`, `ARCHIVE_ISSUES`, `BULK_CHANGE` and `ADMINISTER`.

- [x] **Step 1: Write the failing store tests**

| Test | Asserts |
|---|---|
| `every_kind_of_field_shows` | per `FieldKind`: after `add_edit`, `work_item`, `Facts` and JQL see the new value, with its name |
| `one_edit_per_field_still` | the rule of plan 3 for `Field`, per field; two `Items` of one field merge while untouched, and adding and removing the same thing leaves none |
| `no_comment_in_a_service_space` | `AddComment` and `EditComment` on a work item whose space has `projectTypeKey` `service_desk` give `ServiceSpace`, also through `add_move`, and nothing is saved |
| `drafts_side_by_side` | a comment and a description draft of one work item both stay, also after a restart |
| `copy_with_layout_6` | opens as layout 7; a draft from before is there under `comment` as `Markdown` |
| `words_for_every_kind` | every `Change` gives one line with names and without ids; a long text gives "Description" only |
| `durations` | `2d 4h 30m`, `1.5h`, `1,5h`, `90`, `1w`, with 8 and 7.5 hours per day; `soon`, `-1h`, `1h 1h` and an empty text give `None`; `write` gives back the same |

- [x] **Step 2: Write the failing sending tests**

| Test | Asserts |
|---|---|
| `sends_each_field` | per kind the exact JSON: options, users, versions, priority, security and classification by id, sprint as a number, team as text, parent as `{"id"}` or `null`, a cascade with `child`, time as minutes such as `"210m"`, rich text whole |
| `items_never_conflict` | someone added a label: ours is added too, with `add` and `remove` |
| `field_conflict` | as `conflict` in plan 3; rich text compares with `adf::same`, time by its seconds, people and options by id |
| `closed_sprints_dont_count` | an edit from "no sprint" isn't a conflict because Jira has a closed one; `from` a sprint that was closed meanwhile isn't either; with the edit waiting, and right after it arrived, `closedSprints()` still finds the work item |
| `already_the_same` | Jira has the value already: nothing is sent and the edit is gone |
| `field_that_is_gone` | 400 for a field that isn't on the screen any more gives `Refused` with Jira's reason, and the stored form is asked again |
| `moved_to_a_service_space` | a comment waits while someone moves the work item to a service space: the look before sending sees that, nothing is sent, and it is `Refused` with "Jira would show this comment to the customer" |
| `estimate` | a scrum board uses the `estimation` address, a team-managed board a normal field |
| `leaves_time_for_changes` | many more waiting edits than fit in the time for sending: sync asks for the changes from Jira between every two edits, and all edits arrive once. With 10 edits and no time at all in place of 20 seconds |

- [x] **Step 3: Write the failing tests for the questions:** `each_field_kind` per `schema`; `people_for_a_new_one` (`assignable` with `project`, `mentionable` with `projectKey`); `empty_sprints` (a future sprint without work items is offered; `GET /rest/agile/1.0/board/{id}/sprint?state=active,future` for each board of the space, also team-managed ones; a board that has no sprints gives 400 and counts as none, and one sprint on two boards shows once); `levels` (`GET /rest/api/3/classification-levels`, stored for a day, and an error gives no levels).

- [x] **Step 4: Implement.** Layout 6 adds tables `form(space, work_type, purpose, fields, at, PRIMARY KEY(space, work_type, purpose))`, `statuses(space, work_type, list)` and `permission(space PRIMARY KEY, list, at)`, and replaces `draft` with `draft(item, place, format, body, PRIMARY KEY(item, place))`. The look before sending a comment asks for `project` too.

- [x] **Step 5: Keep forms and permissions fresh** in sync: for the spaces of the open board, `create_form` per work type, `statuses` and `may`, once per day and after a refusal. `edit_form` is asked when a work item opens and the stored one is over an hour old. The panel does that, so it is in task 6.

- [x] **Step 6: Try it on the test site** with `send_fields.rs`: each kind of field that BFOA and BFOB have, an empty future sprint of board 7, and a label that someone else adds in between. Write what is new under "What Jira really does".

- [x] **Step 7: Run all tests. Commit:** `feat: pending edits for fields`.

---

### Task 3: New work items and edits that wait (B45)

**Files:** Create `crates/core/src/edits/create.rs`. Modify `crates/core/src/{edits,store,sync,api,facts,search,fake_jira,lib}.rs`, `crates/core/src/edits/send.rs`, `crates/app/src/shell.rs`

**With B19 and B20:** `edit/{pending,comment}.rs` use `Edit::after` in place of the `after` of a comment.

**Interfaces:**
- Consumes: task 2, `add_move`, `Place` of plan 3.
- Produces:

```rust
// edits.rs
pub enum Change { /* as before, but AddComment without `after` */ Create(NewItem) }
pub struct NewItem { pub space: Value, pub work_type: Value, pub fields: Map<String, Value>,
    pub status: StatusRef, pub chosen: bool }                                    // the status to show until Jira answers. `chosen`: someone picked it, so it has to become that
pub struct Edit { /* as before */ pub after: Vec<i64> }                          // waits for all of these
pub struct Step { pub item: u64, pub change: Change, pub after: Vec<usize> }     // positions of earlier steps
impl Change { pub fn names(&self) -> Vec<u64>; }                                 // other work items in it: a parent, a rank, later a link

// edits/create.rs
pub const NOT_IN_JIRA: u64 = 1 << 62;                                            // ids from here up to i64::MAX are temporary
pub fn new_id() -> u64;                                                          // random, so call it before saving and use it in later steps
pub fn is_new(id: u64) -> bool;
pub fn new_key(id: u64) -> String;                                               // "new:<id>". No key in Jira has a colon

// store.rs
impl Store {
    pub fn add_chain(&mut self, steps: Vec<Step>, now: DateTime<Utc>) -> Result<(), EditError>;     // all or none. Also for many work items
    pub fn add_after(&mut self, id: i64, change: Change, now: DateTime<Utc>) -> Result<(), EditError>;  // waits for an edit that is there already
    pub fn new_item(&self, id: u64) -> Result<Option<NewItem>, StoreError>;      // what the dialog opens with: as it was filled in
    pub fn change_new(&mut self, id: u64, item: NewItem) -> Result<(), EditError>;                  // BeingSent when too late
    pub fn behind(&self, item: u64) -> Result<Vec<Edit>, StoreError>;            // everything that goes when this new work item is discarded
}
// sync.rs
pub enum SyncEvent { /* as before */ Created { was: u64, id: u64, key: String } }
```

An edit on a new work item, or one that names it, waits for its `Create` without anyone saying so: the store adds that from `item` and `names`. `after` is only for the rest, such as a comment that waits for a move. A new work item waits for no other new one than its parent, whatever `after` says. A new work item is a normal row in `work_item` with `new_key` as its key, so `Store::work_item`, `Index::reload` and `WorkItemsChanged` need nothing special. Screens show "New" for it.

Everything that compares with Jira or asks Jira something does leave it out: `work_item_ids` (or `compare_ids` would remove it as gone), `newest_created`, `open_cards`, and `Ask`, which answers `Offline` for a temporary id without a request.

The status of a new work item isn't known before Jira answers, and which transitions it will have isn't either. So `Create` never sends a transition. Without a choice, `status` is the first one of category `new` in `Form::statuses`. When Jira has made the work item and its status isn't `status`: with `chosen`, a `Status` edit from the real one to the chosen one is added in the transaction that takes over the id, with an empty `transition`, so that `transition_by_status` of plan 3 finds it. Without `chosen`, the real one simply shows.

Every change to a new work item is an edit of its own that waits for the `Create`, with the rule of one edit per field. There is one moment at which such edits become part of the `NewItem`: the transaction right before the request, the same one that turns `may_have_arrived` on. A `Create` that may have arrived first gets the search below. If it is found, nothing is taken in and the real id takes over, with all edits still waiting. Only after a "not there" that counts does that transaction run again.

- **Taken in, the work type first:** the work type (sets `work_type`), then in the order they were made a status (sets `status` and `chosen`), and an assignee, parent, `Field` or `Items` that the create form of that type has. Jira refuses the whole request for a field that isn't on it, so a field of the `NewItem` that the new type doesn't have becomes a waiting edit. If one for that field already waits, that one keeps its `to` and takes over the `from`.
- **Left waiting:** everything else, and every edit that waits for something besides this `Create`, such as a text with a picture (plan 5 task 2).
- What waited for an edit that was taken in waits for the `Create` from then on.

So a change made while the `Create` is being sent or may have arrived waits, and either goes along with the next try or follows as an edit. A refused one is repaired by changing it in the panel and pressing "Try again".

`new_item` gives the `NewItem` with every waiting edit applied of its status, work type and the fields on the create form, whatever else those edits wait for. `change_new` replaces the `NewItem` and removes those same edits in one transaction. It gives `BeingSent` while the `Create` is `Sending` or may have arrived.

A `Create` waits for its parent when that is new too. Which parent that is, for this and for `behind`, always comes from `new_item`, so after someone chose another parent the old one doesn't count any more. For the same reason `names` gives the `to` of a parent and not its `from`. `discard_new` also takes the discarded work item out of every `NewItem` and `from` that still holds it. Whenever two edits of one field merge, on any work item, what the result waits for is worked out again.

When the real id takes over, Jira may have filled in a default priority or assignee. In that transaction, in this order: if `chosen` and no status edit waits, the `Status` edit from above is added; then every waiting edit with a `from` (status, assignee, `Field`, `Estimate`) gets Jira's value as its `from`; then those that change nothing go away, and what waited for one of those counts it as done.

A refused `Create` is still applied, unlike other refused edits: the card stays where it is, with the mark for a refused edit.

These places hold the id of a work item, and `real_id_takes_over` covers each: `work_item`, `facts`, `words`, `transitions`, `draft`, `edit.item`, and inside a change `Place`, `parent` and everything else that `names` gives. A temporary id is a number that is nowhere else, so it is replaced in the text of every change, draft and setting, also in the name of a setting. So a setting of a later block needs nothing. A block that stores an id in a table of its own adds that table to `take_over` and to this test. In the app, `Created` changes the open panel, its "Back" list, the selected cards, a drag and the last five of the palette (task 7).

- [x] **Step 1: Write the failing store tests**

| Test | Asserts |
|---|---|
| `new_item_is_everywhere` | after `Create`, the index, a board, `work_item` by its key, and text search have it, also after a restart; its rank is under the last card, or at the place of the `Rank` that waits for it |
| `sync_leaves_it_alone` | a waiting and a refused new work item are still there, with card and facts, after `compare_ids`, `find_week_start` and a restart followed by a first round; no request holds a temporary id |
| `not_found_as_a_key` | typing `new-12` in the palette still means the work item NEW-12 |
| `more_changes_to_a_new_one` | a field, status, assignee and comment wait for the `Create`, and all show at once; changing one back leaves no edit |
| `changes_while_it_is_sent` | a status, a priority and a comment made while the `Create` is `Sending` wait; when it is refused, `new_item` has the status and the priority, `change_new` takes those two away, and the comment still waits |
| `change_new_before_it_goes` | `change_new` replaces the `NewItem`; while it is `Sending` it gives `BeingSent` |
| `discard_new` | removes the work item and what `behind` gave, also from the index: its own edits, sub-tasks under it, and edits of others that name it. An existing work item keeps its old parent |
| `another_parent` | a new story under a new epic that is refused gets an existing epic as parent: the story goes out, `behind` of the refused epic doesn't name it, and it is still there after that epic is discarded, also when its choice of parent is discarded afterwards. An existing work item that goes from a refused new epic to an existing one is sent too |
| `real_id_takes_over` | one transaction, with every place above filled: afterwards the temporary number is in no table and no setting, checked by reading all of them as text, and `Created` names both |
| `chain_is_all_or_none` | when the third step can't be saved, none is; a comment for a service space in a chain gives `ServiceSpace` |
| `chain_of_two_new_ones` | a new sub-task whose parent is a new work item of the same chain |
| `thousand_in_one_chain` | 1,000 steps on 1,000 work items are saved in under 200 ms in a release build |
| `copy_with_layout_7` | opens as layout 8, with what comments waited for in the new table |

- [x] **Step 2: Write the failing sending tests**

| Test | Asserts |
|---|---|
| `created_once` | the fake makes it and drops the connection, also with a restart in between and with a 504: found by `jirst.edit` among what you created in that space, so there is one |
| `changed_after_a_lost_answer` | the fake makes it with priority High and drops the connection; then priority Low, a label and another work type: all three end up in Jira, once, also after a restart and when sync finds the work item first. `change_new` gives `BeingSent` meanwhile |
| `created_but_not_found_yet` | "not there" counts only 2 minutes after the last try; "there" counts at once, also when sync brings it in first, and it never shows twice after that; `compare_ids` leaves out what Jirst made in the last 5 minutes (setting `sync.made`, ids with their time), because search doesn't have it at once |
| `chosen_status` | the work item is made in another status than the chosen one: a `Status` edit follows, also when the connection dropped after creating, and with a restart between saving, creating and moving. When only a transition with a form leads there it is `NeedsForm`. When none does, it is `Refused` with "Jira doesn't allow this move any more", and the card shows where it really is |
| `guessed_status` | the guess was wrong and nobody chose: the real one shows, without an edit and without a conflict for a status edit that waited |
| `chosen_and_then_moved` | chosen S, and moved to T while the `Create` is being sent: it ends in T, with one `Status` edit, also after a restart. Moved back to the status that Jira gives it: it stays there, without a `Status` edit |
| `taken_along_when_it_goes` | priority, labels, a status and the work type changed before sending: one request has them all, and no edit is left but the move to the chosen status. A field that isn't on the create form follows as an edit, and so does one that the new work type doesn't have |
| `last_choice_wins` | priority High while the `Create` is being sent, the connection fails before it arrived, then Low: Jira gets Low, once. The same for a status, and after a 429 and after "not there" |
| `comment_behind_a_change` | a comment that waited for a status edit that was taken in goes after the `Create`, once |
| `defaults_from_jira` | the fake fills in priority "Medium" and an assignee: a waiting "Priority: None to High" and "Assignee: None to Kim" are sent without a conflict; a waiting "Medium" goes away |
| `repaired_in_the_panel` | refused because a required field is empty: filling it in with `add_edit`, then "Try again", makes the work item |
| `create_refused` | `Refused`, with all fields kept; what waits for it isn't sent and isn't lost; after `change_new` and "Try again" everything goes out in order. A `Rank` that waits for it doesn't hold up the ranks of other work items |
| `behind_a_refusal` | an edit that waits for another kind of edit becomes `Refused` with "The change before this one didn't go through", as the comment of plan 3; "Try again" on the first takes it along |
| `chain_goes_in_order` | an edit is sent only after all it waits for; other work items go on |
| `new_parent` | the parent of a new work item is new itself: it waits, and gets the real id; the same when the parent is chosen later in the panel or the dialog, and no request holds a temporary id |

- [x] **Step 3: Implement.** Layout 8 adds `edit_after(edit, waits_for, PRIMARY KEY(edit, waits_for))` and moves the old `after` there. `Create` sends `properties: [{"key": "jirst.edit", "value": {"id": marker}}]`. The search after a lost connection is `creator = currentUser() AND project = <id> AND created >= -<minutes>m`, then `bulkfetch` with `properties`. The minutes are those since the first try plus 5, and at least a day, so a clock that is wrong or was set right in between doesn't matter.

- [x] **Step 4: Try it on the test site** with `send_edits.rs`: a new work item while the network is cut off, one that waits for a new parent, and one with a chosen status that its workflow does and one that it doesn't allow. Write what is new under "What Jira really does".

- [x] **Step 5: Run all tests. Commit:** `feat: pending edits for new work items`.

---

### Task 4: The editor on screen (B27)

**Files:** Create `crates/app/src/editor.rs`, `crates/app/src/editor/{element,look,blocks,table,toolbar,insert,popup,clipboard}.rs`. Modify `crates/app/src/gallery.rs`

**With B26:** mentions in a work item that isn't made yet. The editor doesn't know about work items: who makes one passes `About::people`, so B29 asks with `Among::Space` there.

**With B23:** the shortcuts of the editor are in `shortcuts.rs`, so the dialog lists them. B27 does this, because before it the editor is only in the gallery. The keys of the main window already leave the editor alone.

**Interfaces:**
- Consumes: `Editor`, `Grid` and `read_paste` of task 1, the text styles and boxes of `panel/rich_text.rs`, `Questions::mentionable`, `Files`.
- Produces:

```rust
pub fn init(cx: &mut App);   // binds the keys, once, when the app starts
pub const SHORTCUTS: [(&str, &str, Command); 16];   // what it does, the keys
pub struct RichText { /* an Entity: Editor, scroll position, menus */ }
impl RichText { pub fn new(document: Option<&Value>, about: About, window: &mut Window, cx: &mut Context<Self>) -> Self;
    pub fn document(&self) -> Option<Value>; pub fn changed(&self) -> bool; pub fn clear(&mut self, cx: &mut Context<Self>); }
pub struct About { pub name: SharedString, pub hint: SharedString, pub plain: bool }   // `name` for screen readers, `plain`: one line without formatting
pub enum RichTextEvent { Changed, Save, Leave }
```

Skills: `emil-ui-research` for editors, `emil-forms-and-inputs`, `emil-typography`, `emil-interaction-details`, `emil-touch-and-accessibility`, `emil-performance`.

B27 adds this. The screen passes the people on the work item first, then the others in its space, and a question such as `Questions::mentionable`:

```rust
pub struct About { /* and */ pub people: Option<Mentionable>, pub pictures: Rc<Around> }   // `Around` of the panel. Without `people`, `@` is a letter
pub struct Mentionable { pub known: Rc<[Person]>, pub find: Arc<dyn Fn(&str) -> Result<Vec<Person>, ApiError> + Send + Sync> }
pub enum RichTextEvent { /* and */ Files(Vec<PathBuf>), Picture(Image) }   // pasted or dropped, for where the caret is. B31 handles them
```

- [x] **Step 1: Prove the hard part first.** An editor in the gallery that shows a document with one of everything, places the caret with a click and the arrows, and takes text from an input method. It doesn't use `editor_host`, because the panel draws its text with `StyledText` and the heights have to be the same. `LeafText` in `element.rs` draws one block of text the same way and notes where its rows are. `Geometry` holds those rows for one frame, and clicks, the arrows, the input method and screen readers all look places up there. The blocks are in a `list`, so only what is near the visible part is drawn.

- [x] **Step 2: Write the failing screen tests**, all on the page in the gallery

| Test | Asserts |
|---|---|
| `looks_like_the_panel` | the same document in the editor and in `panel/rich_text.rs` has the same heights, so nothing moves when you click it to edit. Expands are open in the editor, as in Jira |
| `caret` | a click, double click (word), triple click (block), Shift+click, dragging over blocks, arrows, Ctrl+arrows, Home, End, Page up and down; up and down keep their column, also from one block to the next; a line that wraps has a caret at both sides |
| `every_shortcut` | each row of Jira's shortcut table except "View changes", and with `Cmd` on a Mac |
| `toolbar` | shows what is on for the selection; each button has a name and its shortcut; it stays in view while a long text scrolls |
| `slash_menu` | opens after `/` at the start or after a space, filters while typing, Enter inserts, Escape leaves the `/`; not in code, and not in `and/or` |
| `mention_and_emoji` | the `mention` test of plan 3; `:smi` offers emoji by name, with the twenty you used last first; `10:30` offers nothing |
| `tables` | cells over two rows and columns, with a list or two paragraphs in one; Tab goes to the next cell and makes a row at the end; the menu in the cell you are in has every `TableAct`, as in Jira; a wide table scrolls by itself |
| `date_and_status` | a click on one opens a calendar, or a text with a colour |
| `links` | Ctrl+Shift+K on a selection asks for the address; a click shows the address with "Open", "Change" and "Remove"; an address that isn't safe is refused with the reason |
| `whole_blocks` | looks as in the panel, or is a grey block with the name of what it is; selected as one, Delete removes it, and nothing in it can be pressed. Typing leaves one with text in it alone, such as columns |
| `files_and_pictures` | pasted and dropped files and pictures give an event, with the caret where they were dropped; text wins from the picture that Word gives with it |
| `input_method` | text that is being composed is underlined, shows once, and doesn't trigger Markdown |
| `for_a_screen_reader` | role, name, text, selection and heading levels are there |

- [x] **Step 3: Build it.** Only blocks near the visible part are drawn. GPUI's clipboard has no HTML, so `arboard` reads and writes that. Left out:
  - Choosing the language of a code block. The document keeps the one it has.
  - Remembering the emoji you used last after Jirst closes. That needs a place in the store.
  - Scrolling on while you hold the mouse still below the text. It scrolls while the mouse moves.
  - The caret and selection in Hebrew or Arabic text that wraps. They are drawn in the wrong place, but typing works.
  - Copying with formatting on Linux. Without a clipboard manager, `arboard` loses the plain text there too.

  Extra: `/` in a table also offers its rows and columns, Enter opens a date, status or link that is selected, and Ctrl+Alt+Enter ticks a task. Lists and boxes that are nested more than 23 deep are one block that looks as in the panel, and stay in the document as they are.

- [x] **Step 4: Try it on Windows** in light and dark: write a text with one of everything, and type with a Dutch dead key and the Japanese input method if Windows has it. The first part is done. A dead key and the Japanese input method are not tried on Windows, because that takes the focus from whoever uses the computer. The test `input_method` goes through the same interface.

- [x] **Step 5: Measure** with `JIRST_TIMING=1`: the time from a keypress to its frame in 30,000 characters. Write the debug number here. On Windows with 30,000 characters in 95 blocks: 12 to 32 ms, 24 ms on average, and once 73 ms, on a busy computer. GPUI shapes a paragraph as a whole, so one paragraph of 30,000 characters takes 190 to 350 ms (in WSL). A code block of that size takes 12 to 80 ms.

- [x] **Step 6: Commit:** `feat: rich text editor`.

---

### Task 5: Write descriptions, comments and summaries with it (B42)

**Files:** Create `crates/app/src/panel/description.rs`. Modify `crates/app/src/panel.rs`, `crates/app/src/edit/{comment,form}.rs`, `crates/app/src/panel/comments.rs`, `crates/core/src/adf/markdown.rs`

**Interfaces:**
- Consumes: `RichText`, `Change::Field`, `Store::{draft, set_draft}`, `Draft`.
- Produces: `CommentEditor` of plan 3 with `RichText` inside, with the same functions.

Skills: `emil-forms-and-inputs`, `emil-interaction-details`, `emil-fix-layout-shift`.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `description` | a click on it or `E` edits it; Ctrl+Enter and "Save" save, Escape and "Cancel" ask first when something changed; an empty one says "Add a description" |
| `draft_of_a_description` | going away and a restart keep it, with "You have unsaved changes" on the work item; a comment you were writing is still there too |
| `changed_meanwhile` | someone else saves the description while you edit: a line says so with "Show theirs"; saving gives the conflict of plan 3 with both texts |
| `tick_a_task` | a press on the box of a task in a description or your own comment ticks it without opening the editor, as in Jira. `RichText` only draws the box now, in `text_muted` because it does nothing |
| `summary` | a click edits it in place; Enter saves; at most 255 characters, with a count from 230 on; pasted line breaks become spaces |
| `comments_use_it` | writing, editing and the form of a transition use this editor; every comment of your own can be edited here now, also with a table; a `Markdown` draft opens as formatted text |
| `service_space_as_before` | still "Comment in browser" there, without a field and without editing |
| `picture_from_elsewhere` | a picture pasted from the text of another work item becomes the name of the file, because Jira refuses its id here (B31 brings the picture along) |

- [x] **Step 2: Build it.** Drafts are stored as `Document` from now on. Remove the Markdown field, its preview and "Edit in browser" for comments. `to_markdown` goes too if nothing uses it any more.

- [x] **Step 3: Try it on Windows** in BFOA: write a description with one of everything and compare it with what Jira gives back. Edit BTHR-4 and compare the parts you didn't touch. BTHR-4 carries the label of another block, so a copy of it was edited: BTHR-22.

- [x] **Step 4: Commit:** `feat: write descriptions and comments with formatting`. Set F041, F060 and F205 to `done`.

---

### Task 6: Edit all fields (B72, B28)

B72 does steps 1 and 2: `FieldEditor` with everything in `fields/`, on a page of the gallery with made-up answers. It touches no panel, so the create dialog and several cards at once can start on it. B28 does the rest.

**Files of B72:** Create `crates/app/src/fields.rs`, `crates/app/src/fields/{choice,people,date,text,time}.rs`, `crates/app/src/sample_fields.rs`. Modify `crates/app/src/{gallery,main}.rs`, `crates/core/src/search.rs`

**Files of B28:** Create `crates/app/src/panel/{menu,top,parent,links,children,people,development,activity}.rs`. Modify `crates/app/src/{panel,palette,shortcuts}.rs`, `crates/app/src/panel/fields.rs`, `crates/app/src/board/card.rs`, `crates/app/src/edit/form.rs`, `crates/core/src/details.rs`

**Interfaces:**
- Consumes: `Store::{form, add_edit, may}`, `Questions::{edit_form, assignable, labels, groups, sprints, levels}`, `RichText`, `duration`, `BoardSettings::estimate`.
- Produces, used by task 7 and plans 5 and 6:

```rust
pub fn init(cx: &mut App);                                           // binds the keys, once, when the app starts
pub struct FieldEditor { /* an Entity for one field */ }
impl FieldEditor { pub fn new(field: &FormField, value: &Value, place: FieldPlace, window: &mut Window, cx: &mut Context<Self>) -> Self;
    pub fn value(&self, cx: &App) -> Result<Value, String>;          // Err: what is wrong, as a sentence
    pub fn check(&mut self, cx: &mut Context<Self>) -> bool;         // shows what is wrong. A form does this when it's sent
    pub fn change(&self, cx: &App) -> Option<Change>; }              // Field, Items, Estimate or Assignee
pub enum FieldEvent { Changed, Save(Left), Cancel }                  // the last two: the panel closes it. In a form they only come from Ctrl+Enter and Escape in a long text, and mean the form
pub enum Left { Here, Next, Previous, Elsewhere }                    // where the keyboard goes: Enter, Tab, Shift+Tab, a click
pub struct FieldPlace { pub space: String /* id */, pub space_key: String, pub item: Option<String> /* key */, pub is_subtask: bool, pub in_panel: bool,
    pub estimate_of: Option<String> /* the board */, pub help: Rc<Help> }
impl FieldPlace { pub fn text(&self, kind: &FieldKind, value: &Value) -> String; }   // the value while nobody edits it
pub struct Help { /* what the local copy knows: people, labels, teams, roles, versions, parents, priorities, and `Questions` */ }
pub fn can_edit(kind: &FieldKind, is_subtask: bool) -> bool;
// search.rs in the core
pub fn find_parents(text: &str, child: (&str, i64) /* space id, level */, levels: &HashMap<String, i64>, copy: (&Index, &Store), max: usize) -> Result<Vec<u64>, StoreError>;
// panel/menu.rs: the "..." of a work item. The menu of a card and the palette read the same list. Every later block adds its group here
pub struct Entry { pub name: &'static str, pub group: Group, pub icon: IconName, pub key: Option<fn() -> Box<dyn Action>> /* its shortcut */, pub shown: fn(&WorkItem, &May) -> bool, pub run: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>) }
pub fn entries() -> Vec<Entry>;
```

`panel.rs` keeps the layout, the scroll position and what is open. Every part of the panel gets a file of its own with `pub fn render(...)`: move what B18 built for the parent, links and child items there, and let `people`, `development` and `activity` show nothing or only the comments for now. Then the blocks of plan 5 each change their own files. B28 does this first, with the tests of B18 still green, before anything new. A file that B42 made already stays.

B28 fills in `Help` from the local copy. Three parts need more than that:

- The roles for `Restriction` come from `Questions::roles`. Measured on 2026-12-26: Jira takes `{"projectrole": [...]}` and `null`, and refuses the `issuerestrictions` that it gives itself. The test site is on the Free plan. It has no such field in its forms and refuses every role, so `restrictionValue` for the id of a role comes from an answer on Atlassian's community and was never accepted by a real site.
- A sprint that was closed can still be "active" in the work item. Give the editor only the one that `open_sprint` of the core gives.
- `find_parents` offers epics of other spaces too, below those of the space itself. Jira refuses some of them, such as one of a team-managed space, and then the edit is `Refused` with its reason.

Skills: `emil-forms-and-inputs`, `emil-component-design`, `emil-interaction-details`, `emil-fix-layout-shift`, `emil-unslop-design`.

- [x] **Step 1: Write the failing tests of the editors** (B72)

| Test | Asserts |
|---|---|
| `each_kind` | every `FieldKind` opens on its value, changes it, and shows the new value at once; with the mouse and with only the keyboard |
| `saves_when_you_leave` | Enter, Tab and a click elsewhere save; Escape doesn't; the same value gives no edit |
| `wrong_value` | "Enter a number", "Enter a date like 24-12-2026", "Enter a time like 2h 30m" stay under the field, which keeps the focus and the text |
| `reads_dates` | the calendar and typing, in the order of the system's language |
| `estimates` | "1,5h" shows "Saves as 1h 30m" before it is saved; original and remaining separately |
| `labels` | labels you type are offered from the local copy at once and from Jira after 250 ms; a new one says "Create label"; a space ends a label, because Jira doesn't allow one inside |
| `versions` | released and unreleased apart, archived ones left out; the same for components without a group |
| `sprint` | active and future sprints of the boards of this space, also empty ones; not on a sub-task, which follows its parent |
| `parent` | only work items one level up, by key or words; "None"; a sub-task has no "None" |

- [x] **Step 2: Build the editors** (B72). Lists open with the current value selected and take typing at once. Dates in Jira are stored without a time zone, so never convert a due date. **Commit:** `feat: field editors`.

- [x] **Step 3: Write the failing screen tests** (B28)

| Test | Asserts |
|---|---|
| `every_field_in_the_panel` | each editor opens in its place in the panel, shows the new value at once and saves as `saves_when_you_leave` says |
| `labels_key` | `L` opens the labels, as in Jira |
| `every_action_in_the_palette` | each entry of `entries()` that is shown for the open or selected work item is in the palette by its name, and in the menu of its card |
| `security` | a lock at the top, with the levels and "None"; a team-managed space with roles shows them; both only when the form of the work item has the field |
| `classification` | the levels with their colour and description, and "Space default", which empties it; only when the form has the field. A value without a field in the form shows with "Edit in browser" |
| `estimate` | on a scrum board and on its cards' panel, also when the field isn't on the screen, and with the value that Jira leaves out of the work item; a work item that is on no scrum board shows the field only when the form has it |
| `no_permission` | without the field in the form, the value is plain text and doesn't react to the pointer |
| `cannot_edit_yet` | forms, goals and add-on fields: the value with "Edit in browser" |
| `offline_the_first_time` | a work type never opened before: fields are plain, with "Jirst needs a connection once to know what you can change here" |
| `empty_fields` | under "Show 6 more fields", which opens in place and stays open for this work item |
| `forms_use_them` | the form of a transition can now fill in every kind that `can_edit`; "Jirst can't fill in ... yet" is left for the rest |

- [x] **Step 4: Build it.** A field that opens doesn't move anything around it. When a work item opens and `Store::form` has no edit form for it, or one with an `at` over an hour ago, ask `edit_form`.

- [x] **Step 5: Try it on Windows** in BFOA and BFOB: every field there is, a text field and a cascade that you add to BFOA's screen through the API, a change from `scripts/test-jira.sh` in between, and offline. Security levels and classification can't be tried on the test site: check their JSON against the API description, and check that both are absent there.

- [x] **Step 6: Commit:** `feat: edit all fields`. Set F042 and F057 to F059 to `done`, with "not tried on a real site" in the notes of the block for F058 and F059.

---

### Task 7: Create work items (B29)

**Files:** Create `crates/app/src/create.rs`, `crates/app/src/create/dock.rs`, `crates/app/src/board/create.rs`. Modify `crates/app/src/{shell,board,palette,shortcuts,panel}.rs`, `crates/app/src/board/{card,drag}.rs`, `crates/app/src/edit/{pending,status}.rs`

**Interfaces:**
- Consumes: `Store::{add_chain, change_new, behind, form}`, `new_id`, `Questions::{create_form, work_types, statuses}`, `Among::Space`, `FieldEditor`, `RichText`, `SyncEvent::Created`, `Place`.
- Produces: `Shell::create(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>)` with

```rust
pub struct Start { pub space: Option<String>, pub work_type: Option<String>, pub fields: Map<String, Value>, pub status: Option<StatusRef> /* of the column */, pub then: Vec<Step> }   // `then`: what follows for each one made. Its `item` is 0 for the new one
pub fn copy_fields(from: &WorkItem, form: &Form) -> Map<String, Value>;          // for a linked work item, a child or a clone
```

Skills: `emil-forms-and-inputs`, `emil-surfaces`, `emil-interaction-details`, `emil-interrupt-ui`, `emil-animate` for the dock.

- [ ] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `opens_ready_to_type` | `C`, the button and the palette open it with the focus on the summary, the space of the board and the work type used there last |
| `another_space_or_type` | what you filled in stays when the new form has that field; what doesn't fit is named and comes back when you switch back |
| `required_fields` | always in the dialog, marked, checked on "Create", with the focus on the first that is missing |
| `configure_fields` | which optional fields show, per space and work type, remembered; "All fields" shows every one that `can_edit`, and stays on the next time, as "Always open in this view" in Jira |
| `required_field_we_cannot_fill` | "Jirst can't fill in 'Severity matrix' yet" with "Create in browser", which opens Jira's page for that space and type |
| `create` | closes at once; the card and the message say "New" where the key will be, and get the key when Jira gives it; the message has "Open" |
| `create_another` | keeps space, type and fields, empties summary and description, and says what was made |
| `put_away` | a click outside or "Minimize" puts it in the bar at the bottom with its summary; Escape does too when something is filled in, and closes it when not; "Discard" asks first |
| `after_a_restart` | the bar and everything in it is back, from setting `app.create` |
| `one_at_a_time` | `C` while one is in the bar opens that one |
| `refused` | the message has Jira's reason and "Change", which opens the dialog with everything filled in and Jira's words at the right field |
| `not_in_jira_yet` | opening such a work item shows it in the panel with "Jira doesn't have this yet", with "Discard"; when other work items wait for it, the question names them: "ABC-3 loses its new link" or "2 new sub-tasks go too" |
| `move_a_new_one` | offline, a new card is dragged to another column and changed with the status menu: both offer every status in `Form::statuses` of its space and type, without "Asking Jira…", and save a `Status` with an empty `transition`; a message later says so when Jira doesn't allow it |
| `gets_its_key` | on `Created`, the panel, its "Back" list, the selection, a drag and the palette go on with the real one |
| `sub_task` | the parent is asked, or filled in when you start from one; the space follows the parent |
| `on_a_column` | "+ Create" under the last card; summary and work type; Enter creates and keeps the field open for the next, Escape closes; the card is in that column and at the bottom |
| `between_two_cards` | a "+" appears between cards after 300 ms; the new card is there, with a rank edit when the board is ranked |
| `column_with_two_statuses` | takes the first status of the column that a stored work item of this space and type, in its first status, can go to without a form; if there is none to look at, the first status of the column |
| `not_in_this_column` | known beforehand that no transition leads there: it is created in its first status, and a message says in which column it is; known only afterwards: the same message when Jira refuses the move |
| `filter_of_the_board` | with `labels = x` or `assignee = currentUser()` in the board's filter, joined by `AND`, those are filled in, as in Jira. If the card won't show on the board, a message says so with "Open" |
| `boards_with_more_spaces` | "+ Create" asks for the space too |
| `may_not_create` | no "+ Create" and no space in the list where you can't |

- [ ] **Step 2: Build it.** The transitions of a new work item aren't known. For a new one, the status menu and dragging use `Form::statuses` in place of transitions. A space that isn't on the open board has no stored form yet: ask `create_form` and `statuses` together when it is chosen. A column gives `status` with `chosen`, and task 3 does the rest, also after a restart.

- [ ] **Step 3: Try it on Windows** in BFOA and BFOB: from the board, from the palette, a sub-task, an epic with a child made right after it, offline with a restart, and one that Jira refuses because `scripts/test-jira.sh` made a field required meanwhile. Count the work items in Jira afterwards.

- [ ] **Step 4: Commit:** `feat: create work items`. Set F030 and F040 to `done`.
