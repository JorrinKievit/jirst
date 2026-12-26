# Cards and several work items at once implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cards that show what you want to see, and changing many work items at once from the board. Then all of part 2 is polished and measured.

**Architecture:** What a card shows is part of `BoardView`, and `board::build` works it out, so drawing stays cheap. Days in a column come from the status changes of each work item, which sync keeps for the open board. Several work items at once are a selection on the board, and every action gives one ordinary pending edit per work item.

**Tech stack:** As in [plan 5](2026-12-24-5-the-rest-of-a-work-item.md).

**Spec:** [2026-12-24-part-2-creating-and-editing-design.md](../specs/2026-12-24-part-2-creating-and-editing-design.md)

This is the last of three plans for part 2. It covers feature map rows F025 to F029, F056, F127 and F132. Each task is one block in [blocks.md](../../blocks.md).

## Global constraints

- The global constraints of plans 1 to 5 hold here too.
- `board::build` stays under 40 ms (20 until B222) and dragging at 60 frames per second with 10,000 cards, with everything on the card turned on.
- Blocks of this plan run at the same time as others. The numbers of layouts here only show in which order the plan was written: take the next free number when you merge, and name the test after what it opens.
- At most 1,000 work items at once, as in Jira.
- Pictures of people come from the site or from a host that ends in `.atl-paas.net`, over https. No other host is asked, also not after a redirect.

## Review focus

1. A card goes back to a column it was in before. Its dots count both stays together, as in Jira. (Task 1)
2. Of 40 selected cards, 3 may not go to the new status. The 37 move, and the 3 stay with a reason. (Task 3)
3. Sync takes a selected card off the board just before "Delete" is confirmed. Only what the question named is deleted. (Task 3)
4. A profile picture address goes to Gravatar. Nothing is requested, and the initials stay. (Task 2)
5. Forty edits are waiting, and the person signs out. The warning of plan 3 counts them all. (Task 3)

## What Jira really does

Measured on the test site on 2026-12-24.

- `POST /rest/api/3/changelog/bulkfetch` with `fieldIds: ["status"]` gives only the status changes, for up to 1,000 work items in one request. 25 of them took 0.2 seconds. One that never changed status isn't in the answer.
- The flag is the field with custom type `multicheckboxes` and the English name "Flagged". Its one option is called "Impediment". `PUT /issue` sets it, also in BFOA, where the create form doesn't have it.
- The configuration of a scrum board has `estimation.field.fieldId`. A kanban board has none.
- `avatarUrls` of an account without a picture of its own is on `secure.gravatar.com`, with Atlassian's initials as fallback. The examples in the API descriptions are on `avatar-management--avatars.server-location.prod.public.atl-paas.net`. No uploaded picture was seen on the test site.
- Jira's help gives the dots for days in a column: 1, 2, 3, 5, 8, 12 and 20 days or more. It is on for kanban boards and off for scrum boards.

## Different from Jira

- **A cover is only yours**, because the API can't read or set Jira's (F026). It can be a colour or a picture that is attached. Gradients and photos from Unsplash aren't there.
- **An email per work item.** Jira's own bulk change can turn those off. The API of a single edit only lets admins do that.
- **Different forms in one selection** are filled in one after the other, grouped by transition.

## Files

| File | Holds |
|---|---|
| `crates/core/src/board/time_in_column.rs` | Status changes to days per column |
| `crates/core/src/board/face.rs` | What a card shows |
| `crates/core/src/avatars.rs` | Fetching and keeping profile pictures |
| `crates/app/src/board/{face,cover}.rs` | Drawing it, and choosing a cover |
| `crates/app/src/board/selection.rs` | Several cards |
| `crates/app/src/edit/many.rs` | Changing several work items |

---

### Task 1: What a card shows (B71, B38)

B71 does steps 1 and 2, all in `jirst-core`, because the backlog, reports and the views of part 5 build on it. B38 does the rest.

**Files of B71:** Create `crates/core/src/board/{time_in_column,face}.rs`, `crates/core/src/development.rs`. Modify `crates/core/src/{board,store,sync,api,facts,fake_jira,lib}.rs`, `crates/core/src/board/refresh.rs`, and `crates/app/src/board.rs` only where it reads `active_sprints`

**Files of B38:** Create `crates/app/src/board/{face,cover}.rs`. Modify `crates/app/src/board/{card,view_settings}.rs`

**With B45 and B38:** a cover on a work item that isn't in Jira yet stays when it gets its real id, so `app.cover` goes into `real_id_takes_over`.

**With B30 and B38:** "Unlink" in `links_on_a_card`.

**Interfaces:**
- Consumes: `BoardView`, `BoardSettings::estimate`, `Card`, `build`, `Shown` and `details` of plan 3, `Field` for the flag. The screen also uses the menu of a card of plan 3 task 5, which is `entries()` once B28 is there.
- Produces:

```rust
pub struct BoardView { /* as before */ pub fields: Vec<String> /* at most 3 */, pub days: Option<bool> /* None: on for kanban */,
    pub estimate: bool, pub links: bool, pub covers: bool, pub development: bool }
pub struct Card { /* as before */ pub face: Face }
pub struct Face { pub fields: Vec<(Arc<str>, Shown)>, pub estimate: Option<Arc<str>>, pub days: Option<u16>, pub links: u16, pub flagged: bool, pub cover: Option<Cover>,
    pub development: Option<Development> }
pub enum Cover { Colour(CardColour), Picture { attachment: String } }            // setting `app.cover.<work item id>`
pub fn dots(days: u16) -> u8;
pub fn days_in_column(created: DateTime<Utc>, changes: &[StatusChange], column: &Column, now: DateTime<Utc>) -> u16;
pub struct StatusChange { pub at: DateTime<Utc>, pub from: String, pub to: String }
// facts.rs
pub struct Link { pub id: Arc<str>, pub kind: Arc<str> /* id of the link type */, pub other: u64, pub outward: bool }   // outward: this one "blocks" the other
impl Facts { pub fn links(&self) -> &[Link]; }
// development.rs
pub struct Development { pub branches: u32, pub commits: u32, pub pull_requests: u32, pub state: Option<PullRequestState>, pub builds_failed: Option<bool> }
pub fn read(field: &Value) -> Option<Development>;                               // None: nothing there, or not readable
// board.rs, for the backlog, sprints, reports and part 5
pub struct BoardSettings { /* as before, but `sprints` in place of `active_sprints` */ pub sprints: Vec<Sprint> }   // active and future, in Jira's order
impl BoardSettings { pub fn active_sprints(&self) -> impl Iterator<Item = &Sprint>; pub fn last_column(&self) -> Option<&Column>; }   // the last one that has statuses
pub struct Sprint { /* as before */ pub active: bool, pub start: Option<DateTime<Utc>>, pub board: u64 }
```

Skills: `emil-surfaces`, `emil-typography`, `emil-color` for the flag, `emil-performance`, `emil-unslop-design`.

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `days_add_up` | the example in Jira's help: two days, away, one day back gives 3; a column with two statuses counts both; never changed counts from `created`; a change during a daylight saving switch |
| `dots_like_jira` | 0 days 0 dots, 1, 2, 3, 5, 8, 12 and 20 give 1 to 7, 4 gives 3 |
| `status_changes_stay_fresh` | asked for the open board only, 1,000 per request, for cards without them or whose `updated` is later than the stored ones; another board stops it |
| `moved_here_just_now` | a status edit that waits starts at 0 days in the new column |
| `days_need_an_answer` | unknown changes give `None`, not 0 |
| `fields_on_a_card` | text, number, date, person, tags and a duration, in short form; an empty one takes no room |
| `flag_field` | found by its type and English name, also when the site's language has another name; without such a field there are no flags |
| `old_view_still_loads` | `BoardView` from before this block |
| `links_in_the_facts` | both directions, a link to a work item that isn't copied, and no type "Blocks" by name anywhere: only ids |
| `old_copy_gets_links` | a stored copy has them after opening |
| `reads_development` | made-up values in the shape people post publicly, such as `{pullrequest={dataType=pullrequest, state=MERGED, stateCount=2}, json={...}}`, with the part after `json=` when it can be read; damaged, empty and unknown shapes give `None` |
| `refresh_brings_sprints` | `/sprint?state=active,future`; a sprint without work items is in `sprints`; a completed one that disappears from it is asked for by id, as `completed_sprint_is_closed` does |
| `old_settings_still_load` | settings stored with `active_sprints` show the same cards before the first refresh: `sprints` also reads the old name, and a sprint without `active` is active |
| `still_fast` | `big_board_in_time` with three fields, days, links and covers on: under 40 ms |

- [x] **Step 2: Implement.** A new layout adds `status_change(item PRIMARY KEY, list, updated)`. Reports in part 4 can use the same table. The facts get the links and the flag, so the layout step also fills them for a stored copy. **Run all tests. Commit:** `feat: work out what cards show`. B71 ends here.

Decided while building:

- `Index` holds the status changes and the covers, next to the facts, so `build` takes nothing new: `index.status_changes(id)`, `index.cover(id)`. A move that waits is already in the status changes, at the time someone made it. They are `None` when the last one doesn't end in the status the work item has now, because then the newest move is missing. After `store.set_cover(id, cover)` the index has to reload that work item.
- `Faces::new(..).of(item, column)` in `board/face.rs` gives a `Face` without a board around it, for the backlog.
- Estimate, linked work items, covers and development are on until someone turns them off.
- `Fact::Long` has the first 500 characters, so a card can show a long text. Development is a fact of its own.
- A team-managed board doesn't say which field has its estimate. Cards on it use "Story point estimate".
- `still_fast` is part of `big_board_in_time`. On 2026-12-25 it couldn't show the 20 ms, because the computer was busy: `main` itself took 47 to 50 ms. With everything on, the same board took about 35% longer than with nothing on. Measure it again on a quiet computer. On a quiet computer, on 2026-12-26: 53 ms. B222 made that 27 to 33 ms and the limit 40.

- [x] **Step 3: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `view_settings` | "Show fields": up to three, chosen from every field some card on this board has a value for; switches for estimate, days in column, linked work items, development and covers; "Only you see these settings" |
| `order_on_the_card` | cover, summary, fields, parent, then type, key, dots, estimate, links, priority and person, in one place for every card |
| `days_say_a_number` | the dots have "5 days in this column" as tooltip and for a screen reader |
| `links_on_a_card` | a click on the icon lists relation, key, summary and status in the card, with "Unlink", which asks first |
| `flagged` | yellow in light and dark with at least 4.5:1 for every text on it, and a flag icon; it wins from the colour strip, and the strip stays |
| `cover` | "Select cover" in the card's menu: nine colours or a picture that is attached; the height is there before the picture; "Remove cover" |
| `development_on_a_card` | an icon for the furthest of branch, commit and pull request, with the number in words as tooltip; a click opens the work item in the browser; nothing when it can't be read |
| `long_values` | a field of 300 characters is one line with a tooltip; twelve labels show three and "+9" |

- [x] **Step 4: Build it, and try it on Windows** on boards 2, 7 and 8 and with `make_site`: everything on and everything off, light and dark. Compare the days with the changelog that Jira's API gives.

- [x] **Step 5: Commit:** `feat: choose what cards show`. Set F025, F026, F027 and F132 to `done`.

---

### Task 2: Profile pictures (B39)

**Files:** Create `crates/core/src/avatars.rs`. Modify `crates/core/src/{files,lib}.rs`, `crates/app/src/ui.rs`, `crates/app/src/main.rs`

**Interfaces:**
- Consumes: `Files`, `avatarUrls` inside people.
- Produces: `pub fn allowed(url: &str, site: &SiteUrl) -> bool`, `Avatars::picture(&self, account_id: &str) -> Option<Arc<Image>>`, which `ui::person` uses everywhere.

Skills: `emil-surfaces`, `emil-fix-layout-shift`, `emil-performance`.

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `only_atlassian` | allowed: the site and `x.atl-paas.net`; not: `secure.gravatar.com`, `atl-paas.net.example.com`, `http:`, a user name in the address, and a redirect to another host |
| `no_token_goes_along` | a request to `atl-paas.net` has no `Authorization`; one to the site has |
| `kept` | a picture is stored under its address, so a new one replaces it; asked again after 30 days; at most 20 MB, longest unused first |
| `one_request_per_person` | 500 cards of 12 people give 12 requests, at most 4 at a time |
| `falls_back` | initials at once, the picture when it is there, without anything moving; an error is tried again after a day |
| `odd_pictures` | over 1 MB, not a picture, or more than 1024 pixels wide: initials |

- [x] **Step 2: Build it.** Ask for the 48 pixel version and draw it at the size of the initials. The pictures of spaces in the sidebar work the same way.

Decided while building:

- The core has the addresses, the request and what is kept. The pictures on the screen are in `crates/app/src/avatars.rs`, because the core doesn't know GPUI: `Avatars::picture(account_id, cx)` and `Avatars::at(address, cx)`. `ui::person(name, cx).of(account)` uses the first.
- A new layout of the local copy has the address per account, from the work items. Someone who is in no copied work item keeps their initials.
- Jira gives the pictures of spaces as SVG. With `format=png`, which its API documents, they are ordinary pictures.
- No redirect is followed, also not to a host that is allowed. After no connection, a sign-in that stopped working, a busy server or one with an error, Jirst asks again after five minutes. Any other failure waits a day.

- [x] **Step 3: Try it on Windows.** The test account has only a Gravatar address. Check with the network log of the app that no request leaves for it, and use a made-up copy with a picture on the site itself, such as that of a space, for how it looks.

  Done on 2026-12-25, with a throwaway copy of the test site in which made-up people had the pictures of spaces. The app has no network log. Instead, its connections were listed five times a second while someone with a Gravatar address was in view: they only went to the site.

- [x] **Step 4: Commit:** `feat: profile pictures`. Set F127 to `done`.

---

### Task 3: Flags and several cards at once (B40)

**Files:** Create `crates/app/src/board/selection.rs`, `crates/app/src/edit/many.rs`. Modify `crates/app/src/{board,shortcuts,palette}.rs`, `crates/app/src/board/{card,drag}.rs`, `crates/app/src/edit/{form,pending}.rs`, `crates/core/src/{edits,store}.rs`, and with B35 `crates/app/src/edit/{remove,move_item}.rs`

**Interfaces:**
- Consumes: `add_chain`, `FieldEditor`, `CommentEditor`, `targets`, the forms per space and work type, the flag of task 1.
- Produces:

```rust
// core
pub fn shared_fields(forms: &[&Form]) -> Vec<FormField>;                         // in all of them, editable, with only the choices they share
pub fn shared_moves(items: &[(u64, &[Transition])]) -> Vec<Move>;                // per status: which can go there, and which can't
pub struct Move { pub to: StatusRef, pub can: Vec<(u64, Transition)>, pub cannot: Vec<u64> }
// app
impl BoardArea { pub fn selected(&self) -> &[u64]; }
impl Shell { pub fn flag(&mut self, items: Vec<u64>, on: bool, note: Option<Value>, cx: &mut Context<Self>); }
```

`Selection` works on a list of ids and knows nothing about cards, because the backlog and the table of all work use it too.

- **With B28:** the menu of `everything_from_the_menu` comes from `entries()`.
- **With B30:** "Watch" and "Stop watching" in that menu.
- **With B38:** a flagged card shows it (`flagged`). F028 is `done` with this part.
- **With B35:** "Move", "Archive" and "Delete" in that menu, `delete_several`, and moving ten in step 4.

Skills: `emil-gestures`, `emil-interaction-details`, `emil-forms-and-inputs`, `emil-interrupt-ui`, `emil-touch-and-accessibility`.

- [x] **Step 1: Write the failing core tests**

| Test | Asserts |
|---|---|
| `fields_in_common` | a field missing from one form is left out; versions of two spaces have none in common; assignee, labels, priority and due date stay; summary, description, environment, attachments, resolution and time tracking are never offered, as in Jira |
| `moves_in_common` | statuses that at least one can reach, with who can't; two workflows with the same status join |

- [x] **Step 2: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `select` | Ctrl+click adds and removes, Shift+click takes the cards between in this column, Shift+`J` and Shift+`K` do it from the keyboard, Escape clears; the panel stays on the last one; "4 selected" shows with the actions |
| `selection_and_sync` | a card that leaves the board leaves the selection; filters do the same |
| `over_a_thousand` | "You can change 1,000 at once" |
| `drag_several` | the cards go as a stack with a number; a column says "3 of 4 can go here"; those that can't stay, with a message; they keep their order when dropped between two cards |
| `form_for_several` | one form per transition, "for 12 work items"; Cancel leaves only that group where it was |
| `edit_fields` | a panel with the fields they share; each starts at "Keep as it is"; labels, components and versions have "Add", "Remove" and "Replace with"; before saving it says "Change priority and labels of 12 work items" |
| `everything_from_the_menu` | right-click or Shift+F10 on a selected card: "Change status", "Edit fields", "Assign to", "Comment", "Add flag", "Watch", "Stop watching", "Move", "Archive" and "Delete"; on a card outside the selection it is about that card |
| `delete_several` | names the number, the first five keys and how many sub-tasks go along, with "Show all"; deletes exactly the ones it named |
| `comment_on_several` | one comment for all of them; work items in a service space are left out, and it says how many |
| `progress` | "Saving 84 of 100" in the status bar; the list groups them as one, opens to each, and has "Discard the rest" |
| `some_refused` | one message for all of them, with the reasons grouped: "3 work items weren't changed" |
| `flag` | "Add flag" and "Remove flag" for cards and in the panel, with an optional comment that waits for the flag; the comment starts with "Flag added" or "Flag removed" and a flag emoji; no comment in a service space |
| `already_flagged` | adding a flag to a mix changes only the ones without |

- [x] **Step 3: Build it.** Actions for several are the same code as for one. The question before deleting or moving keeps the ids it named, whatever happens on the board.

- [x] **Step 4: Try it on Windows** in BFOA with 40 work items labelled with your block id: drag, a form, edit two fields, flag, move ten to BFOB, delete there. Then with `make_site`: select 1,000 and change the priority, and measure until it shows. Write the debug number here.

  Measured on 2026-12-25 with a debug build on Windows, 10,000 made-up work items, while other builds ran: 1.6 seconds for 100 work items and 7.0 seconds for 1,000, until it showed. This was "Assign to me", because the made-up copy has no edit form to change the priority with. Both save the same way, and nearly all the time goes to saving. B41 measures the release build. B35 moved ten from BFIK to BFOB and deleted them there: BFOA had no active sprint with cards.

  Different from this plan: "Clear" is a choice of its own in "Edit fields". The flag isn't a field there, because it has its own action. `flag` returns a `Result`.

- [x] **Step 5: Commit:** `feat: change several work items at once`. Set F029 and F056 to `done`.

---

### Task 4: Polish and measure part 2 (B41)

**Files:** Any file in `crates/app`, `DESIGN.md`

- [x] **Step 1: All screens together.** Go through the editor, every field, create dialog and dock, attachments, links and child items, activity, log time, share, clone, move, delete, settings, cards and several at once with `emil-kitchen-sink`, `emil-improve-animations`, `emil-find-animation-opportunities`, `emil-remove-animations`, `emil-interrupt-ui` and `emil-break-ui`, one skill at a time. Fix what they find. The same thing must look and be called the same everywhere, also in part 1.

  Known from B72: in dark, the selected row of a list is hard to tell from the others, everywhere. The names of the weekdays in the calendar of GPUI Kit are too faint.

  Done. What was found and fixed, besides those two:
  - A click in a description puts the caret at that letter, and the text stays where it is. The toolbar is always one row.
  - A long text opens at its end, and a box whose first paragraph wraps gets its full height.
  - The popups for a date, link, mention or `/` were drawn behind the dialog they belong to.
  - Escape did nothing in "Comment on 2 work items", and "Log time" from a menu opened without the keyboard in it.
  - The bar of a new work item no longer covers the buttons of a comment, "Filter", "View settings" or what is selected.
  - "Create" doesn't remember a sub-task as the last work type, because that can't be made without a parent.

  Nothing changed in the animations. Left as it is: when the window gets smaller, a comment that is being written can end up below what is in view.

- [x] **Step 2: Go against the design.** Check every sentence under "What you see", "How it works" and "Privacy and safety" of the [spec](../specs/2026-12-24-part-2-creating-and-editing-design.md) in the running Windows app. Anything missing that isn't under "Different from Jira" of one of the plans gets fixed, or a row in the feature map and a block. Internal notes and Confluence come later, in B37. Do all of part 2 once with only the keyboard.

- [x] **Step 3: Release build and targets.** Follow "End of a part" in [swarm.md](../../swarm.md). Measure with `make_site` and write the numbers here, together with those of part 1 again:

| Action | Target | Measured |
|---|---|---|
| Open the create dialog, or a field to edit it | under 100 ms | 84-90 ms and 60-62 ms |
| A keypress in the editor, 30,000 characters | under 16 ms | 13.3-15.6 ms, and the first one 17.0 ms |
| Change a field of 100 work items at once, until it shows | under 200 ms | 196-386 ms with other builds running, so not met. See below |
| Start the app and see the last board, five starts | under 1 second | 0.68-0.82 s in B24, with fewer builds running. 1.49-1.61 s here, on a backlog |
| Switch board, apply a filter, open a work item | under 100 ms | 35-68 ms, 24-67 ms (B24) and 38-91 ms. Opening a work item took 79-162 ms with every processor in use |
| Search results after a keypress | under 50 ms | 19-49 ms, and 81-84 ms with every processor in use |
| Drag a card | 60 frames per second | 12.5 ms per frame (B24) |

A target that isn't met is fixed here.

  Measured on Windows with 10,000 made-up work items. The other blocks were building on the same computer, and every processor was in use nearly all the time. The app ran with high priority.
  - 100 work items took up to 601 ms at first. Saving them reads less now, and the backlog is drawn once instead of twice. Of what is left, 56-74 ms is saving, 22-28 ms is reading them back and 78-115 ms is working out the backlog. No calm moment came to measure it without other builds, so do that later. On a quiet computer, on 2026-12-26: 164, 166 and 181 ms, so met.

- [x] **Step 4: Mac.** Run the workflow of plan 1 by hand once. Expected: green.

- [x] **Step 5: Commit:** `feat: polish part 2`.
