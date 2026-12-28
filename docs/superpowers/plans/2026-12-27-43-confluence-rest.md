# Confluence: databases, templates and the rest implementation plan

**Goal:** The parts of Confluence around the pages: databases, notifications, tasks, templates, spaces, files in and out, presenting, and Jira and Confluence as one. Then everything is checked.

**Architecture:** Mostly screens on the core of [plan 40](2026-12-27-40-confluence-foundation.md) and the steps of [plan 42](2026-12-27-42-confluence-writing.md).

**Spec:** [2026-12-27-parts-6-7-8-confluence-design.md](../specs/2026-12-27-parts-6-7-8-confluence-design.md). Each task is one block in [confluence-blocks.md](../../confluence-blocks.md).

The global constraints of plan 40 hold here. What Confluence really does is in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md).

## Review focus

1. The first copy of 20,000 pages tells you nothing on the desktop. (Task 2)
2. An export has only what this person may see, and says what it left out. (Task 7)
3. A change to 300 pages meets a refusal at number 120. (Task 6)
4. A work item made from a page exists and the link in the page doesn't, or the other way round. (Task 9)

---

### Task 1: Databases on screen (C40)

**Files:** Create `crates/app/src/wiki/database.rs`, `crates/app/src/wiki/database/{table,cell,cards,board,days,filters,entry,sums,export}.rs`, `crates/app/src/wiki/macros/database.rs`, `crates/core/src/wiki/macros/database.rs`.

**Behaviour**
- Never opened in a browser: "Open it once in the browser, then it is here", with the button and "Try again". Fields that aren't there yet: entries with "Field 1", and they get their names by themselves.
- Table with `table.rs`: resize and move columns, numbers in front, cells with people, tags, dates, links, pages and work items, a panel with one entry.
- Cards in three sizes with a picture, a board by a tag, and a calendar and timeline by a date, with the components of Jira's.
- Views on this computer: make, rename, delete, one that opens first. The names of Confluence's own views are listed with "Its filters aren't shared. Open in browser".
- Quick search, sums below the columns, CSV and HTML, "Copy".
- Adding and changing entries in the cell or the panel where it is allowed. Fields that can't be written are grey. "Delete" opens the browser, because no request does it.
- **With C20:** an embedded database, entry or view in a page shows as a table of ten rows with "Open".

**Decided while building**
- Another thread reads the database and makes the words to search in, and the screen keeps what it had until then. A change shows in its cell at once.
- Filters, sorting, fields and the options of a layout are in one panel at the right, where an entry opens too. Below 720 pixels it takes the place of the entries.
- Without a saved view, a database opens as someone left it. With saved views, the first one opens. A link to one of Confluence's own views opens the database without its filters, because nobody can know them.
- Confluence has three layouts (table, card, board). The calendar and the timeline are extra. An entry has one date there, so the timeline shows a point and not a bar.
- A board has a column per tag of the field and one for entries without any. An entry with several tags is in each of their columns. Dragging it takes away the tag of the column it came from and gives the new one. The menu of an entry has "Move to" for the keyboard. The column without a tag takes away all of them, and Jirst says which when there were several. In the calendar, dragging gives another day and keeps the time.
- Days and times are in the time zone of this computer, as in the editors of Jirst. The calendar, the timeline, filters and files use the same one.
- Tags always take several values, because the API doesn't say whether a field allows that.
- A text with several lines opens in the panel, because one line would lose the others.
- "Duplicate" copies what the API can write, and says which fields stay empty.
- An embedded value (one cell) shows as its whole entry, because the link only says which entry it is.
- A change that Confluence didn't take has a line above the entries, or one below its field in the panel, with "Try again" and "Undo", or "Use mine" and "Use theirs".

**Help** (`create-and-edit-databases`, `database-tour`, `database-views`, `database-fields`, `layouts-and-options`, `filter-your-data`, `sort-fields`, `hide-fields-in-your-database`, `share-databases-entries-or-values`, `perform-simple-calculations-on-your-data`, `export-your-database-data`), read sentence by sentence. Everything that isn't below is there.

| Left out | Why |
|---|---|
| Making, changing, duplicating, inserting and deleting fields, tags and board columns | No API |
| Deleting entries, importing, locking and copying the structure, versions, undo and redo | No API |
| Dragging rows, or cards up and down in a column, and inserting an entry above or below | The API has no order of entries to change. New ones come last |
| Changing people, pictures, links, pages, work items and entries in a cell | The API writes text, number, checkbox, date and tags |
| Colours of tags | The API only gives their names |
| What a field looks up elsewhere (page status, labels and details, work item details, entry details, backlinks) | The API gives `null` |
| The header picture of a page as the cover of a card | Only a field with pictures. The other one needs a request per page |
| Making a view that others see, and "Make default" for others | No API |
| "Copy link" of a view | A view here is only on this computer. Those of Confluence open in the browser, which has it |
| A link to one value | The link to the entry is there |
| PDF | Print the web page. A browser does that better |
| Selecting several rows | Nothing to do with them, because deleting isn't possible |

Tests: `never_opened_in_the_browser`, `fields_come_later`, `field_deleted_elsewhere` (the view goes on and says so), `ten_thousand_entries`, `read_only_field`, `keyboard`, `spoken`, and for the rest `change_and_add`, `not_taken`, `on_the_board`, `filters_and_views`, `a_link_to_an_entry`, `in_a_page`.

### Task 2: Notifications about pages (C41)

**Files:** Create `crates/core/src/wiki/notices.rs`, `crates/core/src/wiki/store/notices.rs`. Modify `crates/core/src/notices.rs`, `crates/app/src/{notifications,desktop}.rs`, `crates/app/src/notifications/settings.rs`.

**Behaviour**
- **Direct:** someone mentions you in a page or comment, replies to you, comments on your page, gives you an action item, resolves your comment. **Watching:** a page that you watch, own or wrote is changed or commented on, and a new blog post or page in a space that you watch. Confluence leaves that last one out of its own list and only sends an email; here a switch per space turns it off.
- They are worked out in the transaction that stores the new version or comment, by comparing with the one before, as [plan 22](2026-12-24-22-notifications.md) does. The rules of that plan hold: told once, nothing about yourself, nothing from the first copy, nothing older than when you started.
- A mention is told once per page and person, also when the page is changed later. For a page without a stored text before, only a version that is newer than the first copy counts, and it is told only when that version is by someone else.
- What you watch comes from CQL `watcher = currentUser()` once an hour, and the spaces with `and type = space` (measured), and at once when you change it here.
- One list for Jira and Confluence, with a filter on product. A row opens the page at the comment or the mention. Several on one page are together.
- The switches per kind are next to those of Jira, also per space.
- Opening the page marks them as read. A page that this person lost takes them along.
- On the desktop: direct ones only, without texts when details are off. "Several at once" is one message per side, so after two weeks there can be one for Jira and one for Confluence.
- What you watch also joins "What happened" on the start screen.

**What was decided while building (C41)**
- The notices are in the copy of Confluence, in tables like those of Jira. `NoticeStore` reads both, and the list puts them together by time.
- **Your page** is one that you own, or made when nobody can say who owns it. **Replies to you** are answers to your comment, and those after yours below the same comment.
- An action item for you is told as that and not as a mention too. It comes from the text, because the list of tasks is asked every 5 minutes. One that is pasted with the same words isn't news.
- Whoever stops watching a page here hears only about mentions, replies, action items and their own comments there, also when it is their page. Stopping in the browser only counts for pages that aren't yours, because Confluence's answer has no difference between "never watched" and "stopped".
- A row opens at the place of the last unread one that is about a mention, a comment or an action item. Changes and likes open the page at the top. An action item that is already done is never told.
- Several changes by one person that you didn't read are one notice, the last. A live doc has a version for every pause.
- Sync sees the last version only. When you change a page within seconds after someone else, their change isn't told, and neither is a mention in it.
- A space counts from the first comparison that has it, as in plan 22. Pages made in the first 10 minutes of a new space aren't told.
- Search is up to half a minute behind, so what you start or stop watching in the browser can take a little over an hour. What you chose here in the last two minutes counts more than its answer.
- What happened more than 90 days ago is never told, also when a page comes back or is shared with you for the first time.
- Opening a comment again is told as well as resolving it.
- "Copy again" starts over: the list is empty, and the choices for Confluence go with its other settings, as that question says.

**Measured on 2026-12-27:** `~/content/search?cql=watcher = currentUser()` has pages, posts and whiteboards, 188 in one answer. Watching a space adds none of its pages. `~/search?cql=watcher = currentUser() and type = space` has the space with its key and name, and no id.

**Help** (`view-your-notifications`, `watch-pages-spaces-and-blogs`, `subscribe-to-email-notifications`). A like on a page that you wrote or watch is told as "3 people like this", at most once a day per page, because sync only sees the number. Left out: someone who shares a page with you, requests for access, email settings and the daily digest, all new blog posts of the site at once, and pages with a label that you watch (no API gives those). A mention of a whole team: the text has only the id of the team. Whiteboards and slides: no API says what changed in them. Confluence keeps notifications for 30 days, Jirst for 90. Its keys `g` `n`, `n` and `p` for one page aren't here, because a page is one row; `J`, `K`, `U` and Enter are.

| Test | Asserts |
|---|---|
| `first_copy_is_quiet` | 300 pages with old mentions: nothing |
| `mention_stays` | a page that mentions me is changed ten times: one notice |
| `mention_moves` | cut and pasted in the same page: nothing new |
| `my_own_change_elsewhere` | nothing |
| `two_weeks_away` | one message on the desktop, everything in the list |
| `resolved_and_reopened` | told once per time |
| `both_products` | read in one filter is read in the other |

### Task 3: Action items and tasks (C42)

**Files:** Create `crates/app/src/wiki/tasks.rs`, `crates/core/src/wiki/tasks.rs`. Modify `crates/app/src/wiki/{page,actions,space}.rs`, `crates/core/src/wiki/store/tasks.rs`.

**Public:** `WikiScreen::{Tasks, SpaceTasks { space }, PageTasks { id }, PersonTasks { id }}`; `Shell::tick_task((page, local id), done, words)`, which gives the message with "Undo"; `Store::{task_rows, lay_ticks, ticks, knows_tasks}`; `Task::{day, words}`; `adf::task_at`.

**Behaviour**
- **Tasks:** what is assigned to you, what you made, and per space, page or person. To do or done, with date, page and who gave it. Late ones first in red, those without a date last. Ticking works here with undo, and in the page. It works in a report too (C56).
- A list per space is in the menu of that space, one per page in "…" of the page, and "Of someone…" and "In a space…" are in the button at the top and in the palette. A profile has the button "Tasks", which goes there too.
- Yours come from the tasks of C14, once a minute while the screen is open, and offline from the copy. Until sync asked once, the screen says that your tasks aren't here yet, because an empty table isn't "nothing to do". Those of a space, page or person are asked with `tasks(Of::…)`, also between two colleagues. Until there is an answer, and offline, that list has only yours and says so.
- What was ticked stays in its place until the list opens again, so another press takes it back. What comes from sync while the pointer is on the rows waits for "Show what changed".
- Measured on 2026-12-28: after the `PUT` of a tick both the list of the page and that of the space have it at once (6 of 6, within 0.3 seconds), and in the text of the page only `state` changes. A list of action items in a page that is new took a second.
- An answer can be from before the tick of a moment ago. So the screen remembers which ticks waited, and lays those that arrived on the old answer until the next one. It takes a waiting tick that someone discards for one that arrived, so without a connection that one shows as done in a list of others until Confluence answers.
- **The day** is the one in the text. `dueAt` is midnight where the account is, so in UTC it is often the day before, and this computer can be in another zone. Without a date in the text it is the nearest midnight in UTC.
- In a page: a tick doesn't need the editor. It is there for who may edit the page. In the editor person and date are pieces of the line, and Enter makes the next one (C28).
- A ticked task makes a version of the page. Many ticks on one page go one by one, and an open draft follows (C26). An open editor shows a tick from elsewhere once Confluence has it, like any other new version.

**Help** (`add-action-items-and-mentions`, `insert-the-task-report-macro`). Left out: opening Rovo or another agent from a mention, which only the browser does; mentioning a team, because the editor of Jirst offers people only; that a mention sends an email only the first time, which Confluence does by itself. The notification for who gets an action item is C41's. The report itself, with its filters, columns and order, is C56's, and its form came with C36.

Tests: `tasks_of_a_space` (Kim gives Bob a task on a page that I can read: it is there), `late_in_my_time_zone`, `task_removed_from_its_page`, `no_tasks_is_news_once`, `two_hundred_tasks` (300, half of them ticked) in the core, and `spoken`, `focus_after_ticking`, `refused_tick`, `not_allowed`, `space_without_a_connection`, `tick_arrives_in_an_asked_list`, `tick_from_elsewhere`, `tick_while_news_waits`, `tick_while_reading`, `news_between_two_presses`, `page_to_look_at`, `tick_while_editing` in the app. Ticking without a connection and losing the answer were tested with C26.

### Task 4: Templates on screen (C43)

**Files:** Create `crates/app/src/wiki/{templates,template_form,template_edit}.rs`, `crates/core/src/wiki/edits/templates.rs`.

**Behaviour**
- A panel next to a new page: templates of this space, of the site, those that come with Confluence, and your own blocks. Search, categories, starred, a preview. It goes away when you type and comes back from the menu.
- A form for the variables, then the page as a draft. The labels of the template come along. Instructions show in grey in the editor only.
- **A template has no version,** so before sending, the one on the site is fetched and compared with the one the edit started from. Different: the merge of C07, or a question. The old body is kept until what comes back is `same`, and otherwise "Put the old one back" is there. Making one stores the ids that were there, and after a lost answer a new one with that name and text is it.
- The steps from a template to a page are in task 12 of plan 40. Keep the words of `heard` with the template, because asking them takes a conversion of its own. When `Listed.unreadable` isn't 0, nothing is removed from the kept list.
- Pictures and files can't be in a template. That is a rule of Confluence, so adding one says that.
- Converting takes 1 to 2 seconds. The list and the ones you used are kept, so those work offline.
- A page that has text already asks before it is replaced, with undo.
- **For who may:** make, change and delete templates of a space, and those of the site for administrators of Confluence. The editor writes ADF, and Confluence takes storage format, so it is converted, and compared after reading it back. Variables of all three kinds survive that in both directions (measured). A template with variables keeps them: they are single blocks in the editor, `/variable` and `/instruction` make them.
- `create-from-template` in a page is a button that does this.

**Decided while building** (2026-12-28)
- Confluence converts a template once, with a word of our own in the place of each answer and a day in 1971 in the place of today. That text is kept, and the answers go in on this computer. So one that was used before works offline with any answer. It is thrown away when the template changes.
- Saving a template doesn't go through the queue of page edits, because a template has no version and no place among the content. What someone writes is a draft in the copy. It stays until Confluence has it, also after a restart or a lost answer.
- Between the look at the site and the save is a moment that nobody can guard.
- What is typed while a save is on its way is stored after the answer, as a change of what was sent. When an earlier text turns out to have arrived, the same save sends the newer one after it.
- Once a save puts the change of someone else in, that is in the draft and on the screen too, before it is sent. So saving again, or putting the old one back, never takes it away. What is typed before the screen has it is put together with it in `TemplateDraft::typed`, which every store goes through. When that can't, the next save asks.
- "Put the old one back" is a save of its own. What this person wrote and the old text both stay in the draft until Confluence has it.
- The labels of a template go only on a new page. One that is published already keeps its own.
- A button asks for its template by its id when the lists don't have it, such as one of another space or one made just now.
- Signing out names the templates that aren't in Confluence yet, like it does pages.
- A star is only on this computer, because the API doesn't give the stars of Confluence.
- Losing a space takes its templates away. A draft of this person for it stays, and can't be sent. Every list of templates shows it, so someone can still copy the text.
- Blueprints are never changed. The API takes that, and then the whole site has the changed one.
- Labels are one field with a space between them. A list like that of a page would need a template that Confluence already has.
- The list next to a page doesn't ask Confluence again within ten minutes.

**Help pages, sentence by sentence** (from a paraphrase of the pages, not word by word)

Built: the list next to a new page, live doc and blog post, that goes when you type and comes back from the menu; categories, search, preview and star; the form for variables; making, changing and deleting templates of a space and of the site; name, description and labels; variables with one line, several lines or a list; instructions; the button in a page, with its title and space.

| Left out | Why |
|---|---|
| Rows and columns of a field with several lines | Our fields grow with the text |
| "With a template" below the title of a page | No API says it |
| Turning off, promoting or changing a template of Confluence | In the browser |
| Sharing block templates, and the ones of others | No API. Your own are on this computer |
| A preview under the mouse | The chosen one shows its preview |
| A button for a template of Confluence itself | Its key is only known to Confluence, so the button opens the page in the browser |
| Templates from the Marketplace, and those of the old editor | In the browser |

**Help** (`create-a-page-from-a-template`, `create-a-template`, `edit-a-template`, `delete-or-disable-a-template`, `create-and-manage-block-templates`, `insert-the-create-from-template-macro`). Left out: promoting and turning off those of Confluence (browser).

Tests: `templates_of_a_lost_space` (nothing of them stays, also not offline), `template_changed_meanwhile`, `template_answer_lost`, `template_came_back_different`, `variables_everywhere`, `convert_fails` (the page stays empty and says so), `variable_survives_editing`, `offline_used_before`, `template_deleted_meanwhile`, `not_allowed`, `typed_while_it_was_sent`, `keeps_what_someone_else_did`, `screen_lacks_what_someone_else_did`, `goes_on_after_it_is_saved`, `one_draft_for_one_template`, `one_by_its_id` and `unsent_has_changed_templates`. These are in the core and ran. On the screen, in `wiki/template_tests.rs`: starting from one with the keyboard only, a page with text and undo, a conversion that fails, the button (also of another space and offline), writing one, a conflict, the change of someone else, a draft of a lost space, and who may change what. The final check (C59) tried it in the running app.

### Task 5: Making and setting up a space (C44)

**Files:** Create `crates/app/src/wiki/{space_create,space_settings,space_people,space_settings_tests}.rs`. The steps come from C52.

**Behaviour**
- Make a space: name, key, description, private or for everyone. It opens when it is there, which can take a minute.
- Change name, description, categories and overview page. Theme and default classification, when there are any. Archive and bring back. Deleting asks to type the key, and says that it takes everything along for good.
- **People:** who has which role, by person, group and everyone. Add, change, take away. A site with old permissions shows them, and changes them if C52 found that a token may. Otherwise "Change in browser".
- You can't take away the last administrator, and taking away your own role asks first.
- Content of the space that is restricted, archived or in the trash, for who may see that.

**Help**, sentence by sentence. What isn't here is built.

| Page | Left out, and why |
|---|---|
| `create-a-space` | Icon, choosing another scheme of permissions than "as usual" or "only you", files from Google Drive and Microsoft, the owner of a space, another key for a space that is there: no API. Confluence asks for a unique name but doesn't check it, so Jirst doesn't either |
| `change-the-space-name-and-logo` | The icon: no API |
| `use-labels-to-categorize-spaces` | None. The list per category is "Spaces" (C21) |
| `archive-a-space`, `remove-a-space` | None. There is no question before archiving, because "Undo" and "Bring back" do that |
| `delete-a-space` | The trash of spaces, and bringing one back from it: the API deletes for good at once, so the dialog says that. A backup as CSV: the browser |
| `add-change-or-remove-peoples-access-from-your-space` | Adding an app or a team: Jirst can't search those. They show when they have a role, and can change and go |
| `what-are-confluences-roles`, `manage-user-roles` | The table with every permission of a role, own roles, copying the access of another space, default access for new spaces: for administrators, in the browser. The description of each role is in the list to choose from |
| `what-are-user-classes` | Classes with people from outside the site can be taken away and not given: one wrong click would show the whole space |
| `troubleshoot-access-problems-at-the-space-level` | Searching for a person to see every group and class that gives them access: who is in a group isn't known. The list of roles says that someone in a group has what the group may do too |
| `custom-access-and-how-to-transition-to-roles`, `faq-role-based-access-in-confluence`, `manage-permissions-on-the-space-level` | Separate permissions ("Custom access") only show, because an app can't change them. "Add people" gives someone who has them a role. Taking them away is for the browser, and so are bulk changes, the fallback role and Roles central, which are for administrators of the site |
| `what-is-a-confluence-group` | Making groups: for the administrator of the site |
| `apply-a-theme-to-a-space` | Making and installing themes: the browser. The row is only there when the site has a theme |
| `set-a-default-classification-level-for-content` | Making levels: for the administrator of the organisation. The row is only there when there are levels |

Also left out: turning features of a space on and off, rights for analytics, requests for access (no API). Opening a space to everyone on the internet stays in the browser on purpose.

**Decided while building:**
- The form of a new space is also the one for name and description. It goes out when someone presses "Save", and only what they changed. Leaving it with something typed asks.
- A new space opens by itself only when its maker is still on the same screen, without a dialog, an open editor or a comment on the page that isn't sent. Otherwise a message has "Open". After a restart it is just in the list.
- A new space that Confluence refused has "Change…" in the message and in the pending edits. That opens the form again, and what comes out of it goes into the same pending edit, only while that is refused. So there is never a second space.
- The overview of a new space comes a moment after the space, so until then the screen says that and not that someone limited it.
- When a change of a role, theme or level arrived, what someone chose stays on the screen until Confluence answered again, and nothing about it can change meanwhile. It would start from an old value. "Undo", another choice and "Discard" of what still waits don't count as arrived. A list that was open meanwhile changes nothing and says why.
- Each part goes by its own right of this person: `administer`, `manage_users`, `manage_look_and_feel`, `archive` and `delete` in the operations of the space (measured on the test site). So a "Manager" changes who may use the space and not its name.
- Refused changes of a space are lines on top of its settings, not above each of its pages.
- "Restricted" and "Archived" come from the tree in the copy, so they have what this person can see. Restricted blog posts are with them, and archived ones don't exist in Confluence.
- Someone without a known name shows with the end of their id, so nobody takes away the wrong one.

Tests: `key_exists`, `made_after_a_while` (a lost answer is `space_answers_late` of C52), `refused_space_goes_on_meanwhile`, `leaving_asks`, `details`, `roles_of_people`, `role_list_open_while_one_arrives`, `undo_and_choose_again_offline`, `second_choice_is_refused`, `theirs_in_pending_edits`, `discard_offline`, `last_administrator`, `own_role_asks`, `undo_of_own_role_asks`, `not_an_administrator`, `free_plan`, `old_permissions`, `no_connection`, `delete_needs_the_key`, `hidden_content`, `restricted_blog_post`, `keyboard`. In the core: `make_a_refused_space_again`.

### Task 6: Many pages at once (C45)

**Files:** Create `crates/app/src/wiki/{manage,manage_bar}.rs`, `crates/core/src/wiki/manage.rs`, `crates/core/src/wiki/store/batch.rs`.

**Behaviour**
- A list of all content of a space or a search, with columns you choose: title, kind, status, owner, changed, labels, place, views when asked. Filters on contributor go to Confluence, and those on label and status say so while the first round is still going. Filters on created, not changed for some time, **with C25** nothing that links to it, owner who left, status, label, kind.
- Select with Space, Shift, Ctrl+A, and a parent with or without what is below.
- Move, archive, trash, owner, status, labels, star, watch, **with C46** export. Each asks once with the number and what goes along.
- Each page is its own edit, with one progress and one undo where the API has a way back. A refusal is listed with its page, and the rest goes on.
- 2 writes per second at most, so that 300 pages don't use up the limits of the site.
- CSV of the list.

**Decided while building**
- "Manage content" is in the menu of a space and in the palette. "Manage these" on the page "Search" opens the same list with everything that search finds. Files, comments and spaces that it finds aren't in it, and it says so.
- The lines come from the local copy, in the order of the tree with blog posts behind it, so the list opens at once. A filter or search that the copy can't answer goes to Confluence too, at most 10,000 ids.
- Something is only chosen while it shows. A filter that hides it, or a page that goes, takes it out of the choice, so nothing happens to what nobody sees. The box and Space choose what is below too. Ctrl or Alt choose only that one, and the menu of a row has both in words.
- A batch is all edits with the same moment in `made`, with a row in the table `batch` for its name and number. `next_edit` holds the next edit of a batch until half a second after the last write of one. Edits outside a batch go in between, and nothing about it is lost by a restart.
- The tree makes batches too, when someone moves, archives or deletes several there. So does "Undo".
- "Stop" takes back what still waits. What Confluence refused stays in the list of pending edits, which shows those first when there are more than 100. A change that someone made to one of them before the batch, and that still waited, is there again as it was: the edit of the batch has it under `was`. That is also so when the batch only cancels that change. Then nothing goes out for that page, but the edit is there for "Stop". Taking back one edit of a batch in the list of pending edits does the same.
- "Undo" of what still waits is done at once. "Stop" of an "Undo" doesn't bring that back.
- Where Jirst doesn't know the labels or status of a page yet, "Undo" takes the change back as long as it waits. After that it says how many can still have it.
- Deleting several leaves out what has another change that needs an answer, and says so. The others go.
- What a search found can be in several spaces. Each space gets its own request for archiving.
- At most 500 at once, which takes some four minutes. Confluence archives at most 500 in one request as well.
- What can't be done with some of the chosen ones is said with the reason, and the rest goes on.
- Star and watch go at once, with the number in their name. Owner and watch have no undo: only the new owner or an administrator can change an owner back, and the copy doesn't know who watched what.
- Views are asked one by one, for the rows on the screen. So there is no order by views, and a CSV file says how many have none.
- "Owner left" asks Confluence whether the accounts of the owners are still active, once someone turns it on.
- The columns and the order are kept on this computer. Columns that don't fit next to a title of 220 pixels are left out from the right.
- Labels, status, owner, star, watch and export are behind "More" in the bar, because a window of 720 pixels has no room for more buttons.

**Help** (`manage-your-content-tree`, `manage-content-in-a-space`), read sentence by sentence. Everything that isn't below is there.

| Left out | Why |
|---|---|
| Turning pages into live docs, and automation | No API |
| Opening and closing parents in the list | Everything is open, with what is below a page further to the right |
| "Last active", which counts views and comments too | Asking that takes several requests per page. "Not changed for" goes by the last change |
| Parents that can't be moved or archived together with others | Not needed: Jirst says what goes along or moves up, and looks who can see it afterwards |

Blog posts are in the list as well, which Confluence doesn't do. Drafts aren't.

Tests in the core: `refusal_in_the_middle`, `restart_in_the_middle`, `two_per_second`, `stopping_the_rest`, `stopping_gives_back_what_waited`, `stopping_a_move_gives_back_the_one_before`, `stopping_gives_back_what_a_batch_cancelled`, `stopping_a_move_that_cancelled_another`, `stopping_keeps_the_question_of_the_move_before`, `stopping_a_move_holds_words_for_fewer_people`, `dropping_one_gives_back_what_waited`, `undo_of_what_waits_leaves_nothing`, `undo_where_nothing_is_known`, `undo_labels` (only where it was added), `parent_and_child_selected` (moved once), `ids_of_everything`, `who_left`, and those of the list itself in `manage/tests.rs`. In the app: `selected_page_disappears`, `twenty_thousand_rows`, `keyboard`, `label_for_many`, `moves_two`, `status_owner_and_watch`, `exports_two`, `archives_two`, `archives_in_two_spaces`, `deletes_without_the_stopped_one`, `undo_of_a_delete_that_stopped`, `stops_halfway`, `stop_gives_back_what_waited`, `own_filters`, `of_a_search`, `list_as_csv`.

### Task 7: Export and import on screen (C46)

**Files:** Create `crates/app/src/wiki/{export,import}.rs`.

**Behaviour**
- **Export** of a page, with those below it, or a selection: PDF, Word, HTML in a zip or folder, Markdown. Options per kind. Macros are worked out first (`Out::plain()`) and pictures fetched, with progress and "Stop". Before it starts: how many pages, and which have no text in the copy yet.
- What failed is named in the dialog and left out with a note in the file. Never half a file under the final name: it is written next to it and then renamed.
- Print is PDF, opened.
- **Import:** choose files, **with C29** drop them on a new page, **with C16** on the tree. A list shows titles and what will be lost. Then drafts, or pages below a parent. Several files come below "Imported" with the date. That one is restricted to you, as in Confluence, unless you choose otherwise (**with C26**). Until C26 is there, and when restricting is refused, imported pages are drafts.
- A title that exists gets a number, and the list says so.

**Decided while building**
- "Export…" and "Print" are in the menu of a page and in the palette. The menu of several rows in the tree has "Export 3 items…". A folder goes along with its title. Databases, whiteboards and drafts stay out, and the dialog counts them before it starts.
- Only the published version goes in the file, as in Confluence. Comments go along when someone turns that on.
- A macro that Confluence has to work out is asked for, four at once. Without an answer the last stored result goes in, and without that a link. A chart becomes its table, and a chart of Jira's what Confluence gives for it, or a link.
- Pictures on another site become links, because fetching them tells that site who reads the page. Pictures of the page are fetched one after the other.
- Closing the dialog stops the export. When something is missing from the file the dialog stays open and lists it, up to 200 lines.
- "Print" makes the PDF in `opened/print-…` next to the local copy and opens it. The next start deletes it.
- A folder is never written over. A file is, after the system's own dialog asked.
- Nothing in what Confluence sends says that an organisation blocks exports: `operations` has no word for it (measured in C29). So Jirst can't follow that setting.
- "Import files…" is in the menus that create something and in the palette. Word, HTML and Markdown can also be dropped on the tree, on a row of it (then they go below that page), and on a new page that is still empty. On a page with words they become files. A folder can only be dropped, because the system's dialog chooses files.
- Imported pages are drafts unless someone chooses "Published pages". Then "Only I can see them" is on for several and off for one. When Confluence refuses the restriction, as on a free plan, neither the page above them nor anything below it is published.
- Importing the same file twice asks by showing it: the list says "This title is there already, so it becomes Roof (2)", and each file has a checkbox.
- Pages in several levels, from a folder or zip, keep their levels. All drafts are stored in one transaction, so there is never half an import. They stand in the order of the files, after what was there. When publishing them fails halfway, the message says that the rest are drafts.

**Help** (`export-content-from-confluence-cloud`, `export-content-to-word-pdf-html-and-xml`, `customize-exports-to-pdf`, `wide-tables-may-be-cut-off-in-pdf-export`, `import-content-into-confluence-cloud`, `import-data-from-html-to-confluence` and its two pages with questions), read sentence by sentence. Everything that isn't below is there.

| Left out | Why |
|---|---|
| Style sheets, title page, headers and footers of a space | No API reads them. Paper, landscape, a new sheet per page and a list of the pages are options |
| XML and CSV of a space | Only for another Confluence, and no API makes them. The browser does |
| Pages of deactivated accounts and pages you can't see | An export only has what you may see |
| Margins and page size in millimetres | A4 and US Letter. The browser that shows the PDF can print it differently |
| Google Docs and OneDrive | They need a login with Google or Microsoft. Save as Word first |
| A new space from a zip | Pages can go in a space that exists, also a new one made in Jirst. It would only save that step |
| Importing as live docs | Drafts can be changed first. A live doc is seen by others at once |

Not measured: 300 pages in under 3 minutes and 500 MB. The test exports 300 small pages, without a limit on time.

Tests: `stop_halfway`, `stop_at_a_picture`, `half_a_file` (`disk_full` and `file_is_open_in_word`), `not_written`, `no_browser`, `three_hundred_pages`, `picture_missing_and_macro_offline`, `what_goes_along`, `import_thirty_files`, `import_twice` (asks), `one_file`, `for_everyone_and_one_left_out`, `dropped_on_a_new_page`, `dropped_on_the_tree`, `nothing_to_import`, `from_the_menus`, `comments_in_talks`, `plain_results`, `in_the_order_of_the_files`, `disk_full_while_publishing`, `ten_thousand_equal_titles`. "Print" and a macro in the result of another macro have no test. What becomes of charts, Jira macros and files in each kind of file is in the tests of C10.

### Task 8: Presenter mode (C47)

**Files:** Create `crates/app/src/wiki/present.rs`, `crates/core/src/wiki/present.rs`.

**Behaviour**
- Full screen from the menu, the palette and Ctrl+Alt+P, the key of Confluence. Ctrl+Alt+R is the one on a Mac and works everywhere. A part per heading, table, layout and rule, as in Confluence. Next: right, down, Enter, Space, a click. Previous: left, up. A list of parts, Home and End.
- Larger letters, wide tables that fit, macros and pictures. A light on the pointer, dark or light, a clock.
- The computer doesn't turn off its screen, as for the wallboard. No notifications on the desktop meanwhile.
- A QR code with the address of the page, made here with the crate `qrcode` without default features.
- Escape goes back to the place in the page that was shown.

**Decided while building**
- It starts with the whole page, without anything faint. "Next" goes to the first part. A part that is only a heading takes the table or columns right below it, and a rule and empty lines are never a part. Columns are one part, also with headings in them.
- "Next" in a part that is higher than the screen scrolls first. Page Down and Page Up do the same, because a remote control sends those.
- It has its own reader, so the page keeps its place, and Escape goes to the block that was at the top. Who only looked at the start comes back where they were.
- It always shows the newest text, without asking as the page does. When the page changes, the part with the same name stays, or else the one in the same place. A page that is gone closes it.
- A link to a heading of the page goes to its part. Every other link opens in the browser, because Jirst would open it behind the presentation. Boxes of action items can't be ticked. A press in a macro is for that macro, also when it has nothing to press there.
- A live doc shows as Confluence has it, also while its editor is open. With unpublished changes in an open editor, the menu doesn't have "Present".
- Larger letters make the columns of a table wider, but never so wide that it has to scroll for that. A table that has more columns than fit still goes sideways.
- The code has the short address with the id, so its squares are large. A page that Confluence doesn't have yet has no code.
- `two_screens` tests that leaving full screen, taking the window elsewhere and going back changes nothing. The window opens on the screen that it is on.

**Help** (`present-your-page-with-presenter-mode`), read through a summary. Everything that isn't below is there.

| Left out | Why |
|---|---|
| The template for presenter mode | Templates of Atlassian are not in the API. Someone who has it can start from it in the browser |
| The buttons at the top right | They are in a row at the bottom, where they never lie on the text |

Tests: `parts` (a page without headings is one part), `part_that_is_too_long` (scrolls first, then goes on), `page_changes_meanwhile` (stays at its part), `two_screens`, `keyboard`, `spoken`.

### Task 9: Jira and Confluence together (C48)

**Files:** Create `crates/app/src/wiki/{make_item,jira_work}.rs`, `crates/core/src/wiki/jira.rs`.

**Behaviour**
- **Make a work item** from selected words in a page: the create dialog of Jira with the words as summary and a link to the page. When it has its key, a link to it is put behind the words, as a normal publish. Several at once from the rows of a table or a list, with a look at them first.
- When the page can't be changed (no right, conflict): the work item is there, and a message says that the link isn't, with "Copy".
- The link has a step of its own, `link items`. It looks at the published text, puts the link in and saves that. A draft of yours on that page isn't published by it, and follows.
- **Jira work of a page**, **with C25** in the details and **with C24** also what is in its macros: work items in its text, in its macros, and work items that link to it, from both copies, with status and who has it.
- Pages linked to a work item show their title, who and when, and open in the side panel. `edit/page.rs` searches the copy.
- Mentions of a page in comments and descriptions show the title from the copy.

**Decided while building**
- The work item goes to Jira first. Until it has its key, the words that get the link are in a setting of the Jira copy, `app.links_in_pages`, because taking over a real id changes the temporary ones in every setting in the same transaction. The link is remembered before the work item is saved, so a crash in between leaves a line that is thrown away, and never a work item without its link.
- Jirst gives the links to the queue of Confluence when Jira made one, after each sync and when it starts, and then forgets them. Doing that twice is harmless: an address that is in the queue or on the page already is skipped.
- Work items made together are one new version of the page, so twenty rows send one mail to who watches it. One that Jira refused doesn't hold up the others.
- The link is a card directly behind the words, without a space. A card has no letters, so the places of comments and of other links stay right.
- Someone published in between: it looks again and puts the link in the new text. Words that are gone, or that nobody can tell apart any more, become a refused edit of their own, and the other links go on. A refused link doesn't hold up what you publish later.
- "Several" is a choice in the create dialog and not a dialog of its own, so the space, the work type and required fields work the same. It takes the innermost table or list around the words: of a table the column where the selection starts, without rows of only header cells. Rows that have a work item already start without a tick, also when it is in another cell, in one that goes on from the row above, or when its link still waits or was refused. "Undo" of a refused link forgets that. Selecting several rows ticks only those. At most 100 at once. A summary can't be changed there.
- A work item from a page never goes into a plan, and gets a web link to the page when you may link in that space.
- The details name the work items of the page. Of web links Jirst only knows those of work items that someone opened, so it says that there can be more.
- The list of pages to link asks Confluence only when the copy has nothing that fits.

**Help** (`use-jira-and-confluence-together`, `insert-the-jira-issues-macro`), read sentence by sentence. Everything that isn't below is there, also from earlier blocks.

| Left out | Why |
|---|---|
| Suggestions, summaries and descriptions by Rovo | No API |
| Reports by blueprint | Their pages come from a template |
| Making a work item while editing a page | A draft would have a link without a key until Jira answers. Publish first, or make it with C and paste its address |
| Linking new work items to the epic of the page | The epic is a field in the dialog. Nothing on the page says which one it is |
| Sprints in the work of a page | Jira gives the pages of a sprint to nobody but its own screens |
| The number of work items that you can't see | Jirst says nothing about those |

Tests: `offline_both` (first the work item, then the link with its real key), `page_changed_meanwhile`, `own_draft_on_that_page` (not published, no conflict), `no_right_on_the_page`, `required_fields`, `twenty_rows`, `work_you_cant_see` (nothing about it), `keyboard`.

### Task 10: Fetching and changing entries (C51)

**Files:** Create `crates/core/src/wiki/databases/{fetch,edits}.rs`, `crates/core/src/wiki/calls/databases.rs`, `crates/core/src/wiki/store/databases.rs`, `crates/core/src/fake_wiki/databases.rs`.

**Public:** `Store::database(id) -> Option<DatabaseCopy { database: Option<Database>, views: Vec<TheirView>, is_whole, at, edits: Vec<EntryEdit> }>`, where no copy means that sync didn't ask yet and no `database` that nobody opened it in a browser; `Store::{can_change_entries(id, now), add_entries(id, entries, now), change_entries(id, changes, now)}` with `CellChange { entry, field, saw, to }` and `CantChange`; `Field::has_time`; `WikiCommand::Database(id)` for one inside a page, while `Open(id)` does it for an open one; `WikiEvent::MadeEntry { database, was, id }`. After `add_entries` and `change_entries` a screen sends `WikiCommand::Send`. "Mine" in a conflict is `retry`, "theirs" is `drop_edit`, and another value for the cell is an answer too. `Store::database` reads all entries, so call it in the background.

**Behaviour**
- Entries, fields and the names of views when a database opens, and kept for offline. A cell with a page, person or work item keeps the id, and its name comes from the copy. `DATABASE_NOT_FOUND` with a live login is a state of its own. Without fields it asks again after a minute, at most ten times.
- Pages of entries can repeat or skip some while someone changes the database (documentation). `Database::read` takes out the doubles. For skipped ones it compares the ids in the answers and reads all pages again when the answer had doubles, at most three times, and otherwise with the next refresh.
- **Adding and changing** of text, number, checkbox, date and select, at most 100 entries in a request. 403 `FEATURE_NOT_ENABLED` is remembered per site for a day.
- This API has nothing against doubles. So the ids that were there are stored before adding. After a lost answer it reads again after 5 seconds, 30 seconds and 5 minutes, because the documentation says that one look proves nothing. One new entry with the same values is it. None after that, or several: it asks, and **never sends again by itself**. An entry doesn't say who made it.
- **A change** whose answer got lost is looked at the same way. When the cell has another value than before and than mine, someone else was there, and it asks.
- Two people change one entry: each field on its own, with the same rules for a conflict as a field of a work item.

**Decided while building**
- An open database is read again every minute, a large one every minute per 250 entries, up to 10 minutes. In the background every 10 minutes, and at once when the window gets the focus. One that nobody opened in a browser is asked every minute. One inside a page is read once.
- An entry that was in the copy and isn't in an answer of several parts is also a reason to read again, because one that is deleted meanwhile makes another one slip away without a double. After three readings that don't agree nothing leaves the copy, and `is_whole` is false.
- Looking after a lost answer is 5 seconds, 30 seconds and 5 minutes after the request. For a change too: one that still isn't there after that asks, and isn't sent again. A change is all or nothing, so when one of its cells has my value, all of them arrived.
- "Try again" for a new entry looks once more before it sends, for the words that went out and not for what the person made of them since. That difference becomes a change of the real entry. When there are more of them than were sent, it doesn't add another one and still asks. Whoever wants one more adds it.
- When Confluence calls an entry gone while reading still has it, each entry of that change goes separately. The one that is gone is tried again after a longer wait each time, at most five times, or longer when it was made here less than 5 minutes ago.
- A tab becomes a space, because Confluence leaves tabs out.
- What is typed after a restriction waits for it, also in an entry that is still only here. When that restriction is taken back, those words stop, as a publish does.
- For 5 minutes after a change an answer with the old value counts as behind, until one has the new value.
- A cell that is stopped (conflict, gone, refused) gets an edit of its own, and doesn't hold up the others. A new entry waits while nobody knows about the one before it, because two with the same words can't be told apart.
- A cell that is changed again takes the place of what waits. While the first is on its way, the second one also accepts that value.
- Changing a new entry changes what goes out, or waits for its real id.
- Text with formatting can't be changed here, because Confluence takes only plain text and the formatting would get lost.
- `WRITE_FAILED`, `RESPONSE_VALIDATION_FAILED` and `SERVICE_DISABLED` save nothing, says the documentation, so after those it goes again by itself.
- Left out: the name of a work item in a cell. It shows its key, because names are in the copy of Jira. C40 can look them up there.

Tests: `not_enabled`, `lost_answer_adding` (the fake shows the entry ten seconds later: one entry), `lost_answer_and_a_colleague_changes` (theirs stays), `other_field_changed`, `pages_shift` (one entry double and one skipped: complete after the second round), `dead_login_isnt_not_found`, `two_hundred_entries` (two requests), `offline_change`, `never_opened_and_then_fields_later`, `adding_that_nobody_sees`, `change_that_nobody_sees`, `two_with_the_same_words`, `one_cell_doesnt_hold_up_the_rest`, `changed_while_it_goes_out`, `reading_is_behind`, `write_failed`, `every_kind`, `restriction_goes_first`, `changed_and_then_it_arrives`, `change_that_waited_for_its_entry`, `new_entry_that_is_deleted`, `try_again_with_two_of_them`, `one_conflict_per_cell`, `compares_with_what_is_there`. Writing is only tested against the fake, and the note of the block says so.

### Task 11: Docs in a space of Jira (C57)

**Files:** Create `crates/app/src/space/docs.rs`. Modify `crates/app/src/space.rs` and `crates/app/src/screens.rs` by one tab.

**Behaviour**
- A tab "Docs" on a space in Jira, with the content tree of a Confluence space that you choose. The API doesn't say which one Jira shows there, so the choice is yours, on this computer, and the first time the space with the same name is on top.
- Pages open next to the tree, without leaving the Jira side. Search in it, and make new pages.
- Without Confluence on the site there is no tab.

**Decided while building**
- The tree is the one of the sidebar and a page is the view of the Confluence side, so search, order, menus, dragging and new pages (C29) are the same. Only one of the two places shows at a time. The sidebar goes back to its own space.
- The tab opens what was open last in it, or else the overview. A page is a step for "Back".
- A page of the chosen space opens next to the tree, wherever someone chose it while the tab is open. Everything else of Confluence, such as another space, goes to the Confluence side, and "Back" comes back.
- There is no side panel for pages here, because the tree is in its place. A work item opens in the panel of Jira.
- With the keyboard in the tree or the page, the keys are those of Confluence. Elsewhere on the screen they are those of Jira.
- With less than 720 pixels, the tree and the page take turns. The one with the keyboard stays.
- When the chosen space is gone, the tab says so and asks for another one. While Jirst is copying Confluence it says that instead, and the choice stays. Someone who is writing keeps the page until they close the editor.
- An archived page opens from the tree or a link, but not by itself the next time.
- When Confluence goes, the board opens, with a message.

**Help** (`use-docs-in-jira-cloud`, and the two pages it links to: `enable-and-disable-pages` and `pages-for-next-gen-projects`), read on 2026-12-28.

| In Jira | Here |
|---|---|
| Docs is a tab in the navigation of the space | Built |
| An admin of the space adds the tab with "+" | Left out: the tab is there on every site with Confluence, because the choice is only yours |
| Connect a Confluence space, one at a time | Built, on this computer |
| Connect a folder or a page | Left out: the task is about a space. The tree remembers what is open in it |
| Make a new Confluence space from here | Left out: "Create space" is on the Confluence side, and then the list has it |
| "Manage connection" | "Choose another space" in the menu of the space and in the palette |
| All pages and folders below it show | Built, as the content tree |
| Restrictions of Confluence hold | Built: the copy has only what this person may see |
| Someone without Confluence is asked to try or join it | Left out: there is no tab then |
| Search | Built, by title |
| Filter by type: pages and live docs, whiteboards, folders | Left out: the icon says the type, and the Confluence side has a search with that filter |
| Sort by the alphabet or the default order | Built, with "My visits" and "Last updated" |
| An item opens beside the list, to edit, comment and share | Built |
| Open it in a new tab | "Open in Confluence" for the other side of the window, and "Open in browser" |
| "Create", and "+" on an item, for a live doc, page or whiteboard | Built. A whiteboard is made in the browser |
| Templates | Built with a new page (C41) |

Tests: `chosen_space_disappears`, `space_that_is_not_here_yet`, `no_confluence`, `two_spaces_one_name`, `space_with_the_same_name_is_on_top`, `back_to_the_board`, `sidebar_keeps_its_own_space`, `keyboard`, `narrow`, `new_page`, `archived_page`, `unreadable_copy`, `list_is_new_each_time`, `space_goes_while_writing`.

### Task 12: Final check of Confluence (C59)

Follow the skill `swarm-final-check`.

- Every sentence of every page in [the list of help pages](2026-12-27-44-confluence-help-pages.md) against the app, first. Every row of the feature map.
- The lines `**With Cxx:**` in the four plans: each is built.
- The five cases of each plan, in the Windows app and on the test site.
- The targets of the design, in a release build with `make_wiki_site`, on a quiet computer.
- One day as a user: write a page with everything in it in Jirst, look at it in Confluence in the browser, change it there, and compare.

**Done on 2026-12-28**, in one pass: the help pages of rows F206 to F282 and F304 next to the code, and four testers in the Windows app on the test site, with the lists that the blocks had left. Nothing crashed and nothing that was published got lost.

**Fixed**

| What went wrong | Now |
|---|---|
| Nothing could be made below a page that Jirst had opened: "You can't make a page below …" | It can. Confluence says "create" about the page itself, and Jirst looked for "create page" |
| "Search titles" in "Manage content" found any of the words, so "Select all" and "Delete" took too much | All words have to be in the title, as in Confluence |
| "Undo" after deleting or moving many pages was gone after 10 seconds, while that still went on | It stays 20 seconds and one more for each page, up to 500 |
| A page with "User profile" or a new emoji gave "Confluence changed something", and the next publish asked about changes nobody made | What Confluence adds to those doesn't count as a change |
| A page that a work item links to closed the work item and showed nowhere, on the side of Jira | It opens on the main screen |
| A list of work items could not be put in a page | "Work items" in the list of macros, with a query, columns and rows. It is the macro from before, which Confluence still shows |
| `/instruction` in a template did nothing | It asks for its words |
| Enter in the calendar of a date did nothing, and what someone typed next was gone | It chooses the day |
| A database had no chosen cell until someone clicked in it, so the arrows did nothing | The first cell is chosen when the keyboard comes there |
| No work item from a page without a connection in a space whose board was never open | Sync fetches the forms of a space where someone creates something |
| Mentions said "@Unknown" on pages that came with many at once | The name from the copy |
| In a database, the chosen cell was gone when its entry went, and the keyboard started again at the top | The entry that takes its place is chosen, and Enter changes it only after someone goes to a cell |
| A page with many headings scrolled slowly | "On this page" draws only the lines in view |
| One test that only Windows builds didn't build, so none of the app's tests ran there | It builds, and all of them run |
| The question before deleting a template lost the keyboard, a column could not be dropped on its own bar, a wrapped macro showed its key as a name | Fixed |

**Open, with what is there.** None of these loses data.

- Work items: turning a pasted search into a list, changing a list of today, and its count view. A page made from a work item opens the browser. Each work item from a page gets a web link of Jirst next to the one that Confluence makes itself.
- Notifications: Jira can tell of an old mention again after someone loses and gets back a work item that last changed more than 90 days ago. Confluence keeps who read what (`wiki/store/notices.rs`), Jira doesn't.
- "Undo" of a move takes a page back when someone since gave it another place below the same parent. Below another parent or in another space it stays.
- Editor: the language, line numbers and wrapping of code; panels with a colour or emoji of their own; `:)`; guides while someone pulls at a picture; the content of your own block template; mentions of a team; the colours of the slices of a pie chart. The day that the arrows choose in a calendar can't be seen.
- "Create from template" can't be inserted or set up, and its button always makes a page. A copy of a synced block is pasted as text.
- Macros: "Show all updates", "Display full list", five columns of the contributors summary, a list of excerpts to choose from, comments and descriptions of spaces in the live search, two labels at once in "Filter by label".
- Comments: pictures, editing one of someone else as an administrator, and a word about comments on pictures.
- Finding: archived pages in the search, "Archived" next to a link to one, addresses of labels, recent spaces, a list of what you watch, making a personal space, a line that drafts of the browser aren't in "Drafts".
- Archived pages: labels and restrictions can be changed in Confluence, not here. The free plan can't try it.
- Spaces: who has access by name, what a role allows, "Export space", classification of whiteboards and databases, a new page in an archived space.
- `file_that_doesnt_open` waited in vain for 20 seconds once in the run of all tests on Windows, while a release build ran. Alone it passed six times out of six. The test reads the file while sync deletes it, which Windows can refuse.
- Database: "Cover image" never has a picture, because the API gives no files of a database.
- Looks: a message at the top right covers the buttons of a page. A refused role or restriction still says "changed" for a moment. A sideways scrollbar lies over the last row of a table. Dates in notifications are "2027-02-10". At 720 wide the buttons at the words lie over the sidebar.

**Speed,** in a release build on the owner's computer on 2026-12-28, with the made-up site of 20,000 pages. Nothing else of the swarm ran, but the programs of the owner did.

| Action | Target | Measured |
|---|---|---|
| Switch between Jira and Confluence | 50 ms | 26 to 57 ms in the quietest run, with 107 the first time and once 190. In the last run 37 to 72 ms, half of them above 50. The side of Jira was at "All work" with 10,000 work items |
| Open a usual page, 24 KB on average | 100 ms | 20 to 52 ms, and once 96 and once 159 ms |
| Open a page of 2,000 blocks | 200 ms | 113 to 174 ms, and once 239 ms, the first time |
| Scroll in that page | 60 frames per second | 30 ms per step with the driver, and 27 ms on a usual page. The driver itself takes 18 to 22 ms of that. It was 52 ms, because "On this page" drew all 180 headings each time. The frames themselves can't be counted with the driver |
| Tree of a space with 17,000 pages | 100 ms | 36 ms to read it |
| Quick search, per letter | 50 ms | 19 to 29 ms, and 52 ms at most in a busier run |
| A keypress while writing | 16 ms | 9 to 14 ms, with one of 21 ms, in a usual page and in the one of 2,000 blocks |
| The whole tree after the first sign-in | 60 s | 15 s, with 100 ms per request |
| All texts after that | 15 minutes | 1,700 in 30 s, so about 6 minutes for 20,000 |
| Someone else's change to the open page | 20 s | 13 s on the test site |

A page with 20 macros over 20,000 pages takes 153 to 181 ms, and [plan 41](2026-12-27-41-confluence-reading.md) wanted 100. More than half is the first list of pages below a page, which reads the whole tree. Switching and this one are open.

**One day as a user,** by one tester on the test site: pages written from nothing and from a template, with tables, macros and pictures, then published, moved, commented on and changed from both sides. The stored text and what Confluence shows were what Jirst showed. Changes that came through the API while someone wrote went together with the draft, and "Keep both" kept both.

**Not tried by anyone:** what needs a second person, a paid plan or a window of Windows itself. So: exporting to a file and importing one, dropping files from Explorer, the clipboard with pictures, other keyboards, a screen reader, a second screen, messages on the desktop, and signing out with drafts. Tests cover these, except for the windows of Windows itself.

### Task 13: Keyboard shortcuts and small jobs (C61)

Split off from task 12, so that this is built while other blocks still run.

- Selecting words of a page with only the keyboard, for a comment on them. C31 left it out.
- **Keyboard shortcuts of Confluence** (F217): each key on the help page `keyboard-shortcuts-markdown-and-autocomplete` works, or the list says what is used here and why.
- Small jobs that nobody had: a line in the README, the texts of the first start, which say only Jira.

**Decided while building**
- F7 puts a caret in the text of a page, as in browsers. The arrows, Home and End move it, with Ctrl by word or to the end of the page, and Shift selects. It starts at what the mouse selected, or at the first letter in view. After scrolling away it goes on from what is in view. F7, Escape or a press with the mouse ends it.
- It is off until someone asks for it, because without a caret the arrows scroll, and people read more than they select.
- It goes through the lines in the order of the text, which is also the order of what is selected. So in a table the line below is the next cell. Down to a line that was never drawn goes to its first letter.
- Text that isn't shown, such as the table of a chart or a hidden excerpt, has no place for the caret. It goes on in the direction of the key, and what is selected goes over it. Whether text is shown is only known once its block was drawn, so a frame later it moves on by itself.
- A long line of code scrolls sideways only with the mouse, so the caret can be out of view at its end. What is selected is right.
- A screen reader hears the letter, word or line that the caret comes to, or what is selected.
- The first start says "your Atlassian site", because Confluence is optional. Choosing spaces on a large site is only about Jira, and says so.
- Keys of Confluence work only on its side, and not while someone types or a menu is open, like all others in Jirst.
- Ctrl+Alt+P was "Previous comment" and is free now for presenter mode (C47). Ctrl+, does it.

**Help** (`keyboard-shortcuts-markdown-and-autocomplete`), read on 2026-12-28. The formatting keys, `/`, `:`, `@`, `{` and Markdown are in the table of C49 in [plan 42](2026-12-27-42-confluence-writing.md).

| In Confluence | Here |
|---|---|
| The list from the menu, with Shift+? and Ctrl+?, and Ctrl+/ while editing | Built |
| The list has the keys of your own system, by group | Built, with those of the editor below those of the screens |
| Turn off only the general keys | "Use keyboard shortcuts" turns off those that type a character, on both sides |
| Notifications Ctrl+Alt+O, For you H, Recent G, Starred 8, Overview V | Built |
| Search with Alt+Shift+Z | Built, next to `/` and Ctrl+K |
| Show or hide the sidebar with Ctrl+[ | Built, next to `[` |
| Undo and redo | Built in the editor. Elsewhere "Undo" is in the message about what you did |
| Create a page with Win+Alt+C | `C`. Keys with Win are for Windows |
| Live doc Ctrl+Shift+D, blog post Ctrl+Alt+Shift+B | Built |
| Edit `E`, publish Ctrl+Enter, with a comment Ctrl+Shift+Enter, find Ctrl+F | Built before |
| Comment Ctrl+Alt+C, next Ctrl+., previous Ctrl+,, next unread Ctrl+Shift+U | Built |
| Ctrl+] for the comments in the text, and for the panel with comments | The panel. Its menu and the palette hide the colours |
| Watch Ctrl+Alt+W, share S, labels A, star F, details Ctrl+Shift+I | Built. Sharing is by email, as in the menu |
| Files with Win+Alt+T | `T`, for the same reason as `C` |
| Presenter mode Ctrl+Alt+P | Built |
| Select comment Ctrl+Alt+E | Left out: Ctrl+. opens a comment with the keyboard in it. While editing the key aligns |
| Focus the handle of a table with Ctrl+Alt+Shift+R | Opens "Column width", which does the same with a number |
| Select a row or column with Ctrl+Alt+Shift and an arrow | Left out: in Jira's editor these move a row or column, and one key does one thing in both. Shift and the arrows select cells |
| Rows and columns before and after, cell options with Shift+F10 | Built before |
| Rovo with Ctrl+Win+. | Left out |
| Keys for whiteboards | Whiteboards open in the browser |

Tests: `select_with_the_keyboard`, `select_by_word_and_to_the_end`, `caret_at_what_the_mouse_selected`, `caret_past_what_is_not_shown`, `escape_on_a_link_beside_a_caret`, `keys_of_a_page`, `comment_with_only_the_keyboard`, `keys_of_confluence`, `keys_to_screens`, `dialog_lists_them`, `every_key_does_one_thing`.

## Five cases that must not go wrong

1. You select 300 pages, press "Trash" and see that it was the wrong space. "Undo" brings back all of them, each in its place.
2. An export to PDF of a restricted page goes to a folder. Nothing of it stays in a temporary folder.
3. Everyone in a space of 2,000 people comments on one page. The list of notifications has one group.
4. A template of the site has a variable that is also in its title, with `&` and quotes in the answer.
5. Jirst starts for the first time on a site without Confluence, and a week later the company buys it. The switch comes by itself.
