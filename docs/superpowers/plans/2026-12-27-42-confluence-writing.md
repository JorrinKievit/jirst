# Confluence: writing and working together implementation plan

**Goal:** You write, comment and keep order in Confluence from Jirst, and nothing you typed gets lost.

**Architecture:** Every change is a step in the queue of [plan 40, task 14](2026-12-27-40-confluence-foundation.md). Three blocks give the core its steps, the others are screens on the editor that exists.

**Spec:** [2026-12-27-parts-6-7-8-confluence-design.md](../specs/2026-12-27-parts-6-7-8-confluence-design.md). Each task is one block in [confluence-blocks.md](../../confluence-blocks.md).

The global constraints of plan 40 hold here. What Confluence really does is in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md).

## Review focus

1. Jirst stops while you type. At most one second of text is gone. (Task 3)
2. You restrict a page and publish something secret in it. The restriction arrives first, or nothing does. (Tasks 1 and 4)
3. You drag a page with 300 pages below it to another space. (Tasks 2 and 10)
4. An inline comment is on words that you deleted. (Tasks 5 and 6)
5. A bulk copy or archive takes minutes and Jirst closes. (Task 2)

---

### Task 1: Changes around a page (C26)

**Files:** Create `crates/core/src/wiki/edits/{around,labels,stars,watch,status,owner,title_extras,tasks,restrictions,classification}.rs` and `crates/core/src/wiki/calls/{watch,states,restrictions,classification}.rs`.

**Public:** one function per change on `Store`: `set_labels(id, add, remove)`, `star`, `star_space`, `like`, `watch(Watched::{Content, Space, Label}, on)`, `set_watcher(id, person, on)`, `set_status`, `set_owner`, `set_emoji`, `set_width`, `set_cover`, `tick_task(page, local id, done)`, `restrict(id, (from, to), me, locks_out)` and `set_classification(id, from, to)`. Each gives an `Undo` for `Store::undo`, which gives one that does it again, or a `NotNow` that says why not. `WikiCommand::Send` after each.

**What shows:** `Store::{content, children, current, tree, space, spaces, tasks, shown}` have what waits laid over what Confluence has. Who watches, the level of a page and the list of a restriction aren't in the copy. A screen asks for those with `calls::{watch, classification, restrictions}` and lays what waits over the answer with `Store::{watching, watchers, classification, restrictions_now}`. `Store::restrictions(id)` has what the copy knows of a content and everything above it, and `None` is "not known", not "open". `calls::states::choices` has the statuses to choose from.

**Behaviour**
- Each shows at once and has an undo, except a new owner: only an administrator could turn that back, so it asks first. The overview and blog posts have no owner to change. The last value counts when someone clicks quickly.
- Labels send what was added and what was removed, one request each, because Confluence refuses all of a request for one wrong label. A space in a label becomes a hyphen, as the help says, because Confluence makes two labels of it otherwise. A sign that Confluence refuses is `NotNow::InLabel`, before anything goes out.
- Page status, a ticked task, a new owner and a rename make a version of the page. So their step and "Publish" of the same page go one after the other, and an open draft follows through `follow` of C07.
- Emoji, width and header image are properties with a version of their own. 409: read and send again.
- A task that is in a page is ticked with `PUT /tasks/{id}`. A task without an id on the site yet is part of the text.
- **Restrictions:** who may see and who may edit, people and groups. What you changed goes with `POST` and `DELETE` for those people, never the whole list, so that someone whom a colleague just took off stays off. To close a page, you go on the list first with `update`, together with the people you chose, and then the state. To open it, the state goes last. Only a question that names what you lose sends `allow-self-lockout=true`. A page that isn't made yet and has restrictions is a draft first, then restricted, then published. When restricting is refused, publishing waits.
- Stars and watches of spaces too.

**Decided while building:**
- A new value takes the place of the last change about the same thing that waits, and of one that was stopped. That one keeps its place in the queue, so a publish that waited for a restriction waits for the new one. When the page has the value already, nothing is left.
- **Taking back a restriction that Confluence never got** puts the publishes that waited behind it back into the draft, both with "Undo" and with "Cancel". Otherwise the secret text would go out to more people than it was meant for. Any change that lets someone see or edit more does the same with what still waits and was meant for fewer people, also when Confluence has the first restriction already. What a text was meant for is the last restriction before it. When the text itself is on its way, the change has to wait (`OnItsWay`). A new title, a file or a comment that waited behind it stops with `NotRestricted`, and "Try again" sends it.
- **A page that isn't made yet** takes all of these too, by its temporary id. They wait for the edit that makes it, and show meanwhile. An `Undo` from before still finds the page by its real id. Taking back a restriction that waits makes such a page only a draft again.
- When a page is open and stays open, a name that Confluence doesn't let you take off its list is left there, because the list means nothing then.
- `restrict` adds this person to the list when a page is closed and neither list names them. `LocksYouOut` comes before sending when they are certainly off, and from Confluence when only a group could still have them in it. The answer to the question is `locks_out`, or `Store::restrict_anyway` for one that Confluence refused.
- What takes this person's own right away goes after the state, because they couldn't change the state any more otherwise.
- Emoji, width and header picture have a second property that ends in `-draft`, which the editor in the browser uses. When it is there it gets the same value, so that publishing in the browser doesn't bring the old one back.
- The first publish leaves the status of a draft behind, so publishing sends it again. The publish remembers it, and goes on without it when Confluence refuses.
- An owner goes with the text that the page has. Comments that came in between get their place back, as after a publish, also when the answer got lost.
- A task is found by its `localId`, and isn't sent when it is ticked on the site already. One that isn't on the page any more is refused with `NoTask`.
- Watching a label that nothing has is refused with `NoLabel`. Each label has its own place in the queue, so that one doesn't hold up another.
- A star or like on a page that was never published is refused by Confluence. The screens leave those out for drafts.
- While the copy doesn't know yet what is around a page, a change of it goes out and its `Undo` is empty. Turning it back would take away what Confluence had.
- Search is behind, so for a minute what Confluence said about the page itself counts, also for its restrictions.

**Left out:** holding a label or a status that waited behind a restriction which was taken back, because those are short names and not the words of the page; watching the pages below, only new blog posts, and another emoji than a like (no API). Tried on the test site: everything except restrictions, classification, another owner and other watchers, which need a paid plan or a second person. Those are tested against the fake.

| Test | Asserts |
|---|---|
| `label_on_both_sides` | mine and theirs are both there |
| `tick_during_a_draft` | publishing afterwards leaves the task ticked |
| `like_twice_quickly` | one request with the last value |
| `status_during_a_draft` | publishing afterwards doesn't conflict with my own version |
| `restricted_before_public` | the order of requests, and with a refusal nothing is published |
| `not_lock_yourself_out` | taking yourself off the list asks first |
| `taken_off_meanwhile` | the dialog is open, a colleague removes Bob, I add Kim: Bob is still off |
| `watcher_added` | an administrator of the space adds and removes someone, and others don't see the button |
| `answer_lost` | per step: `arrived` says yes and no in the right cases |
| `undo_before_public` | undoing a refused restriction doesn't publish what waited for it |
| `status_of_a_new_page` | the status of a draft is there after its first publish |
| `restricting_and_a_lost_answer` | at each request: nobody else ever sees the secret text |
| `undo_of_what_was_not_known` | an emoji that the copy didn't know of isn't deleted by an undo |
| `undo_that_shows_it_to_more_people` | the same for a page that was restricted a bit already, and before anything went out |
| `undo_after_it_went_out` | the same when the restriction is on its way or arrived, and the text still waits |
| `undo_leaves_other_words_alone` | what was for everyone already still goes out |
| `undo_before_a_rename` | a new title doesn't go out either |
| `another_owner_and_a_comment` | a comment made meanwhile keeps its place when the answer gets lost |
| `emoji_of_a_draft_and_a_lost_request` | both properties are there in the end |
| `around_a_new_page` | labels, status and restriction chosen before the page was made arrive before its text, and an old undo still works |
| `undo_before_it_is_made` | the page is only a draft again |
| `files_behind_a_restriction` | no file or picture goes out either |
| `free_plan` | 404 "must have permissions" is a refusal with words, not "gone" |

### Task 2: Changes in the tree (C27)

**Files:** Create `crates/core/src/wiki/edits/{move_content,copy,trash,archive,folders,long_task,audience}.rs`, `crates/core/src/wiki/calls/tree.rs` and `crates/core/src/wiki/store/tree_edits.rs` (the tree with what waits, and where trashed content was).

**Public,** on `Store`: `move_to(ids, Target { space, parent, before }, agreed, now)`, `copy(id, to, CopyWith { children, files, labels, restrictions, title }, agreed, now)`, `trash(ids, agreed, now)`, `restore(id, agreed, now)` (also "Undo" of the trash), `delete_for_good(ids, now)`, `delete_draft(id, now)`, `archive(ids, agreed, now)`, `make_folder(space, parent, title, now)`, `make_link(space, parent, title, url, now)`, `place_of(id)` (to undo a move, move it back there), `long_tasks()` with `LongTask { edit, content, what, done, of }`. `calls::tree::trash` lists the trash of a space.

**Asking who can see it:** `store.weigh(&TreeChange, now)` gives a `Weighing`, and on a background thread `weighing.audience(&ask)` tells what more people would see: `Audience { content, before, after }`, empty when that is nothing. `store.opened(&audience)` names the pages below it too. The answer is `Agreed::{NotAsked, Open(found), Keep(found)}` and goes along with the change. When it finds more right before sending, the edit gets the state `Asks`: `edit.asks()` has what it found, and `answer_audience(edit, agreed)` answers it.

**Behaviour**
- Moving uses `before`, `after` or `append`, and shows at once. Never into something below itself. To another space: the pages below go along, and a title that exists there is a refusal that names it.
- **Who can see it afterwards:** `audience(change) -> Audience { before, after }` works out from the restrictions of the content and its parents, people and groups, if more people can see something. It asks the site for them at that moment, **and again right before sending,** because a change can wait for hours: more people than were agreed to means asking again. Another space always counts as more people. Offline the change waits with "Checked when you are back". Moving out from below a restricted parent, trashing or deleting that parent or folder, archiving, restoring, and copying without restrictions all pass through it, also from C45. When more people can, it asks before sending and names the pages, with "Keep it restricted", which first gives them restrictions of their own. When Confluence refuses that, as it does on a free plan, the action doesn't go either. When a parent can't be read, it says that it doesn't know.
- **Lost answers:** each step here has its `arrived`. A folder by its title in the space, which is unique. A smart link by address, title and parent among those that weren't there before sending, read from `direct-children` of its parent, because CQL lags. A copy by its title below its new parent, compared with what was there before. A copy with children the same, and otherwise the running tasks from `~/longtask`. Moving, trashing and archiving by the state of the content.
- Several at once go one after the other in the order of the tree. One refusal doesn't stop the rest, and the result names what stayed.
- Copying one page: `copy`. With children: `pagehierarchy/copy` and its task. The id of a long task is stored before anything waits for it, so after a restart Jirst asks how it went. What was made comes in through sync.
- Trash: children move up at once in the tree, as Confluence does. "Undo" restores it and puts it back below its parent and beside its neighbours. That is two requests, because restoring always ends below the home page (measured). Under a restricted parent the page would be open in between, so there "Undo" says that and asks. The second request goes first after a restart. The children that moved up go back too.
- Restoring: below the home page, unless Jirst knows where it was. A title that exists is refused, see below.
- Deleting for good works only from the trash. It and deleting a draft can't be undone, and ask with the title. Emptying the whole trash asks with the number.
- Archiving at most 300 per request, with its task. Pages below go along when they are in the list, and otherwise move up. There is no way back in the API, so the question says that restoring is in the browser.
- Folders and smart links are made with a title and a parent. A smart link takes only `http` and `https`.

| Test | Asserts |
|---|---|
| `into_itself` | refused before it is sent |
| `both_move` | I move A below B while someone moves B below A: the truth of the site shows, no loop, and I hear it |
| `undo_trash_with_children` | everything where it was |
| `restart_during_a_task` | the copy isn't made twice |
| `three_hundred_and_one` | two requests |
| `lost_answer_per_step` | folder, smart link, copy, copy with children, archive: nothing is there twice |
| `restricted_to_a_group` | counts as restricted |
| `restricted_while_waiting` | asks again before sending |
| `restricting_refused` | nothing moves |
| `undo_trash_below_a_restricted_parent` | asks, and a stop between the requests goes on with the move |
| `restricted_parent` | a page without restrictions of its own below a restricted parent, for each of the actions: it asks, and "Keep it restricted" goes before the action |
| `title_exists_there` | names the page, nothing moved |

**Decided while building:**
- `Store::tree` has the moves, trash, archiving and restoring that wait. One that asks or was refused didn't happen, so it is where it was. A copy isn't in the tree until it is there.
- A text can wait behind a move into a restricted page, or to another space. When that move is dropped, the text becomes the draft again and a new title, file or comment stops, as with a restriction that is taken back. For a page below the one that moves this doesn't count, because each page has its own queue.
- Several go to the trash or the archive from the bottom of the tree to the top. The other way round, a page would be open for a moment between the trashing of its restricted parent and its own.
- **Who can see it** compares lists, not people. Whoever sees something is in the list of everything above it. Afterwards each old list has to have a new one that is as strict. A person next to a group counts as someone else, because Jirst doesn't look who is in a group. A list that can't be read is only as strict as itself. Confluence leaves out what this person can't see below something, so nobody hears of that.
- "Keep it restricted" gives it the people who are in all lists that count now, and yourself. A copy is made below the first one, where nobody else sees it, gets its restrictions, and then goes to its place and gets its title. The restrictions of the pages below go along then.
- Restoring something that another computer put in the trash always asks, because nobody knows who could see it. So does anything that Jirst put there more than ten minutes ago: someone can bring it back, put it elsewhere and throw it away again, and **Confluence shows nothing of that, not even in the version** (measured). Jirst also forgets where it was as soon as it sees it in the tree. Within those ten minutes, and between two rounds of sync, it can't tell. After them "Keep it restricted" isn't possible any more, because nobody knows for whom. Someone who chose it before gets the question again.
- "Undo" of a restricted folder asks, because the new folder has no restrictions. "Keep it restricted" goes before anything is put back into it.
- "Undo" of several puts one that was in another back into that, in any order. One that came back keeps its row in `was_at` until everything above it is back too. What was below something only goes back when that is below its old parent again. Otherwise people could see it who couldn't before.
- What waits in the trash goes along when its old parent moves to another space (measured). Then "Undo" asks, because other people are there.
- A page that Confluence doesn't delete after all keeps its text as a draft, also what was on its way. So a draft with a conflict can only be deleted once that is solved.
- When Confluence forgot the task of a copy and the copy is nowhere, the edit is `Unsure`. A task that is found after a lost answer only counts when it made our copy.
- What goes into a new folder waits while that folder has a question or was refused.
- **Confluence can't bring back a folder or smart link** (measured). "Undo" makes a new one in the same place and puts back what was in it. A whiteboard or database only comes back in the browser.
- **Confluence can't restore a page under another title** (measured). A title that exists is refused with `TitleTaken`. Offer a copy from the trash with another title, which has none of its versions and comments, or renaming the other page.
- Archiving is one edit, also for more than 300 pages. When Confluence refuses a request, it looks for the page that can't go by halves. The edit stays with those, see `WikiEdit::stayed`. After three single refusals and nothing archived, all of them stay.
- **The request to archive has no note, and no request copies comments** (documentation). Blog posts can't be copied (measured).
- A change that is halfway goes before all others, also after a restart.
- Something with an edit that needs an answer can't go to the trash until that is answered. It would wait behind it and look as if it is gone.
- New folders have a temporary id, like a new page of C58. What is moved into them waits.
- Only the fake shows restricting and archiving, because the test site has a free plan.

### Task 3: Editing a page (C28)

**Files:** Create `crates/core/src/wiki/editing.rs`, `crates/core/src/editor/take.rs`, `crates/app/src/wiki/{edit,edit_bar,ask}.rs` and `crates/app/src/editor/place.rs`. Modify `crates/app/src/editor.rs`, `crates/app/src/editor/{blocks,insert,look,toolbar}.rs`, `crates/app/src/wiki/{page,copy}.rs`.

**Public:** `EditPage`, `edit::BAR`, `editor::TOOLBAR` and `insert::SOURCES`, lists with one line per feature. The toolbar of descriptions is there at first; task 15 completes it.

**Behaviour**
- `E` and "Edit" open the editor on the place where you read. The title is a field above it.
- **The draft** is stored one second after typing, at once on leaving, and when the window loses focus. After a crash the page says "You have unpublished changes from 14:20".
- **Publish** (Ctrl+Enter), "Publish with a comment" (Ctrl+Shift+Enter), "Close" (the draft stays), "Discard changes" (the draft and the editor's layer) with an undo of ten seconds and a question when there is more than a minute of work in it.
- While the editor itself is in conflict, "Publish" asks to solve that first. It never sends the older draft instead.
- **Before it is published** the questions of C15 are asked here: the changes that someone has in the browser, with a comparison of the two. "See what changed" shows it in the text (C33), and per place someone chooses when both changed the same.
- When a new version comes in while you edit: a line "Kim published this 2 minutes ago", with "See what changed". What can be merged is already in the editor. When we both changed the same place, the line says that, with "Solve", and until then the editor keeps its own text and you can type on.
- **The editor is the top layer of C07.** It keeps the text that it last stored or took as its `on`. A change below merges into it at once, with the letters that aren't stored yet, and then it stores. It keeps the cursor on its words, and undo starts again when that changed anything in the text, also a comment mark. A line says so.
- "Preview" shows the page as readers will see it, with its macros.
- The editor draws layouts, macros and cards, and shows them with what the reading view has.
- A page above 2 MB, one that Confluence doesn't give as ADF, or one that this person may only read doesn't open for editing and says why.
- Deleting words with a comment on them says "The comment of Kim loses its place", with undo.

**Decided while building**
- `Writing` in the core is the open editor of one page. It gives back what came in as an offer, and the screen says when the editor has it. So letters typed in between are never counted as written on a text that they weren't written on.
- Everything goes to the copy in the background, with a number. An older text that arrives late is skipped. Closing the window stores at once, on the main thread.
- "Publish" closes the editor, as in Confluence. "Publish and keep editing" is in the menu beside it. Someone who typed on meanwhile stays in the editor too.
- A page has one editor. Opening it in the side panel closes the one on the main screen, which stores first.
- Closing goes back to the block that was in view. At the top of the page it shows the very top, because the note about the draft is there.
- "Edit" on the card and in the menu of the tree opens the page first, and its editor when the copy has the text.
- "Solve" and the questions about the browser show both texts for each place, with "Keep yours", "Keep theirs", "Keep both" and "Edit". Both texts have what changed in them since the text that you both started from.
- "Discard" always asks for a draft from an earlier time, because Jirst doesn't know how much work is in that.
- A page that is deleted while someone edits it keeps its editor, with "Copy my text".
- An open editor says what its publish needs, such as "What you published didn't arrive: …", and has the remarks about it. With several publishes in a row, the first one that needs someone shows, because it keeps the others from going.
- What someone types while a conflict is solved goes on top of the answers. The core gives the solved text as an offer, like any other text that came in.
- A paragraph that one changed and the other wrote anew is one question with both texts, also when something new stands beside it.
- When the copy takes nothing, the editor says "Not stored" and tries again. Another view of the page doesn't take over the editor until it is stored, and an editor that was closed goes on trying. Until its letters are stored, nobody can open another editor of that page, and "Discard" throws them away too.
- "Back to draft" takes the later publishes of the page back too. They have the same text, so they would still publish it.
- Pictures and files can't be added yet: C32 and C38. Alignment and indentation of a paragraph don't show in the editor until C49 has buttons for them.

**Help** (`create-edit-and-publish-a-page`)
- Built: editing with `E`, storing by itself, "Close" keeps the draft, only you see it, unpublished changes with a mark on the page, "Update" (called "Publish", see the glossary), a comment for the version with Ctrl+Shift+Enter, "Preview", and throwing unpublished changes away, here with an undo.
- Other blocks: making content and its place (C29, C35), the list of drafts and a title for a new one (C29), who can see it (C34), find and replace (C49), "View changes" and versions (C33), templates (C43), "Convert to live doc" (C39).
- Left out: scheduled publishing, typing together with its avatars and invitations, and leaving watchers out (no API); making a blog post of a published page (the API ignores it); Rovo.

| Test | Asserts |
|---|---|
| `killed_while_typing` | stop the process: at most the last second is missing |
| `where_i_was` | Edit at block 200: block 200 is at the same height |
| `publish_then_type` | goes on without a jump |
| `theirs_comes_in` | the cursor stays in its word |
| `merge_undo_publish` | Kim's paragraph came in, I undo and publish: it is on the site |
| `comment_undo_publish` | I change a paragraph, Kim comments on it, I publish, undo and publish: the comment has its place |
| `publish_and_type_on` | in the same open editor, with a merge in between: nothing of Kim goes at the second publish |
| `sixteen_ms` | a letter in 30,000 characters with 20 tables. Measured in a release build: 10 ms, the slowest of 50 took 16 ms |
| `spoken` | a layout says "column 1 of 3" |
| `first_one_refused` | two publishes in a row, the first is refused: the page says so, and "Try again" is about that one |
| `publish_fails_while_editing` | the open editor says it, and "Back to draft" keeps the text |
| `back_to_draft_takes_both` | nothing goes out, and the draft has all of it |
| `another_list_is_one_question` | two unrelated lists are never merged line by line |
| `typed_while_solving` | letters typed before the answers are stored stay |
| `not_stored` | the copy is shut: nothing typed is lost, also when the editor closes |
| `written_anew_is_one_question` | "Keep yours" leaves the other text out |
| `no_title_far_below` | publishing without a title, 150 blocks down, goes to the title |
| `lines_leave_the_title_free` | in the side panel, without moving the text |

### Task 4: New pages and drafts (C29)

**Files:** Create `crates/core/src/wiki/edits/new_drafts.rs` and `crates/app/src/wiki/{create,drafts,first_publish}.rs`. Modify `crates/app/src/wiki/{edit,edit_bar,page,tree_view,home,entries,blog,ask}.rs`.

**Public:** `Store::{start_draft, draft_place, draft_becomes, leave_draft, throw_draft, bring_back, title_taken, why_not_there}`, `Space::may_make(kind)`, `Content::may_make_below()`, `Known::named`. In the app `Shell::create_content(what, below)`, and `create::What`, a list with one line per kind.

**Behaviour**
- "Create" on the Confluence side: page, live doc, blog post, folder, smart link, **with C44** a space, and in the browser database, whiteboard and slides. `C`, the `+` in the tree, the menu of a row, the palette and a link to a page that doesn't exist.
- A page starts at once as a draft below the open page or in the open space, "Untitled", with the cursor in the title. An empty draft that you leave goes away by itself.
- A new page can still become a live doc or blog post until it is published for the first time, because until then it is only here ("Publish as").
- First publishing asks where, who may see it, and for a comment. The place is filled in.
- A blog post has no place in the tree. A live doc is made in Confluence when it has a title. Without one it stays a draft here, and says so.
- **Drafts:** a list with title, place, changed and how many words, for new pages and unpublished changes. Open, publish, delete with undo.
- Without a title, or with one that exists: the field says so before you publish, from the copy.
- When the parent has gone meanwhile, the draft is below the overview and says so.

**Decided while building**
- A new page is a row in the copy with a temporary id and one draft, and no waiting change until someone publishes it. When Confluence made it, `WikiEvent::Made` gives the new id, and every screen, way back, side panel and row of the tree that holds the old one gets the new one. An open editor just goes on.
- "Leaving" is going to another screen, closing the side panel, or "Close". A page that waits on the Jira side or behind the side panel isn't left. Neither is one whose list of files is open. Only a draft without a title, a text and anything around or below it goes away by itself.
- A live doc has "Create live doc" where a page has "Publish…". It is also made when you leave it with a title. When you leave it, the editor ends before it is made or an empty draft goes, so no letter comes after that. With the button you just type on, and what you type then goes as in any live doc (C39). One that Confluence refused waits for you, and doesn't go again each time you leave it.
- The dialog of the first publish has "Publish as", the place, who can see it there, and a comment. The place opens a list in the dialog itself: the space, its pages, and with words also those of other spaces. Everything is filled in, so Enter publishes. A page can't go below one that isn't published yet, and the dialog says which.
- With an empty draft open, "Create" makes the next one beside it. Below it, the empty one could never go away.
- A title counts as taken whatever its capitals, by kind and space, as Confluence does it. Accents make another title. The editor looks 0.4 seconds after the last letter. For a page that Confluence has, "Publish" stops there. For a new one the dialog says it, because another space or kind can be the answer.
- "Delete draft" asks nothing and has an undo of ten seconds, also for one that waits to be published. The undo gives it back as a draft, with what the copy couldn't store before. "Publish…" in "Drafts" asks for a comment when Confluence has the page already. A draft that Confluence has too asks first, because nothing brings it back.
- Folders and smart links need a name first, so they have a small dialog. They wait in the queue like any other change, and their own screen has "Delete" until they are made.
- The API has no word for who may make a folder or a smart link in a space, so those are there when someone may make pages.
- Whiteboards, databases and slides open the space in the browser. Atlassian documents no address that opens their "Create".
- A link to a page that doesn't exist only offers to make it when the whole space is copied, or the page can still come.
- "Who can see it" in that dialog says who can see it in the place that is chosen, and "Change" opens the restrictions of C34. "Save" there puts them on the draft at once, so they stay after "Cancel". The queue sends them before the text (C15), and `bring_back` keeps them. When Confluence refuses them, the text stays here.
- A live doc is there for a moment with only its title before its restrictions arrive, because it can't be a draft in Confluence. It goes without the dialog, so its restrictions are in "More actions" of the editor.

**Help** (`create-and-edit-content`, `create-edit-and-publish-a-page`), read on 2026-12-27.

| In Confluence | Here |
|---|---|
| "Create" at the top right, with a list of what it makes | Built, at the same place, and with `C` |
| `+` next to the content in the sidebar, and next to a page | Built, and "Create below" in the menu of a row |
| Create below the page that you are on | Built |
| You need the permission to add content | Built, by what the space and the page allow |
| Drafts store by themselves, and "Close draft" | Built in C28, for new pages here |
| Find drafts in "Drafts" and in the tree where you started | Built |
| Only you see a draft | Built. It is on this computer until you publish |
| "Delete unpublished page", in the menu of the editor and of the tree | Built as "Delete draft", with an undo |
| A page without a title is "Untitled" | Built. Publishing asks for a title |
| "Publish…" asks for the location, the access and a comment | Built |
| Publish as a page or a blog post, and live docs | Built |
| Every space has a blog, also a personal one | Built |
| Live docs have no drafts, and everyone sees each change | Said in the dialog. Editing one is built in C39 |
| Whiteboards, databases and slides | In the browser |
| Smart links and folders | Built |
| Templates while you create | C43 |
| An emoji and a picture above the title | Built in C34, in "More actions" of the editor |
| Drag a page to its place | Built with C35 |
| Typing together, avatars and inviting | Left out, no API |
| Scheduling a publish | Left out, no API |
| Rovo | Left out |
| Turning a published page into a live doc or blog post | Left out, the API ignores it |

| Test | Asserts |
|---|---|
| `empty_draft_disappears` | after leaving or "Close", and "Back" doesn't go to it. One with a letter stays, also when nobody stored that yet |
| `title_taken` | below the title before publishing, in the dialog, and for a page that gets another title |
| `parent_in_the_trash` | the editor says it, the tree and the dialog have it below the overview |
| `offline_new_page_with_child` | both arrive in order, and the open editor goes on with the new id |
| `right_missing` | no "Create" and no `+`, and `C` says why |
| `two_drafts_untitled` | both in the tree and in "Drafts" |
| `keyboard` | from `C` to another place in the dialog and published |
| `deleted_and_back` | with the last letters, also from the list |
| `live_doc`, `refused_live_doc`, `typing_while_it_goes` | stays without a title and says so, is made with one, waits after a refusal, and loses no letter |
| `deleted_with_late_letters`, `publish_changes_from_the_list`, `places_while_it_syncs` | what the reviews found |
| `left_behind`, `why_it_cant_go_there`, `thrown_away_and_back` | the same rules in the core |

### Task 5: Comments without a screen (C30)

**Files:** Create `crates/core/src/wiki/comments.rs` with `comments/threads.rs`, and `crates/core/src/wiki/edits/comments.rs`.

**Public:** on `Store`: `threads(page, me)`, `add_comment(page, doc, on)`, `reply`, `edit_comment`, `resolve(comment, bool)`, `may_delete_comment`, `delete_comment`, `put_below(edit)`. In `wiki::comments`: `letters(doc)`, `place(doc, mark) -> Place::{Here(range), Lost}`, `with_waiting(doc, threads)`. Ranges count `letters`.

**Behaviour**
- Footer and inline comments with their replies in one list per thread. `Stand` is one of: a footer comment, open, resolved, lost its place, or not known because the text with the mark isn't here yet.
- A new inline comment sends the words, how often they are in the text and which one it is, counted as Confluence does over the published version. How it counts is in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md), "Words of an inline comment". When the page changed meanwhile: count again. When the words are gone: a footer comment with the words as a quote, after asking.
- The mark comes back with the page. Until then the comment shows at its words, through `with_waiting`.
- An inline comment on words that are only in a draft waits until they are published.
- An edit sends version plus one. When someone changed the same comment, the edit is in conflict and has both texts: `theirs` and `doc` in its data. "Try again" sends mine, and `edit_comment` a third one.
- A lost answer is found by what is new: the ids of this account's comments in the same place are stored before sending, and afterwards a new one with the same parent and text is it, however long that takes.
- You can't delete your own comment when it has replies. An administrator of the space can delete any. `operations` of the space decides, and Jirst says so before it asks.
- Pictures in a comment go through "files, then text" of C58, on the files of the page.

**Decided while building:**
- Comments go beside the queue of their page. A publish in conflict doesn't hold up a comment, and a refused comment doesn't hold up a publish. A comment does wait for every earlier change of the page that can decide who reads it. `Step::holds_comments` says which ones can't, and a new kind of step holds comments until it says otherwise.
- A comment also waits for its pictures, for the comment that it answers or changes, and for the first publish of its page.
- Words are found back by up to 200 letters on both sides, of which 20 have to be the same. When another place looked like it, all of them have to be. In doubt it asks.
- A comment that waits is changed in place. Resolving and reopening before it goes cancel each other out.
- When someone answers a comment that is about to be deleted, it stays and says so. "Try again" then deletes it for an administrator.
- A half-written answer to a comment that waits follows to its real id, when its `place` has the id of that comment between spaces, such as `answer 123`. Saving under the temporary id works too.
- A new comment remembers that a request for it can have arrived, also after it was refused for another reason, such as a page in the trash. Until that is settled, another text is an edit behind it, and deleting it finds it first. "Cancel" (`drop_edit`) only takes it away here. So a screen offers `delete_comment` for a new comment too.
- When it surely isn't there, what the person did with it since then goes into the comment itself, and one that they deleted never goes out.
- Deleting waits for a change that is on its way and for an earlier reply of this person, and not for one that someone has to look at. A new comment that is refused after this person deleted it goes away with the deletion.
- A second change of a text takes the place of a first one that was refused or in conflict, and starts from what that one started from.
- A deletion or resolving doesn't wait for a restriction, because nobody reads more after those.
- A comment, a changed one or its picture that waited behind a restriction stops with `NotRestricted` when that is taken back or loosened, or when a move that hides the page is dropped, like a title or a file. "Try again" on the comment sends its pictures too.
- What waits about the comments of a page goes away when the page is deleted for good.
- A deleted inline comment leaves its mark in the text, so only colour the marks of threads that are open.

**Tried on the test site:** everything about counting, resolving, editing and deleting. One account can't show what someone without administration gets, so those rights are tested against the fake Confluence.

| Test | Asserts |
|---|---|
| `third_of_five` | the same words five times: the third gets the comment |
| `words_changed` | asks again, never on another place |
| `alike_places` | rows of a table that say the same, and one of them goes: asks |
| `page_changes_just_then` | someone publishes between looking and sending: counted again |
| `lost_answer` | one comment, also next to older ones with the same text |
| `two_lost_answers` | two of the same text: each finds its own |
| `resolved_by_someone` | shows without a new version of the page |
| `lost_place` | the thread is lost, with its words |
| `after_a_restriction` | nothing goes before the page is closed, and nothing after "Undo" or "Cancel" of that until "Try again" |
| `picture_after_a_restriction` | its picture stops and goes along with it |
| `after_a_refused_star` | a comment doesn't wait for what can't decide who reads it |
| `beside_the_page` | a refused publish and a refused comment don't hold up each other |
| `deletes_one_with_replies` | refused, allowed for an administrator, and someone answers just before |
| `changed_while_it_goes` | the text that someone types while the old one goes out isn't lost |
| `lost_answer_and_the_trash` | trying again, changing and deleting: one comment or none |
| `deletes_after_a_stopped_change` | the deletion goes, whatever became of what was before it |
| `deleted_on_its_way_and_not_there` | a comment that was deleted is never posted |
| `changed_on_its_way_and_refused` | the last text counts, in one request |
| `deletes_after_an_own_reply` | the reply stays, whatever happened to its answer |
| `damaged_page` | a damaged page holds up only its own comments |
| `picture_first` | the file goes before the comment, and a refused one becomes its name |

### Task 6: Comments on screen (C31)

**Files:** Create `crates/app/src/wiki/{comments,inline}.rs`.

**Behaviour**
- Footer comments below the page with the components of Jira's comments: write, reply, edit, delete, like, copy a link, and Ctrl+Enter.
- Inline comments: select words, then "Comment" or Ctrl+Alt+C. The thread shows on the right next to its words, or in a panel when it is narrow. Next and previous with keys. A colour on the words, darker for the one that is open.
- The panel has all threads in the order of the page or by date, with filters open, resolved and unread, and a switch that hides the colours.
- "Resolve" and "Reopen". A resolved thread leaves the page and stays in the panel.
- **Like** on pages and comments with the names of who did. People who chose another emoji are counted where Confluence counts them.
- What you type in a comment is kept until it is sent, per thread.
- "Watch this page" is ticked for a first comment.
- The word "Author" behind the name on a blog post.

**Decided while building:**
- The field for a new comment stands above the footer comments, which are newest first. Twenty threads show, with "Show 20 older comments" below them.
- "New" needs an earlier visit. On a first visit nothing is new. What someone wrote themselves never is.
- A comment has no files or pictures of its own yet. Existing ones show.
- A comment can only go on a page that is published and not archived or in the trash.
- The number of likes is what Confluence counts. The names come when someone presses the number, because one request per comment would be too much for every visit.
- Words are counted as Confluence counts them, from what is drawn. When that count differs from the text itself, Jirst refuses and sends people to the browser, because a comment on the wrong words is worse than none.
- One unfinished comment on words per page. Selecting other words goes back to the first one and says so.
- When the words of an unfinished comment go away, "Put it below the page" makes it a footer comment with those words as a quote. When the comment that someone answers is deleted, their text stays with "Copy text".
- The open thread stands beside its words from 1,090 pixels of page. With less, it is in the panel over the text, like the details. There is one panel at a time.
- "Resolve" can be taken back for ten seconds.
- What someone writes is kept in one place for the whole app (`wiki/halves.rs`), so a page that is open twice has one text. The comment and the end of its half-written text are one change of the copy. What someone types while a comment goes out stays, and says so, also when Jirst closes meanwhile. A page or comment that gets its real id keeps its one text.
- The text of a page comes before its comments. Until those were read once, the page and the panel say that they aren't here, and "Watch this page" isn't offered. `Store::knows_comments` tells it.
- In a window without room beside the text, a comment about the whole page closes the panel, because the panel would lie over it.
- With the colours off, only the open comment has its colour. The order and this switch are kept for all pages.

**Help** (`comment-on-pages-and-blog-posts`, `add-a-reaction-to-any-content`, `disable-reactions`, `collaborate-on-content`). Left out:
- Other emoji, and turning reactions off for a site or space: no request gives or sets them.
- Comments on whiteboards, which have no text here, and new ones on a picture or video, because the API asks for selected words.
- New comments while editing. The marks stay in the text, and publishing says which comments lose their place.
- Changing the comment of someone else as an administrator. With one account it can't be tried here.
- Turning commenting off, which is a setting of the space in Confluence. Jirst follows it.
- Selecting words with only the keyboard. The page has no caret, so a comment on words needs the mouse, and one about the whole page doesn't. Open for the final check (C59).
- Summaries, and comments of agents while they write.
- Messages about new comments come from Confluence itself, and in Jirst with the notifications.

Tests: `overlapping`, `select_while_sync_comes`, `narrow`, `hundred_threads`, `unread_since_my_visit`, `half_written` (survives a restart), `open_twice`, `typed_while_it_goes`, `closes_while_it_goes`, `real_ids_of_half_written`, `not_here_yet`, `refused`, `no_right_to_comment`, `focus_after_resolve`, `spoken`.

### Task 7: Files of a page (C32)

**Files:** `crates/app/src/wiki/{page_files,file_forms}.rs` (the list; names, properties, moving and deleting), `crates/app/src/panel/saving_all.rs` ("Save all", also for a work item), `crates/core/src/wiki/edits/{files,page_files}.rs` (sending; the edits and the rows of the list), `crates/core/src/wiki/calls/files.rs`.

**Behaviour**
- A list as a page and, **with C25**, in the details: name, size, who, when, labels, comment, version. Sort, filter, a picture of each.
- Add by dragging on the page, with a button or by pasting. A file with a name that exists: a new version, or another name.
- Older versions to look at and save. Rename, comment, labels, move to another page, delete to the trash.
- "Save all" makes a folder with files. The size limit of the site is named when Confluence refuses a file.
- A file that is used in the text says so before it is deleted.
- All files of a space, with a filter on kind and label.
- Sending goes on in the background with its progress, and after a restart starts again with the file from its place on the computer. When that is gone, it says so.

**Help** (`upload-a-file`, `upload-and-manage-files`, `manage-uploaded-files`, `configure-attachment-size`)

| Says | Here |
|---|---|
| Drag files on a page, choose them with a button, paste them | Built, on the page, in its details and in the list |
| Name, size, who, when, labels, comment and version, sorted | Built |
| All files of a space, by kind and label | Built |
| A file with the same name becomes a new version. Older ones stay | Built, and Jirst asks first. Older versions open and save |
| Rename, comment, labels, move to another page | Built |
| Delete to the trash | Built. Putting a file back is for Confluence: the API refuses it |
| Download all | Built, as a folder with files and not as a zip |
| The limit is 100 MB, and an administrator can lower it | Built: Confluence names no limit, so Jirst says what it knows |
| Delete one version | Left out, for administrators only |
| Change the kind of a file (MIME type) | Left out: the kind comes with the file, and a wrong one breaks its preview |
| Folders | Left out: C35 has them |
| A comment while adding a file | Left out: write it in "Properties" once Confluence has the file |

**Decided**
- A file goes on a thread of its own, one at a time, and every other edit goes on meanwhile. The thread tells the sync thread when it is done. After a restart, the files of the page are stored first, and a file that has arrived already isn't sent again.
- Confluence takes two files with one name without an error, also when renaming and moving. So Jirst checks the name itself, also against what still waits.
- A name that an upload can't carry goes with a safe name first, and gets its own name with a second edit.
- **Renaming a file breaks its picture in the text** (measured), so "Properties" warns when the text uses it. Moving doesn't break it.
- "Too large" is a 413, or an error on a file above 100 MB while the connection works: Confluence gives a bare 500 after the whole upload.
- The labels come from a search, which can be half a minute behind. So for three minutes after a change from here, search doesn't count for that file. A file whose labels never came says so in "Properties".
- What was refused doesn't go out with a later change of the same file. It stays until someone answers, or chooses that same field again.
- A file that someone else deleted keeps its row while something about it hasn't gone out, with "Add as a new file" for a new version and "Discard".
- A change that stops is said once in a message, wherever this person is, also after a restart. A file that is added on the page itself gets a message too.
- A file waits for an earlier change of its page that can decide who sees it. When that one stopped, the row says what it waits for.
- Whether a file is used, is looked up in the text of its own page only.
- The comment belongs to a version, as in Confluence. A new version starts without one, and the older versions show theirs.
- Tried on the test site: properties, moving, deleting and older versions in the Windows app. Adding files (a new version, a name with signs that can't go in a request, and 8 MB with progress) went through the same sync code from a test, because the driver can't drop files or answer the file dialog.

Tests: `same_name`, `restart_while_sending` (not twice), `hundred_files`, `file_changed_on_disk`, `deleted_but_used`, `name_with_strange_letters`, `too_large`.

### Task 8: Versions (C33)

**Files:** Create `crates/app/src/wiki/{versions,comparison}.rs`, `crates/core/src/wiki/edits/versions.rs`.

**Behaviour**
- A list with number, who, when and comment. Open an old one, with the bar "You are looking at version 3".
- Compare any two, and your draft with what is published: the page with what was added and removed in it, unchanged parts folded, next and previous change by key, and a layout next to each other when there is room.
- "Restore this version" makes a new one, with the comment filled in. The version that was current is stored before sending. After a lost answer, a newer one by this account with the restored text is it, and it is never sent again when someone else published meanwhile. "Delete this version" asks, because it can't be undone, and the numbers move. The step stores `createdAt` and the author, looks up the number just before sending, and doesn't send when that version is gone. So a lost answer never deletes the next one.
- Who wrote which part: from the versions of the last 28 days, on hovering a change.
- The same comparison shows a conflict from C15: per place "Mine", "Theirs", "Both", or edit it. "Publish" is there when each place has an answer.
- Texts of old versions are kept for the session only.

**Decided while building**
- "Version history" is a button above the page, a command in the palette, and a button below "Versions" in the details. In the side panel there is no room for the button. Drafts that nobody published have no history.
- The list takes the place of the page and has the text beside it, or one of the two below 680 pixels. "Text" shows a version as a page, and "Changes" compares it with the one before it. "Compare with" on another row, or Shift+Enter, compares those two. The older one always comes first.
- Everything goes by the moment that a version was made, because numbers move. So when an older one is deleted, the open comparison stays and only its names change. When someone else deletes an old version, Jirst notices it with the next look at the page.
- Restoring checks three things just before it sends. Did someone else publish after the newest version in the list, when this person pressed "Restore this version"? Then it stops, and "Try again" goes over that. Is the old version gone? Does another page have the old title by now? Confluence doesn't check the title and would give two pages the same one (measured).
- Restoring a text that is the same as the current one sends nothing. Confluence would make a version of it each time (measured).
- A draft stays when a version is restored, on top of the restored text.
- When the lost answer of a restore turns out to have arrived, it counts as done, also when someone published after it.
- **Between looking up the number and deleting, someone else can delete an older version.** Then the number is that of another version. The API has nothing else to name a version by, so this can't be closed. It takes two people who delete within a fraction of a second.
- The comparison goes block by block, and by word in a block. A block that moved is removed at the one place and added at the other. Macros are only a box with their name there, because a macro shows what it finds now and not what it showed then.
- Something other than words, such as the level of a heading or the settings of a macro, is a line below the block that says what changed. It doesn't say from what to what.
- Three signs besides colour: a plus, minus or pencil in front, a line below or through the words, and the words for a screen reader.
- Who made a change comes from comparing each version of the last 28 days with the next, at most 200. When a change can also be from before that, nobody is named. It shows on hovering and beside the count while going from change to change.
- A list has at most the last 1,000 versions, and says so.
- An own text for a place inside a table cell or a list only takes paragraphs. For a whole row or cell "Edit" isn't offered.
- The questions stay open until the copy has the answers. When someone published again meanwhile, the new questions come in the same dialog. An own text goes to the question about the same words, and without one it can be copied. "Copy their text" leaves the questions open too.

**Help** (`create-edit-and-publish-a-page`, `use-confluence-for-technical-documentation`). Read as summaries on 2026-12-27.

| In Confluence | Here |
|---|---|
| Version history with number, date, who and comment | Built |
| Opening an older version, and the address of one | Built. A link with a version opens it here |
| Comparing two versions, with what is added and removed | Built, in one text or next to each other |
| Large parts without changes are hidden | Built, with "Show 12 unchanged parts" |
| Arrows from change to change, and who made each | Built, with `N` and `P` |
| Who changed it on hovering, for 28 days | Built |
| Restoring, with a comment that can be changed | Built. The history stays whole |
| Deleting a version, for good and with new numbers | Built. The current one can't go |
| "View changes" of a draft | Built in the editor, and as the first row of the history |
| An agent as "[Agent] with [person]" | Left out: the API only gives the account |
| Restoring from the trash | C35 |

Tests: `restore_while_someone_publishes`, `restore_lost_answer`, `delete_renumbers` (the open comparison follows), `delete_version_lost_answer`, `delete_version_after_renumbering`, `only_a_setting_changed`, `draft_against_published`, `conflict_choices`, `five_hundred_versions`, `spoken` (added, removed), and colour is never the only sign.

### Task 9: Actions of a page (C34)

**Files:** Create `crates/app/src/wiki/{actions,status,page_labels,owner,watching,restrict,share,title_look,pick}.rs`. Modify `crates/core/src/wiki/edits/{files,around,watch}.rs`.

**Public:** `actions::ACTIONS` is the one list for the menu of a page, the menu of a row in the tree and the palette. `Shell::change_content` changes something around content, says it with "Undo" and sends it. `pick::open` is a dialog with a list to search and choose from. `Store::set_new_cover` puts a file on a page and makes it the header picture.

**Behaviour**
- In the header, the menu "More actions" and the details: page status with the suggested ones and your own (20 letters, five colours), labels with suggestions, star, watch (this page, the space), owner, classification.
- **Restrictions:** the lock shows open, limited here, or limited by a parent, and which one. Everyone may edit, may only look, or only these people, with people and groups. It warns that someone on the list can't see a parent, and has a way to the list of that parent.
- **Share:** "Copy link", "Copy link to this heading", and "Share by email", which opens your own mail program with title and link. No text of the page goes along.
- **Title:** emoji, header picture (from this computer, moved up and down) and width.
- **Watchers:** the list with who watches, and for administrators of the space adding and removing people.
- Everything that isn't allowed is grey with the reason.
- The card of a row in the tree has the star.
- What Confluence refuses, or doesn't answer about, is a line above the page with the reason, "Try again" and "Undo", also above the editor. A message says it once, with "Open" when that page isn't on the screen. After a restart it says once more what still waits for an answer.

**Decided**
- The palette leaves out what isn't allowed, because it has no grey rows. The menu has the reason. With a page at the side, it is about the one that had the keyboard.
- The lock is never grey, except for a smart link: who can only look at a page can see its list, without the controls.
- A header picture always goes behind its file, also after "Undo". Its file stays here for a while when nobody wants it any more, so "Undo" can bring it back.
- The details lay the classification that waits over what Confluence said, and ask again once it is gone from the queue.
- The preview of a header picture has one shape. A page at full width or in a narrow window can show a little more or less of it.
- While the restrictions are being stored, nothing in that dialog changes and it can't be closed. So the answer, such as that you lock yourself out, is always seen.
- An editor shows no emoji, status or header picture. The menu there does change them, and the message says so.
- `W` opens the dialog of watching, as in Confluence. The other shortcuts are for C61.
- A header picture shows before Confluence has it. Its file goes first, and the picture gets its real id when that arrived. Taking either back takes both.
- An address of another site as header picture isn't fetched: that would tell that site who reads the page. A line says so.
- Changing the owner asks first, because Confluence doesn't let you take it back. So it has no "Undo".
- Who closes a page is put on its list. Taking your own right to edit away asks first.
- Whether someone is in a group isn't known, so the warning about a parent says "Unless they are in one of the groups there."
- Another status or owner makes a version in Confluence. When title and text are the same, nobody is told that the page changed.
- Tried with the fake only: restrictions, classification and watchers of others. The test site has a free plan and one person.

**Help** (read sentence by sentence on 2026-12-27)

| Page | Built | Left out, and why |
|---|---|---|
| `add-a-status-to-your-page-or-blog` | Suggested, own and new ones in five colours, at most 20 letters, also on a draft, changing and removing | Turning statuses off and choosing what a space suggests: C44. The status of a version in its history: C33 |
| `use-labels-to-organize-your-content` | Adding and removing while reading and editing, suggestions of the space and the site, hyphens and small letters, several after each other | Labels of files: C32. Labels of templates: C43. Browsing labels is built in C17, the macros in C19 and C20 |
| `watch-pages-spaces-and-blogs` | Watching a page, blog post, whiteboard, slides or a whole space, and stopping | Only new blog posts, the pages below, the whole site, following people, autowatch, the daily email and the list of all that you watch: no API |
| `manage-watchers` | Both lists, adding by name, removing, only for administrators | Nothing |
| `add-or-remove-page-restrictions`, `troubleshoot-access-problems-to-content`, `manage-permissions-on-the-page-level` | The three states, people and groups who may see or edit, what a parent limits and the way there, the warning about a parent | Requests for access, the admin key and "inspect permissions": no API. Warning about rights of the space: who is in a group isn't known. Teams: Confluence can't either. Rights of the space: C44 |
| `transfer-ownership-of-your-content-item`, `transfer-content-item-ownership-from-one-user-to-another` | Finding someone by name or email, the question, no change for an overview or blog post, from the menu and the details | Pressing the owner below the title: it is in the details and the menu. Whiteboards, databases and smart links: no API |
| `classify-a-page-or-blogpost` | Choosing a level with its description, changing it, the level of the space | A badge below the title: the level is only asked when the details open |
| `share-confluence-content` | Copying the link, the mail program with the link | Sharing with a message, notifying people, Slack, inviting people, access links and public links: no API |
| `make-your-page-and-its-title-more-memorable` | Adding, changing and removing an emoji and a header picture, moving it, "Apply" and "Cancel", the advice of 1,100 pixels, also while reading | Unsplash and emoji of the site itself: no API |

Tests: `status_in_another_language`, `labels`, `restricted_parent`, `locks_you_out`, `mail_program_gets_no_text`, `link_to_this_heading`, `watch_and_below`, `cover_upload_fails`, `emoji_in_the_tree`, `wide`, `owner`, `classification`, `not_allowed`, `keyboard`, `from_the_tree`, `version_without_new_words`, `classification_in_the_details`, `refused_behind_your_back`, `labels_keep_their_place`, `palette_of_the_page_at_the_side`, `restricting_slowly`, all in `crates/app/src/wiki/action_tests.rs`. For the first publish: `restricted_from_the_start` and `limited_by_its_new_place` in `create_tests.rs`. In the core: `watcher_of_a_space`, `new_header_picture`, `header_picture_and_undo`, `header_picture_after_a_refused_one`, `header_picture_that_is_gone`, `header_picture_taken_back`, `chosen_people_before_its_text`.

### Task 10: Order in the tree (C35)

**Files:** Create `crates/app/src/wiki/{tree_drag,move_dialog,tree_menu,trash}.rs`.

**Behaviour**
- Drag a row before, after or into another. A line or a frame shows which, and a closed row opens after half a second. With the keyboard: Alt+Up, Down, Left and Right, or "Move…".
- The dialog: a space, then the tree or a search for a parent, with the place among its children.
- Copy, with children: a name for the copies, files, labels, restrictions. Copying to another space.
- Rename in the row (F2). For a folder, whiteboard, database and smart link it opens the browser.
- `+` makes something below the row. Built with C29.
- Content next to the overview is hidden in Confluence. It is under "Other content", and moving a page there is "Hide from the tree". Pages that nothing links to are a filter in C45.
- Trash with "Undo". The trash of a space: restore and delete for good. Archive (without a note, the API has none), and "Archived" as a list.
- A question says what happens to what is below, and how many pages that are. It also shows what `audience` of C27 found: which pages more people will see, and "Keep it restricted".
- A long task shows its progress in the list of waiting changes.

**Decided**
- Dragging and the keys move at once, with "Undo". Who can see it afterwards is looked up right before the move goes to Confluence. When more people would, it waits with a message that has "Answer…". The dialogs and questions look it up first.
- One place with a key is worked out when its turn comes. So pressing Alt+Down twice moves a row twice, also when the first is still being stored.
- Below the last row of a branch, the pointer says out of how much of that branch something goes. Dropping on "Overview" is the end of the top level, and dropping on "Other content" hides it.
- Several rows: Shift and a click, Ctrl+Shift and a click, or Shift+Up, Shift+Down and Ctrl+Space. Ctrl and Alt with a click already open something beside the screen. Only rows that show can be selected, so nobody deletes what they don't see.
- Dragging in another order or while searching carries the reason below the pointer instead of the title.
- A page that nobody published has no place among the others yet. It can go into something, and nothing that Confluence has can go into it.
- One row without anything below it is deleted without a question, because "Undo" brings it back. A whiteboard or a database does ask, because only the browser restores those.
- The field for a copy starts with "Copy of". With children it has the words in front of each title, because that is all that Confluence takes.
- "Place among what is there" is only for moving. Confluence itself chooses where a copy comes: next to the original, or at the end somewhere else (tried on the test site).
- A new title shows in the tree at once, also while it waits to be sent.
- The trash isn't in the copy, so Jirst asks Confluence and lays what waits over the answer. Confluence lists only pages and blog posts there, and a line says so.
- An Enter within half a second after the warning about more people doesn't count, because it was meant for what was there before.
- "Undo" of several puts back what it can and says how many stay. An archived page has no "Undo" after deleting it, because Confluence brings it back in the tree, and the question says that.
- Several with a draft among them can't be deleted together, because a draft goes for good. Holding Delete deletes one row.
- Many that Confluence refused for the same reason are one line and one message.
- What Confluence refused in the trash is a line in the trash itself. On any other screen it is a message, and its "Open" goes to the trash.
- Of a page that has been in the trash for a while, Jirst doesn't know any more who could see it. Restoring then waits with "Answer…", as C27 decided: not knowing isn't the same as nobody.
- When another page has the title by now, Confluence can't restore under another one. "Make a copy with another title…" does the same with a new page.
- A title that can't be stays in its row with the reason after Enter. After a click elsewhere the old one is back and a message says why.
- The progress of a long task is below the tree, and in the list of waiting changes (C39).
- Restrictions and archiving were tried with a fake only, because the test site has a free plan.

**Help** (read sentence by sentence on 2026-12-27)

| Page | Built | Left out, and why |
|---|---|---|
| `move-copy-and-hide-pages` | Dragging, moving in and between spaces with the tree or a search, what is below it goes along, copying with files, labels, restrictions and children, hiding, finding what is hidden under "Other content" | A list of pages that nothing links to: C45. "Start over" in the dialog: nothing changes until "Move" |
| `take-quick-action-from-the-page-title` | Edit, rename, star, copy link, add to shortcuts, copy, move, archive and delete from the row, grey with the reason | Nothing |
| `delete-restore-or-purge-a-page` | Deleting, what moves up, restoring, deleting one or all for good, another title when it is taken | Incoming links in the question: they are in the details of the page. Deleting a version: C33. Restoring a folder, whiteboard or database after "Undo" is gone: Confluence doesn't list them |
| `archive-pages` | Archiving one or several pages with or without what is below them, who can see what stays, "Archived" as a list | A note, and changing it: no API. Rights to archive: C44. Archiving from a list of all content: C45 |
| `restore-archived-pages-to-the-page-tree` | Nothing | No API, so the question says that only the browser can do it |
| `use-folders-to-organize-your-work` | Deleting a folder, what is in it moves up, moving things into it. Making one: C29 | Turning folders off for a space: C44 |
| `bring-all-your-work-into-confluence` | Moving, copying and deleting a smart link in the tree. Making one: C29 | Another title or address: no API, so "Rename in browser" |

Tests: `drop_is_what_the_line_showed`, `opens_under_the_pointer`, `sync_during_a_drag`, `drag_ten_selected`, `into_itself`, `undo_where_it_was`, `sorted_by_title` (dragging is off and says why), `with_keys`, `focus_after_delete`, `renames_in_the_row`, `refused_is_back`, `hides`, `beside_the_overview`, `more_people_would_see_it`, `offline`, `copies`, `archives`, `a_new_draft`, `trash_of_a_space`, `menu_of_several`, `spoken`, `enter_before_the_warning`, `answers_afterwards`, `many_refused_at_once`, `deleted_again_by_someone_else`, `deletes_what_is_archived`, `holding_delete`, `undo_of_several`, `undo_of_several_deleted`, `typed_title_stays`, `a_folder`, `long_tasks`, all in `crates/app/src/wiki/order_tests.rs`. In the core: `trash_with_what_waits`, `moving_a_draft`, `new_title_in_the_tree`, `copy_of_an_empty_folder`, `first_title_that_is_taken`.

### Task 11: Putting macros in a page (C36)

**Files:** Create `crates/app/src/wiki/{macro_browser,macro_form}.rs`, `crates/core/src/wiki/macros/forms.rs`.

**Behaviour**
- `/` and the insert menu list the macros of `known()` that can still be inserted, with what they do. Then a form on the right that changes the macro while you look at it.
- Fields: text, number, switch, choice, page, space, label, person, date, query with conditions as in the help, columns. Required ones first, with the default of Confluence in grey.
- What the form writes is what Confluence writes for the same choices: this block records each macro from the browser and compares.
- An existing macro opens the same form. Parameters that the form doesn't know stay. For a macro of an app: its body can be edited, its settings in the browser.
- **With C55 and C56:** the forms of their macros, which are in `known()` once those land.
- Excerpt, content properties and expand go around what is selected, or make an empty one.
- Paste an address of YouTube or another known one: it becomes a widget macro after asking. The choice is remembered.
- Copy, delete, take out of its frame.

**Help** (`what-are-macros`, `insert-elements-into-a-page`, `insert-the-excerpt-macro`, `insert-the-page-properties-macro`, `create-a-custom-report`). Left out: making a synced block, cards and the roadmap planner.

**Built**
- "Insert a macro" is in `/`, in the insert menu and in the palette. `/` also finds each macro by its own name. The list has three headings: finding the way, content, and work items. A macro that can't stand where the caret is isn't in it.
- The form is beside the text from 720 pixels, and below it at half height in a narrower editor. Every choice and letter goes in the text at once, so closing, publishing or stopping Jirst loses nothing. The macro is drawn again 0.4 seconds after the last letter, and what is wrong is said then and stays out of the page. "Done" and Enter need the required fields. Cancel and Escape bring back what was there, and a new macro goes away with them. Typing on in the text closes the form and keeps the choices.
- Putting a macro in and setting it up is one step of undo. Cancel in a macro that was already there is a step too, so undo brings the choices back.
- Clicking on a macro, or Enter on it, shows its buttons: set up, three widths, take the text out, copy, delete. A double click opens the form. A macro with text has the same buttons in its title, and the caret in it or the pointer over it shows them.
- A choice that always has a value shows Confluence's default as chosen. Every other field shows it in grey.
- While someone edits, the macros in the text show what they do, from what is in the editor and not from what is published. Before, they were grey boxes.
- A query is written with the filters of search. One that those filters can't show is a text field with the CQL.
- "Filter by label" from before CQL has labels, spaces and types of its own. The form shows them as a query and only writes that query after a change. When CQL can't say the same, such as starred spaces, there is no form and "Set up in browser" is what is left.
- What nobody touched stays as it is in the page, also a 0 that Confluence stores for an empty number. One choice can take out another, such as "Show all levels" and a number of levels, and the field of that other one is empty then.
- What a macro shows in the editor is only to look at. Tab passes it, and a press selects the macro. Tab goes to the buttons of a macro and to the question about an address when those are open.
- The addresses of YouTube, Vimeo and Flickr ask the first time, on a line of their own. The answer counts per site. "Show in the page" on the link and "Show as a link" on the macro change it. Confluence draws the video. In Jirst it is the box of `widget`, until C55.
- `forms.json` has what Confluence's own editor wrote for 15 macros, recorded on 2026-12-27 in the space C36. `writes_what_confluence_writes` compares. `jirachart` isn't in there, because its dialog in the browser didn't take choices from a script. Published pages showed what it needs instead: Confluence draws nothing without `chartType` and the fields of that chart, so Jirst always writes those.
- Tried on the test site from the Windows app: a table of contents, a Jira chart, an excerpt and a video, published and read back with every setting.
- `include_yourself` is tested on the function in the core. The form of `include` and `excerpt-include` shows the warning (C50).
- `chart` isn't offered: Confluence hides it too, and C37 makes the charts of today.

| Help page | Left out |
|---|---|
| `what-are-macros` | The message about a macro of an app that an administrator blocked: the API doesn't say which ones are |
| `insert-elements-into-a-page` | Cards, the roadmap planner, synced blocks. Apps: "Set up in browser" |
| `insert-the-excerpt-macro` | `atlassian-macro-output-type`, which only exists in the storage format. |
| `insert-the-page-properties-macro` | Nothing: the report is C50 |
| `create-a-custom-report` | The button "Create from template". The report is C50, the other steps are the content properties and the labels |
| Widget | A YouTube address with a start time, SlideRocket, and Flickr pages other than a set or a tag stay links, as in the browser |

Tests: `every_known_macro` (form, write, read, the same), `unknown_parameter_stays`, `cancel_changes_nothing`, `include_yourself` (says so), `macro_in_a_macro` (not offered), `keyboard`, `narrow`.

### Task 12: Tables and charts in the editor (C37)

**Files:** Modify `crates/app/src/editor/table.rs`. Create `crates/app/src/editor/{table_menu,chart_form}.rs`, `crates/core/src/editor/charts.rs`.

**Behaviour**
- Choose the size when inserting. Handles for rows and columns: drag, insert, delete, copy, sort, numbered rows, first row and column as headings, colours, merge and split, equal widths, fixed or following widths, alignment and width of the whole table.
- Column widths by dragging, with the width in pixels, and with keys.
- Tab in the last cell makes a row. Pasting from Excel fills cells and adds what is missing.
- **Chart:** "Make a chart" below the table: kind, which column, which rows, title, names of the axes, adding up rows with the same name, lying or standing bars, smooth lines, points, legend with its place, colours, height, width. It changes along while you type in the table. Deleting the table asks about its charts.
- Also in Jira where Jira allows it: merged cells and colours yes, charts no.

**Help** (`simplify-data-with-tables`, `charts-and-connected-data`): every sentence.

Tests: `delete_a_column_through_merged_cells`, `paste_from_excel` (recorded), `sort_undo`, `chart_follows_its_table`, `copy_table_with_chart` (points to the copy), `hundred_columns`, `widths_come_back_the_same`, `keyboard`, `spoken`.

**Decided while building**
- Everything about a table is in one of three places. The handles are along the top and the left side of the table that the caret is in. The menu of the cell has the row, the column and the table. On a page there is also a bar below the table with "Table options", "Cell colour", "Make a chart" and "Delete table". The bar and the button of the cell hide while you type.
- A click on a handle selects its row or column and opens its menu, Shift+click adds the ones between, and dragging moves them. A dot between two handles inserts there. Rows and columns that a merged cell holds together can't be moved apart or sorted, and Jirst says so.
- Dragging a border changes the two columns next to it. Dragging the right border changes the table. It catches at the width of the text, wide and full width. Escape puts it back.
- Without a hand on the mouse: Shift+F10 opens the menu of the cell, also for the cells selected with Shift and the arrows. Ctrl+Alt with an arrow inserts, with Shift as well it moves, and "Column width…" and "Another width…" ask for pixels, from 48 to 1800.
- A new table is 3 by 3 with a header row (Shift+Alt+T). "Table of another size" shows squares up to 10 by 10.
- The columns look the same while reading and while editing, because both use the same calculation. In Jira all columns are as wide as each other, as Jira draws them there.
- A chart knows its table by the id in the mark `fragment`, and its columns by their number. So moving, inserting or deleting a column changes the settings of its charts in the same step, and one Ctrl+Z takes all of it back. A copy of a table with its chart gets a new id, and the copied chart draws the copy.
- A list or quote on several selected cells goes into each of them. A chart can stand in a cell of another table and still follows its own.
- Pasting cells keeps what they had, also a macro with text in it. What a cell can't have comes below the table, and so does a macro from one cell that is pasted in the middle of a text.
- Confluence saves an empty group of settings as `""`. That made Jirst say "Confluence changed something" after every new chart, so it never writes an empty group.

**Every sentence of the help**

| Help | Jirst |
|---|---|
| Insert from the toolbar, with `/table` or Shift+Alt+T, 3 by 3 with a header row, or choose the size | Built |
| Add, delete, copy and move rows and columns. Tab in the last cell adds a row | Built |
| Select several with Shift. Merge and split cells | Built |
| Header row, header column, numbered rows | Built |
| Sort by a column | Built, and it changes the order for everyone, as in the editor of Confluence. Sorting while reading was already there |
| Colour of cells | Built, with the 14 light colours of Confluence. Another colour that is there stays |
| Column widths by dragging, equal widths, fixed widths | Built |
| Width of the table with a handle at the right, with guides. Align left or in the middle | Built |
| The header row stays in view | Built while reading. Left out while editing: it would lie over the rows below it and take the clicks and arrow keys meant for them |
| A table on a page with full width starts at the left | Left out: the editor doesn't know the width of the page. "Align left" does it |
| Deleting a table offers to delete its charts | Built |
| Make a chart from a table, below it. Bars, lines and pie | Built |
| Names, numbers, adding up rows with the same name | Built |
| Height, width, lying bars, points, smooth lines, colours per series | Built. No choice of colours when a chart draws more than 12 columns: they repeat by then |
| Colours of the slices of a pie | Left out: what Confluence calls these settings isn't measured |
| Title and names of the axes. A pie has only a title | Built |
| Legend and its place | Built. A pie in Jirst always has its names next to it, and the form says so |
| The chart follows the table | Built, while you type |
| Deleting the chart keeps the table. Hide the table in an expand | Built |

Also left out:
- Choosing which rows a chart shows: Confluence always draws all of them and has no setting for it.
- Lying lines: Confluence offers them only for bars.
- Pasting text with tabs from a program that gives no table along: it stays text. Excel, Google Sheets and Word give one.
- Widths, alignment and charts in Jira: the editor of Jira has none of them. Merged cells and colours work there too. A table pasted from a page keeps its width and its mark there, because Jira saves both (tried on the test site).
- Scrolling sideways by itself while you drag a column. The keys move a column as far as needed.

### Task 13: Pictures, files and links in the editor (C38)

**Files:** Modify `crates/app/src/editor/{insert,popup}.rs`, `crates/app/src/new_files.rs`, `crates/app/src/wiki/{edit,media,page}.rs`. Create `crates/core/src/editor/{media,links}.rs`, `crates/core/src/wiki/edits/missing.rs`, `crates/app/src/editor/media.rs`, `crates/app/src/wiki/{choices,edit_media,edit_link,missing_page}.rs`.

**Behaviour**
- Drop, paste or choose pictures and files. They show at once from this computer, and go to Confluence with "Publish". A file already on the page can be used again.
- Width by dragging or in pixels, place and text around it, border, caption, alt text, link, replace. A file as a line or as a tile.
- **Link** (Ctrl+K): search content and headings, work items, files, people's pages, or an address. As words, link with title, card or embed. A pasted address becomes a link with its title, and Ctrl+Z makes it plain again. A choice per site is remembered.
- A name between `[` and `]` with nothing behind it makes a page that doesn't exist yet, in red. A click starts it. When it is published, the links in your own pages point to it after asking.
- A link inside the site keeps working after a rename, because it goes by id.
- An anchor where you choose.

**Decided while building**
- A new file is kept in the copy with a mark, as C28 does. The text has `jirst:<mark>` until Confluence has the file. The same file twice in one text has one mark.
- A picture stands below the block with the caret, so no word is cut in two. A picture without a known size becomes a tile.
- Pasting from another text gets the files first, and then pastes everything in one step, at the place where the caret was. If the text changed meanwhile, it goes where the caret is now. Publishing waits until it is there, and closing the editor says that it was lost. A file that doesn't come is there by its name, and a message says why.
- Pulling at a side of a picture gives whole pixels, because Confluence cuts off the rest. A width in the dialog goes from 24 to 1800.
- A caption has one or two lines of text. What isn't text in the field for it doesn't go into the caption.
- A picture can go from its own block into the line and back. It can't become a tile directly, because a tile has no size, caption or border.
- `[Title]` becomes a link with the next letter, and `[Title]()` at once. The address has the key of the space and the title, so Confluence finds the page once it is there.
- A page counts as missing only when everything of Confluence is copied. Until then its link looks like any other.
- When a page is made, a message offers to point the links in your own pages to its id. Drafts stay drafts, and the other pages are published. Jirst remembers the title of the link that a page was started from until it closes.
- A link to a heading that changed says that its part isn't on the page any more. Confluence doesn't change those links either.
- How links to a site show is remembered on this computer, when someone presses "Show as" in the dialog. Without that it is the title. A pasted address becomes a card or an embed only when it is alone in its paragraph.
- While a dialog about a place in the text is open, nothing of someone else comes into the text. It comes when the dialog closes.
- Only a picture can take the place of a picture.
- An email address shows as words too.
- An anchor is a macro, so C36 puts it in. Links to one are built here.
- The address of a video asks whether it shows in the page (C36), and doesn't get its title then.
- A link to a part of the page itself shows as words, because it has no title to get. A space in the name goes as `%20`: Confluence keeps only the `#` otherwise (measured).

**Help** (`work-with-images-videos-and-files`, `insert-and-manage-links-on-your-pages`, `insert-links-and-anchors`). Read as summaries on 2026-12-27.

| In Confluence | Here |
|---|---|
| Add pictures and files with the toolbar, `/`, dragging or pasting | Built. The button in the toolbar is for C49 |
| Choose one that the page has already | Built, "File of this page" |
| Handles at the sides, or a width in pixels | Built, and the height follows |
| A percentage becomes pixels | Built by C23, for old pages |
| Alignment, and text around it | Built |
| Caption, border with a size and colour | Built, with the three borders of Confluence |
| Alt text, and a link on the picture | Built |
| In the line or as a block, and a file in the line or as a tile | Built |
| Look at it large while editing, and download it | Built |
| Comment on a picture | Shown since C31, made in the browser |
| Films play on the page | Left out: they open in the player of the computer |
| Films of YouTube, Vimeo and Flickr | Built by C36, as a macro |
| A link with Ctrl+K, over words or without | Built |
| Search all content, or paste an address | Built, and also work items, files, people and headings |
| A pasted address gets its title, and Ctrl+Z makes it plain | Built |
| Pasting an address over words makes them a link | Built by C27 |
| Change the words, the look and the address of a link | Built |
| A look for each site | Built for the exact name of the site. Not with its subdomains, and not for one address |
| The look for new links in the settings of the account | Left out, no API |
| Links to headings and anchors, here and on another page | Built: `#words`, and `Title#words` for another page |
| A link to a comment | Built by C31: copy its link and paste it |
| `mailto:` | Built |
| A link to a file | Built, it goes to the newest version |
| A page that doesn't exist yet, in red | Built |
| The list "Undefined" in the settings of a space | Left out here, C45 has the pages that nothing links to |
| Signing in at other services for their previews | Left out |
| Rovo | Left out |

| Test | Asserts |
|---|---|
| `picture_then_publish_offline` | it shows at once and on the page after that, and its file goes before the text |
| `delete_and_undo_a_new_picture` | back with "Redo", and without it no file goes out |
| `same_picture_twice` | one file |
| `media_from_another_page` | the page gets a file of its own, because Confluence shows one only there |
| `media_from_another_page_offline` | the words come, with the name of the picture |
| `link_to_a_heading_that_changes` | goes there, and says so when it is gone |
| `javascript_address` | refused in the dialog of a link and in that of a picture |
| `twenty_pictures_at_once` | in order, in one step, with a file as a tile and a message about a folder |
| `pasted_address` | its title, plain after Ctrl+Z, and the look that someone chose for the site |
| `selected_words_stay` | also with the keyboard back in the text |
| `page_that_does_not_exist` | red, and only the links in my own pages go to it by id |
| `look_of_a_picture` | everything in the dialog is one step |
| `anchor`, `file_of_this_page_again` | a link finds the anchor, and nothing is sent twice |
| `spoken` | each field and button has a name |

### Task 14: Live docs, offline and conflicts on screen (C39)

**Files:** Create `crates/core/src/wiki/live.rs` and `crates/app/src/wiki/waiting.rs`. Modify `crates/app/src/edit/pending.rs`, which has the list, by one source, and `crates/app/src/wiki/{edit,edit_bar}.rs`.

**Behaviour**
- A live doc starts from the published text. In the browser that is about 30 seconds behind what someone types there, and Confluence merges what Jirst sends into it (measured). So Jirst never takes `get-draft` as the start of an edit, or words would come twice.
- A live doc opens for editing, as in Confluence, with "Only read" to switch (Ctrl+Shift+E). It has no "Publish". It is sent after 30 seconds without typing, when you leave it, and at the latest after 5 minutes of typing. "Saved", "Saving", "Waiting" are next to the title.
- Versions of others come in while you type: merged when it can, otherwise the block shows both.
- A change that Confluence refused says why. Until then the star of a space goes back without a word (C26).
- The list of waiting changes shows those of Confluence with their page: try again, look at it, take my text along, drop. The number in the status bar counts both sides.
- Offline: a line that says so, with the time of the copy. Everything that waits is counted. What can't be done offline is grey with the reason.
- A login that expired while a draft is open: sign in on top of it, and the text is still there.

**Decided while building**
- Each time the editor stores a live doc, its text is also a publish in the queue, with the moment on which it may go. A crash, closing Jirst and a day offline need nothing of their own then. Leaving, closing the window and Ctrl+Enter take that moment away.
- Another change of the same doc takes it away too, or a label would wait until you stop typing. Restrictions go before the text and its pictures, whatever these wait for: what you typed just before you chose who can see it was meant for those people.
- A live doc that Confluence refused keeps the newest text and isn't sent again while you type. "Try again" does that. After an error of Confluence, typing doesn't bring the next try closer.
- Without a title, or with one that is too long, nothing goes. "Not saved" stands beside the title.
- It opens with the keyboard on the page and not in the text. The arrows, Page Up, Page Down and space scroll, and other keys type nothing until you click in it or press `E`. Everyone sees what you type, so a stray key matters more than in a draft.
- It opens to read in the side panel, after a link to a comment, an old version or a file, when you can't change it, and when the page is already in another editor. "Only read" counts for that doc until Jirst closes. Comments, the outline and the details are there while you only read.
- Something you wrote can be here and not in the queue: from before a page became a live doc, after "Don't send", or because the page can be seen by more people than when you typed it. Then it opens to read with a line about that, and in an editor it says "Not sent", with "Send" and "Discard". Typing on, leaving and "Only read" don't send it. "Send", "Go on editing" in the line on the page and Ctrl+Enter do. The guard is in `Writing::save_live`.
- "Sam changed this" comes once. After you close it, later changes come in without a word.
- What two people changed in the same place is a line above the text. "Solve" shows both texts, as for a page.
- The list doesn't have what you type in a live doc while there is a connection, because that goes by itself within five minutes. Offline it counts.
- "Discard" in the list asks first when it takes away something you typed: a comment, the values of an entry, a title, or the name and description of a space. "Use theirs" does too, except for a title, because then you see both.
- The time in the offline line is that of the copy of Jira. Both are kept up to date together, and when only Confluence doesn't answer, its screens say that.
- The list draws at most 100 changes of Confluence, and says how many more there are.
- "Restrictions" and "Classification" start from what Confluence says now, so they are grey without a connection. The other actions wait in the queue.
- After signing in again, the page that you were writing is open in its editor.

**Help** (`create-and-collaborate-in-real-time-with-live-docs`, `configure-live-docs-in-confluence`, `edit-content-offline`), read on 2026-12-27.

| In Confluence | Here |
|---|---|
| Edit without publishing, and everyone sees it | Built, half a minute after you stop |
| Make one with "Create" or `+` | Built in C29 |
| It opens for editing | Built |
| Viewing mode, in the menu and with Ctrl+Shift+E, and `E` to edit | Built as "Only read" |
| An icon that says whether it is saved | Built as "Saved", "Saving", "Waiting" and "Not saved" |
| Toolbar, `/`, undo and redo | Built in C27 and C28 |
| Find and replace | C49 |
| Comments in the text and in a panel | Built, in "Only read" |
| Labels, status, owner, restrictions, sharing and copying the link | Built in C34 |
| Move and copy | Built in C35 |
| Version history, comparing and restoring | Built in C33 |
| Confluence closes a version 10 to 15 minutes after the last change | Confluence does that itself. Each time Jirst sends makes a version |
| Who contributed in the last 28 days | Left out, the API doesn't say who typed what |
| See others type, their avatars, and at most 40 people | Left out, no API |
| Turn a page into a live doc and back, also many at once | Left out, the API ignores it |
| Turn live docs on or off for a space | In the browser |
| Buttons of Marketplace apps | Left out |
| Edit pages, live docs and blog posts offline | Built |
| It is kept on the computer and goes when the connection is back | Built. Jirst keeps it as long as it takes, and Confluence 7 or 30 days |
| New content can't be made offline | Built, Jirst can |
| Formatting works offline. Rovo, macros and media from elsewhere don't | The same. Rovo is left out |
| After a conflict: keep mine, keep theirs, or combine | Built in C28, also for live docs |

| Test | Asserts |
|---|---|
| `half_an_hour_of_typing` | at most 12 versions |
| `leave_and_close` | closing the window sends it, or it waits for the next start |
| `both_type` | another block: both. The same: two texts, none lost |
| `day_offline` | twenty changes on ten pages go in order, one conflict doesn't hold up the other nine |
| `signed_out_while_typing` | nothing is lost, with another account it isn't sent |
| `no_undo_across_a_merge` | undo stops where words of others came in, as in C28 |

### Task 15: Everything in the editor (C49)

**Files:** Create `crates/app/src/editor/{block_menu,find_bar,columns}.rs`. Modify `crates/app/src/editor/{toolbar,insert,blocks,element}.rs` and `crates/core/src/editor/{blocks,layouts}.rs`.

**Behaviour**
- **Toolbar:** kind of text, bold, italic and more, small text, colours, alignment, lists, indent, link, picture, table, layout, insert, undo, redo. All shortcuts of the help page that Windows and the editor leave free. Where the page names one key twice, the first meaning that fits the place.
- **Block handle** left of a block: drag, also next to another block to make columns, "Turn into", copy, move up and down, "Copy link", delete, "Save as template". Shift selects more. The keyboard has the same menu.
- **Insert menu** with groups and search, and `/`. Markdown while typing and pasting. Emoji with `:`, people with `@`, dates with `//`.
- **Find and replace** (Ctrl+F) over the page, also in closed expands.
- Layouts have 2 to 5 columns, and with 2 or 3 also a narrow one on the left, on the right or on both sides.
- The editor for descriptions in Jira gets what Jira knows (`allowed` for that place) and nothing else.

**Decided while building**
- A block is what stands on the page itself or in a column. All of a list, table or panel is one. A selection over two columns is about the layout.
- What the menu and the drag offer is tried first on the document in memory (`can_move`, `can_turn`, `can_have_layout`). So a line only shows where a drop does something, and "Turn into" only has what works.
- Everything that only a page has is `Command::Page`. Outside a page it passes the key on, so a description in Jira doesn't change.
- Dragging: the outer 15% of a block, between 24 and 80 pixels, makes a column. The room left of a block is for up and down, because the handle is there. Columns can't be in columns, so those land above or below the others.
- "Copy" goes to the clipboard, and "Duplicate" puts a copy below. Both take whole blocks, and "Save as template" does too, so a panel or expand comes along with its text. After a press on the handle, Ctrl+C and Ctrl+X take the whole block as well.
- The handle of a layout with one column is about the layout. The same text selected by hand is about the blocks in it.
- Deleting blocks with a table in them asks about the charts elsewhere on the page that draw it.
- "Copy link" goes to the heading of the block, or the nearest one above it. A page that Jirst shows has an address for headings only. Headings in tabs and synced blocks count for the number of a name that is there twice.
- Ctrl+Shift+H opens the menu of the block, as in Confluence. Shift+F10 and the menu key do too, outside a table.
- Ctrl+Alt+C, N, P and J and Ctrl+Shift+E and Enter already belong to the page. Ctrl+Shift+I, "Table" and also "Open details panel", is a table while you write. Ctrl+Alt+E, "Align center" and also "Select comment", aligns.
- For Ctrl+Alt with `=`, `-`, `]` and `[` the help page says which are rows and which are columns, but not which goes where. Here `-` and `[` are before, and `=` and `]` after.
- Tab at the start of a text, or with several selected, is a step from the edge. Elsewhere it goes to the next field, or nobody could leave the text with the keyboard. Shift+Tab takes a step back as long as there is one.
- The toolbar stays above the text for pages and live docs. In Confluence it is at the selected words for live docs, but one place for the buttons is easier to learn. The pin changes it for both, and Jirst remembers it. At the words they hide while the words are out of view or someone types in another field.
- `{` offers macros after the first letter, because a brace alone is a brace. `!` for pictures is left out: a sentence with a "!" and Enter would open a window with files. Ctrl+M and `/` do the same.
- The "+" of the toolbar opens the list of `/`. With something selected it stays a menu, so that what you insert can go around it.
- Find looks in the text, not in titles of expands, in macros and in blocks that Jirst can't edit.

**Help** (`format-text`, `add-formatting-to-your-page`, `transform-content-with-the-block-menu`, `how-to-use-the-new-toolbar-and-insert-elements`, `available-markdown-commands`, `keyboard-shortcuts-markdown-and-autocomplete`, `create-and-manage-layouts`, `use-symbols-emojis-and-special-characters`), read on 2026-12-28.

| In Confluence | Here |
|---|---|
| Kind of text, bold, italic, underline, strikethrough, code, sub and superscript, with their keys | Built |
| Small text | Built, in the menu for the kind of text |
| Lists, indent and outdent with buttons and Tab | Built. Tab as above |
| Align left, center and right | Built |
| Colour of the text and behind it, and yellow with Ctrl+Alt+Y | Built |
| Drag a block next to another for a layout, with a line where it lands | Built |
| `/layout`, and the layouts in the insert menu | Built, one entry for each |
| Two to five columns, with a narrow one on a side or on both | Built, in "Columns" in the toolbar and in the menu of a block |
| Move, copy, delete a layout, and make it wide or full width | Built, with its handle and "Columns" |
| Copy a layout from another page | Built in C27 |
| Pin the toolbar, or have it at the selected words | Built |
| Undo, redo, and find and replace next to "Share" | Built in the toolbar, with keys, and find in the palette |
| `+` beside a block, and `/` anywhere, with groups and search | Built |
| See what an element looks like by pointing at it | Left out: inserting it and Ctrl+Z is as quick |
| "View more" with all elements and macros | Built as "Macro" |
| Shortcuts with Ctrl+/ | Built, it opens the list that Jirst has |
| Block menu from the handle, with Shift for more | Built |
| Change format, with suggestions at the top | Built as "Turn into" |
| Turn blocks into a layout, two columns with the selection at the left | Built |
| Sync block | In the browser, no API |
| Save as template, and use it with `/` | Built, on this computer |
| Share a template, favourites, "Browse all templates" | Left out: the API has no block templates. "Templates" has your own and those of Jirst |
| Copy link to selection | Built as a link to the heading |
| Move up, move down and delete, also for several | Built |
| Emoji with `:`, people with `@` | Built in C27 |
| Dates with `//` | Built |
| Image or media with `!`, macro with `{` | `{` is built, `!` is left out, see above |
| Markdown while typing and pasting | Built in C27 |
| "Insert markup" with Ctrl+Shift+D | Left out: pasted Markdown is read, and wiki markup is of the old editor |
| Select a row or column of a table with keys, and focus its resize handle | C37 decided about the keys of tables |
| Symbols by number or Character Map | Windows does that |
| Your own emoji | Left out, no API |
| Turn shortcuts off | Built in the list of shortcuts, for the keys that you also type |
| Keys for whiteboards | Whiteboards open in the browser |
| Typing together | Left out, no API |
| Rovo | Left out |

| Test | Asserts |
|---|---|
| `drag_to_columns` | the preview shows the columns, and the drop makes them |
| `keys` | each key of the list |
| `jira_stays_the_same` | the insert menu of a description has no layouts |
| `several_blocks` | five selected blocks become a list and come back with one undo |
| `find_in_a_closed_expand` | opens it and shows the words |
| `menu_by_keyboard` | everything in the block menu without a mouse |
| `columns_go_around_columns` | a layout dragged over a column lands below all of them |
| `letters_with_alt_gr` | the letter goes before the shortcut |
| `insert_list` | groups, layouts, `//` and `{` |
| `aligned_text` | a click in text at the right or in the middle finds the letter |
| `tab_on_a_page` | Tab at the start of a text, and elsewhere |
| `unpinned`, `unpinned_and_scrolled_away` | the buttons at the selected words, and gone when those are out of view |
| `copy_keeps_the_expand`, `template_of_a_panel` | copying and a template keep what is around the text |
| `link_to_a_heading_below_a_synced_block` | the address is of the right heading |
| `layout_with_one_column` | its handle deletes all of it |
| `charts_of_a_deleted_block` | it asks first |
| `escape_closes_find_first` | and only then leaves the page |
| `columns_and_small_text`, `narrow_toolbar` | the commands of "Columns", and what moves to "More formatting" |

None of these has run yet, see [docs/later/C49.md](../../later/C49.md).

### Task 16: Changes to a space, without a screen (C52)

**Files:** Create `crates/core/src/wiki/edits/{spaces,space_people,space_look}.rs`, `crates/core/src/wiki/calls/space_people.rs`.

**Public:** `make_space`, `change_space(name, description, home)`, `set_categories`, `archive_space`, `delete_space`, `set_role(space, who, role)`, `roles(space)`, `set_theme`, `set_default_classification`.

**Behaviour**
- A key that is free is made from the name. `POST /spaces`, and where a site without roles refuses that, `~/space` or `~/space/_private`.
- Deleting a space is a long task and nothing comes back from it, whatever the help says about the trash. Its id is stored before waiting, and after a lost answer the space is asked for by key before anything is sent again.
- Roles on a site that has them. On a site with old permissions this block tries `POST` and `DELETE ~/space/{key}/permission` with a token. If they work, they are a step too. If not, it writes that in confluence.md and C44 opens the browser.
- Never without the last administrator, and taking away your own role is a separate question.

**For the screen (C44):** `calls::spaces::{free_key, themes, theme}`, `calls::space_people::of` and `calls::classification::default_of` ask the site. `Store::{space_people, theme, default_classification}` lay over that what waits, and `Store::{space, spaces}` have the rest. After each change `WikiCommand::Send`.

**Decided while building:**
- **Old permissions can't be changed with a token here:** 403, and the documentation forbids it to apps. So there is no step, and C44 opens the browser when `SpacePeople::roles` is empty.
- `make_space` gives a temporary id, and `WikiEvent::Made` the real one. Until then it isn't in `spaces()`. A key that Jirst made changes when it turns out to be taken, also by a space that this person can't see. One that someone typed is `Why::KeyTaken`. A lost answer is found by key, name and maker.
- Every refusal of `POST /spaces` with 403 or 404 tries the old way, because the free plan refuses only the private ones. A private space never falls back to an open one.
- Name, description, overview and archive are each an edit of their own, so a change of someone else in another part stays. For the same part the last one counts: a space has no version.
- Deleting drops what waited about the space, because a refused change would hold it up. It looks whether the key still belongs to that space. The space stays in the copy until Confluence is done, and while it is at work the edit can't be taken back and nothing else about the space can change. When Confluence says that it's done and the space still shows after ten minutes, the edit is `Unsure`.
- An app is an administrator of every space, so it doesn't count for the last one. A group does, although it can be empty. The check goes once when someone asks and once more before sending.
- Only everyone on the site and the administrators can get a role as a class. Anything wider is `OnlyInBrowser`, as plan 43 says. Taking such a role away has no undo.
- A role that someone else changed meanwhile is a `Conflict` with `theirs` in the data, because a right that was taken away may not come back by itself. "Try again" goes over it, and choosing what they made of it ends it.
- An undo that takes away this person's own role gives `OwnRole`. The screen asks, and calls `set_role` with `own`.
- After "Copy again" the copy has no spaces for a moment. A change that waits asks the site for the key then.

**Tried on the test site**, as requests with `scripts/record-wiki.py`: making both ways, name, description, overview, categories, archive and deleting. Changing roles, themes and default classification is refused there, so those are tested against the fake, which follows the documentation.

| Test | Asserts |
|---|---|
| `space_answers_late` | making a space loses its answer: it is found by its key |
| `delete_lost_answer` | then a restart: the task is followed and not sent again |
| `last_administrator` | refused before it is sent |
| `categories` | mine and those of someone else are both there |
| `site_without_roles` | makes a private space the old way |
| `delete_takes_long` | the task is followed after a restart, and a task that failed says why |
| `delete_only_that_one` | another space that has the key by now stays |
| `key_of_a_hidden_space` | a made key becomes another one, a typed key doesn't |
| `own_role_with_a_lost_answer` | who can't see the space any more is done |
| `copy_again_with_changes` | what waits about a space still goes when the copy is empty |
| `undo_never_opens_a_space` | a role of people outside the site doesn't come back |
| `role_that_someone_else_changed` | stops, and doesn't let someone in again |
| `delete_behind_a_change` | a change that is refused doesn't hold up the deletion |

## Five cases that must not go wrong

1. You write for two hours without a connection on a page that three people change. After connecting, all four texts are there, or the page asks.
2. "Publish" is pressed twice, and Ctrl+Enter again while it is sent. One version.
3. A restricted page is copied to an open space. Before that, Jirst says that more people can see the copy.
4. You empty a page of 400 blocks by accident, publish and close. The version before is two clicks away, and the comments get their places back after restoring.
5. A colleague without Jirst sees nothing strange in a page that was edited here: no lost comments, no changed widths, no macros that became text.
