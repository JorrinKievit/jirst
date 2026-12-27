# Confluence foundation implementation plan

**Goal:** Everything below the screens of Confluence: a second side in the app, a local copy that stays right, texts with all of Confluence's parts, and edits that can't get lost.

**Architecture:** `crates/core/src/wiki/` gets a store, calls, sync and edits of its own, next to those of Jira and on the same `Client`. `adf` and `editor` learn what only Confluence has, for both products. `crates/app/src/wiki/` gets the screens. Eight of the fifteen tasks need nothing from each other.

**Tech stack:** As it is. `flate2`, `similar` and `quick-xml` are in the lock file and become direct dependencies of the core. New: `zip` without default features, for `.docx`.

**Spec:** [2026-12-27-parts-6-7-8-confluence-design.md](../specs/2026-12-27-parts-6-7-8-confluence-design.md). Each task is one block in [confluence-blocks.md](../../confluence-blocks.md).

## Global constraints

These hold for the plans 40 to 43.

- The constraints of the plans for Jira hold here too: no titles, texts, names or queries in a log, nothing waits on the network in the thread of the screen, only documented addresses.
- Read [confluence.md](../../../.agents/skills/atlassian-api/confluence.md) before you write a request. It is "What Confluence really does" of all four plans. A new fact goes in there.
- Test data goes in the Confluence space C01 of the test site, with a label or title that starts with your block id.
- An unknown node, mark or attribute stays as it was, wherever a text passes through.
- One file per feature. A block adds one line to a shared list and keeps the rest in its own file.
- Each screen block does its own polish (the ten points of `jirst-screens`), its own lines in the palette and in the list of shortcuts, and its own states: loading, empty, offline, refused, not allowed.
- Which actions someone sees follows from `operations`. Unknown means that it is shown and that a refusal is handled.
- A speed target is measured in a release build on Windows with `make_wiki_site` and nothing else running.

## Review focus

1. The login dies during a comparison of lists. Nothing leaves the local copy. (Task 13)
2. Two people change the same page at the same time. Each paragraph of both is still somewhere. (Tasks 6 and 14)
3. The answer to "publish" gets lost. The page isn't made twice, and the text of someone else isn't replaced. (Tasks 14 and 15)
4. A page with inline comments, unknown macros and nested tables is opened in the editor and saved with one changed word. Only that word differs. (Tasks 3, 5 and 14)
5. Someone signs out with unpublished drafts. They hear it first. (Task 2)

## Not verified

The list in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md) under that name.

---

### Task 1: Two sides in one window (C02)

**Files:** Create `crates/app/src/wiki.rs`, `crates/app/src/wiki/{screens,side,keys,commands}.rs`, `crates/app/src/shortcuts/` with one file per group. Modify `crates/app/src/{shell,screens,sidebar,shortcuts,palette,settings}.rs`.

**Public:** `Screen::Wiki(WikiScreen)` with `WikiScreen::{Home, Recent, Starred, Drafts, Tasks, Spaces, Labels { space, label }, People, Person { id }, Search, Space { space }, Blog { space }, SpaceSettings { space }, Trash { space }, Manage { space }, Content { id, comment, version }}`; `Side::{Jira, Confluence}`; `Shell::go(Screen)` as it is; `wiki::commands::COMMANDS`, a list of functions that give `palette::Command`s, and `wiki::keys::KEYS`, a list of `Keys { group, act }` with the shortcuts of a feature and what they do. Both have one line per feature.

**Where a later block adds something:** a screen in `wiki::screens::make`, a key in `KEYS`, a command in `COMMANDS`, a part of the settings in `settings::SECTIONS`. `wiki.rs` has a function each for the name above a screen, the buttons beside it (`wiki_buttons`, for "Create") and what is below the entries in the sidebar (`wiki_sidebar`, for the tree). `MADE_UP` in `wiki/tests.rs` has the key `C` only in tests: the block that builds "Create" (C29) takes it out.

**First: split what everyone adds to.** `shortcuts()` becomes a joined list of one `const` per group, each in its file. The palette takes its commands from a list of sources. `settings.rs` takes its sections from a list. `shell.rs` hands everything about a `WikiScreen` to `wiki.rs`, so that no later block has to change `shell.rs`.

**Behaviour**
- The switch at the top of the sidebar shows when `Store::has_confluence`. Ctrl+Alt+J and the palette switch too.
- Each side remembers its screen and its focus. "Back" and "Forward" follow one shared list of steps.
- "Its focus" is also the work item that was open beside the screen. It closes when someone goes to the other side, and is there again when they come back to that same screen.
- Someone with the keyboard on the switch itself stays there. A click on it doesn't take the keyboard. The key also works while typing, because looking something up in between is what the switch is for.
- Notifications are on both sides and don't change the side. That list, and a work item with the keyboard in it, have the keys of Jira on either side.
- Each side has its own "Customize sidebar", because both have parts called "Recent", "Starred" and "Spaces".
- After a restart the side and screen of last time open. When Confluence is gone from the site, the Jira side opens with a message.
- `Shortcut` gets a side: Jira, Confluence or both. The same letter can be on both sides. The list of shortcuts shows the current side first.
- A screen that isn't built yet shows its name and "Open in browser". This block makes that placeholder, and later blocks replace it.

**Help** (`improved-confluence-navigation`, `navigate-around-confluence`): the top bar and the sidebar are built, with search, notifications, the account menu, hiding the sidebar and changing its order. "Create" is for C29, what is in "For you", "Recent", "Starred" and the shortcuts of a space for C21, the tree for C16 and the settings of a space for C44. Left out: chat (Rovo), Company Hub, apps, Teams, a start page that an administrator chose, the colours an administrator chose. The other two pages of the row, `what-is-confluence-cloud` and `learn-how-confluence-cloud-works`, name features that have rows of their own, and plans that people pay for.

| Test | Asserts |
|---|---|
| `switch_keeps_the_place` | board scrolled, switch to a page, switch back: the same card has the focus |
| `back_crosses_the_sides` | card, link to a page, Back: the card again |
| `no_confluence` | no switch, no commands, and a stored Confluence screen opens the Jira side |
| `one_letter_two_meanings` | `C` makes a work item on the one side and does the action of Confluence on the other, never both |
| `narrow` | at 720 pixels the switch keeps both names or both icons with a tooltip |
| `spoken` | the switch says "Confluence, selected, 2 of 2" |

### Task 2: The store (C03)

**Files:** Create `crates/core/src/wiki.rs`, `crates/core/src/wiki/{store,model,words}.rs`, `crates/core/src/wiki/store/{layout,content,spaces,people,comments,files,drafts,settings}.rs`, `crates/core/examples/make_wiki_site.rs`. Modify `crates/core/src/session.rs`, `crates/core/Cargo.toml`, `crates/app/src/main.rs` (the dialog of sign-out).

**Public:** `wiki::Store::{open, read_only}`; `Space`; `Content { id, kind, space, parent, position, title, status: Life, version, live, made, made_by, owner, changed_by, extras, limits, contributed, operations }` with `changed()`, which is the time of its version; `Kind::{Page, Blog, Folder, Whiteboard, Database, Link, Slides}`; `Text { title, doc, version: Option<Version { number, at }> }`; `Layer { content, kind: {Publish, Draft, Done, Editor}, on, text, changed }`; `Comment { id, page, parent, by, at, version, doc, likes, about: Option<About { mark, words, resolved, by, at }> }` and `FileOf { id, page, name, kind, media, version }` with their tables, which C14, C23, C30, C32 and C41 use; `Store::{put_content, content, children, tree(space), text(id), put_text, put_texts, remove, remove_spaces, copy_again, words, layers(content), put_layers, drafts, half_comment, set_half_comment, unsent, person, put_people, setting, set_setting, visit, visits}`, and `put_`, `remove_` and a read for spaces, comments and files; `Session::{wiki_path, delete_copies}`.

- **`None` is "not known yet"** for `extras` (labels, emoji, likes, star, page status), `limits` (who may see and edit), `contributed` and `operations` of content, for categories, star and operations of a space, and for the likes of a comment. Storing `None` keeps what the copy has, so a list without labels doesn't wipe them. `Node::lock` has `Unknown` too.
- `tree` gives `rows`, `other` ("Other content") and `archived`, each from top to bottom with a level. Blog posts and the trash aren't in it.
- `words` gives everything that fits, also what is archived. The caller leaves out what it doesn't want.
- Inside the crate, `read_content`, `put_content`, `read_text`, `put_text`, `layers` and `put_layers` also work on a transaction, so that C07 and C15 can change a text and its layers at once.

**Behaviour**
- The file is `<stem>-wiki.db` with the key of the session. `sign_out` deletes it with `-wal` and `-shm`.
- **Layout by name.** A table `layout(name PRIMARY KEY)` has the names of the steps that ran. Each feature has a list of `(name, sql)` in its own file, and `layout.rs` joins them. So two blocks never fight over a number. A step never changes after it landed.
- The tables `layer`, `half_comment` and `edit` (the queue) are never dropped by a step, also not when a step makes the rest new.
- `text` is ADF, compressed, with the version it belongs to. `words` is an FTS5 table over title, plain text and labels. `put_text` fills both in one transaction, and skips a text that is older than what is there. **A version is its number and `createdAt` together,** and older means by `createdAt`: when someone deletes a version, the number of the current one goes down. The rounds and the comparison compare both too.
- `remove(ids)` takes everything along. **Each feature that adds a table adds its own `forget` to its `Feature`, next to its steps, and `remove` runs them all.** The test `every_table_forgets` fails for a table with a column `content` or `page` that does neither that nor stays on purpose. So kept results of macros, entries of databases, tasks, notices and visits go too. `forget_spaces` does the same for what belongs to a space and isn't content, such as templates and roles, when a space goes. A new page that Confluence doesn't have yet keeps its place then. A table that points to content elsewhere stores its id and takes the title from the copy, never a title of its own. What another page shows can be in a kept macro result of any page, so removing anything empties all of those. It keeps drafts, half-written comments and pending edits, which then say that the page is gone. What was below it still has its id as parent.
- **A late answer** about a page that isn't in the copy is dropped: `put_text`, `put_comments`, `put_files` and `visit` store nothing for it. So content goes in before its text.
- `tree(space)` gives parents and positions of everything in one read. A parent that isn't in the copy (no rights to see it) puts its children at the top, in "Other content".
- Before signing out: `unsent()` counts every layer of a page (draft, waiting publish, editor, "done"), half-written comments and pending edits, and the second look in `main.rs` after the question counts them again. The dialog of sign-out names them. A publish that waits is a layer and an edit, and counts once. The second look asks again when there is a change that the question didn't have (`Unsent::what`: for a text the text itself, so that closing the editor doesn't count as one), and when it can't read a copy that the first look could.
- **The queue** is only a table here, `edit(id, content, step, data, state, made)` with the states of `edits.rs` as small words. C15 adds the columns it needs with a step of its own.
- **A key that got lost** (`remember` in `session.rs`) makes both files unreadable, so both go. "Copy again" (`main.rs`) is about one product at a time: for Confluence, `Store::copy_again` takes everything except those layers, comments that aren't sent, the queue, and the place of pages that Confluence doesn't have yet. A feature names such rows in `mine`. Settings go too. The button comes with C14, which opens the store.
- `make_wiki_site` makes 300 spaces, 20,000 pages, 3,000 blog posts, comments, labels and a database, always the same. The first space has 17,010 of the pages. It adds them to the folder of `make_site`, or makes the sign-in itself, and prints the times.

| Test | Asserts |
|---|---|
| `encrypted` | the bytes of the file have no title or text |
| `an_older_text_loses` | version 5 is stored, the answer of a slow request with version 4 comes: 5 stays, in the text and in the words |
| `space_goes` | no table has the id, name or a word of it, or of its templates |
| `version_deleted_then_edited` | the copy has 5, someone deletes version 2 and it is 4, then edits it to 5 again: the new text comes |
| `removing_takes_everything` | the test walks every table of the file: none has the id, title or a word of the page, except its draft and its pending edits |
| `steps_by_name` | a file without the last step of two features gets both, in any order |
| `sign_out_deletes_both` | no file of this site stays |
| `copy_again_keeps_drafts` | two drafts and one pending edit are still there |
| `parent_out_of_sight` | a page below a restricted page is in the tree |
| `loop_in_the_tree` | two pages that are each other's parent (halfway through a move) show once each, and nothing hangs |
| `every_table_forgets` | a new table that points to content can't be forgotten in `remove` |
| `make_wiki_site` prints it, in a release build | `tree` of 20,000 in 60 ms, a word search in 20 ms |

**Measured** on 2026-12-27 on Windows in a release build, while other builds ran: the tree of 16,977 rows in 24 to 27 ms, and searches in 0 to 22 ms, except for a phrase of two words that nearly every page has: 11 ms in one run and 39 ms in the next, on a busier computer. Starts of up to four letters have their own index, because without it one that every page has some 30 times took 80 ms. Above 1,000 hits nothing is ranked: titles and labels come first, then the newest. The file is 560 MB for 23,000 texts of 26 KB. **Open:** the times on a quiet computer, for C59.

### Task 3: Texts with everything Confluence has (C04)

**Files:** Modify `crates/core/src/adf.rs`, `crates/core/src/adf/{markdown,synced}.rs`. Create `crates/core/src/adf/{same,macros}.rs`, `crates/core/src/adf/confluence.json` and `confluence_sent.json` (every node, as it came back from the page "C04 everything" on the test site and as it was sent, without ids of people).

**Public:** `Block::{Layout { columns: Vec<Column { width, blocks }>, look }, Macro(Macro), Card { url, embed, source, look }, Chart(Macro)}`; `Macro { app, key, title, params, bodies: Vec<Vec<Block>>, plain, id, look }`; `Inline::{Macro, Placeholder}`, and a card in a line stays `Inline::Link`; `Marks::comments`; `Look { align, indent, width, size, small }` on paragraphs, headings, code, expands, tables, layouts, cards, macros and pictures; `Table` with `widths`, `numbered`, `id`, cell `columns`, `rows`, `colour`; `Media` with `border` and `comments`; `adf::same(a, b)`; `adf::difference(a, b)`; `adf::anchors(blocks)`; `adf::plain(doc)`.

**Behaviour**
- `layoutSection` with 1 to 5 columns and their widths. `breakout` for wide and full width. `alignment`, `indentation`, `fontSize` on paragraphs.
- `extension`, `inlineExtension`, `bodiedExtension` and `multiBodiedExtension` become `Macro`, with the parameters as text and as they are (`params.raw`). The name of a parameter without a name is the empty text.
- `annotation` marks with their ids, also when several lie over the same words. Marks on `media`.
- `same` knows each change in the table "What changes in a text" of confluence.md, and nothing else. `difference` says where the first real difference is, as a path such as `/content/3/attrs/width`.
- `plain` gives the words for search: also those in macros with a body, table cells, expands and captions. No parameters, so also not that an excerpt is hidden. Its words are found.
- `anchors` gives the headings and the `anchor` macros, with what stands behind the `#` of an address.
- The body of a macro with tabs has one part per tab. The text of `html` and the like, which has no blocks, is `plain`.
- What the panel shows for a work item stays as it is until C05: columns below each other, and a box for a macro.
- `media_in` leaves out pictures in macros. Jira does that too when it tells which pictures a text has, and the panel pairs the two lists by number. A view that shows the body of a macro asks `media_in` for that body itself.
- `serde_json` reads 128 levels. That is 30 nested lists, but not 30 in a layout: such a page can't be read from its text.
- `adf::read` never fails: an unknown node is `Unknown` with its JSON.

| Test | Asserts |
|---|---|
| `everything_from_confluence` | the whole file reads, without an `Unknown` for a node in the table |
| `same_after_saving` | the text sent and the text that came back (both recorded on the test site) are `same` |
| `not_the_same` | one other letter, one lost comment mark, one lost column width above 0, a macro parameter: each differs |
| `two_comments_on_one_word` | both ids are on it |
| `deep` | 30 nested lists give a text and no crash |
| `macros` | parameters with and without a name, a body, tabs, a plain text, a chart, and a damaged one |
| `where_it_differs` | the path of a changed word, another kind of block and a missing block |
| `anchors_of_a_page` | headings with the same words, an anchor, and one in a column |

### Task 4: The reading view (C05)

**Files:** Modify `crates/app/src/panel/rich_text.rs`, `crates/app/src/gallery.rs`. Create `crates/app/src/panel/rich_text/{reader,copying,layouts,macros,wide,headings,code}.rs`.

**Public:** `Reader`, an entity with the text of one page and all that has to stay while it scrolls: `Reader::{new(blocks), show(blocks), headings, heading_in_view, scroll_to_heading(name), scroll_to_comment(id), selection, list}`. `RichText::page(id, &reader, around, cx)` with `width`, `above` and `below`; `RichText::new` stays the view for work items. `Around::{macros: Option<Rc<dyn Macros>>, on_heading, comments, today}`; `trait Macros { fn view(&self, one: &Macro, window, cx) -> Option<AnyElement> }`; `Open::Comments(ids)` for a press on words or a picture with a comment. `adf::{each_part, heading_words}`.

**Behaviour**
- Columns next to each other with their widths. Below 640 pixels of text width they go below each other, from left to right.
- Text width: normal (760 pixels), wide and full. A table, picture or macro can be wider than the text. A table wider than its place scrolls sideways alone, with its first row and, if it has one, its first column fixed.
- Only blocks in view are drawn (GPUI's `list`), and their heights are remembered, so a page of 2,000 blocks scrolls evenly. A jump to a heading ends at the heading, also when what is above it was never drawn.
- Text can be selected over blocks and copied as text and HTML. Hovering a heading shows "Copy link".
- Code: language, line numbers, "Copy", wrapping. An expand remembers per page if it is open. A page printed or searched counts closed ones too.
- A macro without a `Macros` answer is a box with its name. Its body, if it has one, shows inside.
- Words with an inline comment have a colour, and a click gives the ids.
- It stays the view for work items too. Nothing about descriptions changes, except that layouts now have columns, and a macro is a box with its name and what is in it.
- **One text for the window.** GPUI Kit forgets a selection when the element with its start isn't drawn any more. So a page is one participant as high as all of its text, and a place in it is a block, a line and a letter. Drawing and copying count the same lines (`lines_in`), also those in a closed expand.
- `show` keeps the block at the top of the window and the ids of blocks that are the same, so expands and tables stay as they were.
- A jump scrolls to the block, draws it, and corrects by what it measured. It opens an expand that the heading or comment is in. It holds its place while pictures above it load, until someone scrolls.
- `heading_in_view` goes by where the headings of the first block in view are drawn, because a layout can hold all of a page.
- A copied table keeps its columns: empty cells and cells beside a high or wide one are tabs in the text.
- Open: a selection inside a layout, panel or table moves to other words when a new version changes the lines above it in that same block.
- What GPUI remembers per element is gone when a block scrolls away, so on a page everything of that kind is in the `Reader` (`Reader::keep`).
- The page is one Tab stop, with the arrows, Page Up, Page Down, Space, Home and End. From there Tab goes to the buttons and links of the blocks in view, and scrolls to one that is partly out of it. For what is further away, scroll first. The screen around it gives the keyboard back to the page when the focused thing scrolls away, as the shell does (`focus_lost_restore_target`).
- The cells of a table that scroll are cut off where the fixed first row and column are, so nothing below those can be pressed. A jump and Tab count with them, and move the table sideways too. A heading over several columns doesn't stay at the left, and a first row higher than half of the view doesn't stay at the top.
- The sideways scrollbar of a table or code that is higher than the view stands at the bottom of the view.
- A screen gives `RichText::page` its title as `label`, and the keyboard with `focus_handle` of the `Reader`, such as after a press in a list of headings.
- Open: a table or a layout is one block, so all of it is drawn as soon as a part is in view. The speed of a table with thousands of cells isn't measured.
- Text next to a picture (`wrap-left`, `wrap-right`) isn't possible in GPUI: the picture stands at that side alone.
- **With C20:** copying takes the body of a macro and not its result. **With C56:** the content of a synced block from another page is selected on its own, not together with the page.

**Help** (`insert-elements-into-a-page`, `create-and-manage-layouts`, `insert-links-and-anchors`, `automatic-performance-optimization`): fixed heading row, detected language, dates in the format of the site, overdue action items in red, link of a heading. Left out: performance mode, because nothing has to be turned off.

What else the pages say, and what this block does with it:

| Sentence | Here |
|---|---|
| Colours for the words of code | Left out: it needs a grammar per language in the program. The language is named |
| Lines of code have numbers, which can be hidden, and wrap by default | Built: `hideLineNumbers` and `wrap` of the node, and "Wrap" for as long as the page is open. Without `wrap` in the node it doesn't wrap: "by default" is what the editor writes in a new one. Not measured on the site |
| Twelve languages are detected | Built as a guess when nobody chose one, only with three clear signs |
| Link of a heading, beside it with the pointer | Built, and with the keyboard |
| Anchor names have capitals, `#name` goes there | Built. An anchor wins from a heading with the same name |
| Dates | As everywhere in Jirst, because the API doesn't give the format of the site |
| Late action items are red | Built, and a screen reader hears "overdue", when `Around::today` is given and the task isn't done |
| Layouts are centred, wide or full width, with 1 to 5 columns | Built |
| Inserting, formatting code, dragging columns, link preferences, undefined pages, email links | For the editor (plan 42) |
| Highlighted definitions and summaries by Rovo | Left out, as everywhere |
| Smart links as cards and embeds | C55 |

| Test | Asserts |
|---|---|
| `columns`, `narrow_columns` | three columns at 1,280, one below the other at 640 |
| `far_heading` | jump to heading 80 of a page with 2,000 blocks: it is at the top |
| `wide_table` | 40 columns scroll sideways, the page doesn't |
| `select_over_blocks` | from a heading into a table: the copied text has both, with tabs between cells |
| `merged_cells` | `rowspan` over a fixed first row draws once |
| `late_tasks_and_spoken` | heading levels, "table, 3 rows, 2 columns", the title of an expand and its state |
| `jump_into_a_table` | a comment in row 20, column 30: below the first row, beside the first column, in view |
| `nothing_below_fixed_cells` | a press on the first row never reaches a link that scrolled below it, and neither does Shift+Tab |
| `pictures_load_after_a_jump` | a small picture above the heading, and one in its own layout, turn out to be gone after the jump and grow for the words: the heading stays at the top, and scrolling still works |
| `heading_in_view` | two headings in one layout: the one that was passed last |
| `copied_cells_keep_their_column` | empty, high and wide cells: the same columns as text and as HTML, and the clipboard starts with the tab |
| `line_above_an_open_expand` | a line comes above it in the same layout: that expand stays open, and no other opens |
| `high_heading_row` | a first row of 40 lines: each row below it can still be read |
| `jump_into_a_table_in_a_table` | below the headings of both tables |
| `copied_row_without_cells` | a row that only has cells from above is still a row in the HTML |
| `tab_scrolls` | an expand further down in a high panel is in view after Tab |
| `selection_stays_out_of_view` | from the first lines to 3,000 pixels further: every line between them is copied, also those never drawn |
| `all_that_is_drawn_can_be_copied` | each line of `confluence.json` that is drawn is the same line for copying |
| `new_version` | ten blocks come above: the heading stays where it was, and the expand stays open |

### Task 5: The editor learns layouts and macros (C06)

**Files:** Modify `crates/core/src/editor.rs`, `crates/core/src/editor/{tree,act,typing,lists,table}.rs`. Create `crates/core/src/editor/{layouts,macros,look,find,blocks,comments}.rs` and `editor/tests/pages.rs`. In the app only what draws a layout and a macro in `crates/app/src/editor/{blocks,look}.rs`.

**Public:** `Holder::{Layout, Column { width }, Macro}`; `WholeNode::kind() -> Whole::{Macro, Chart, Card, Other}`; `NewBlock::{Layout, Macro}`; `Editor::{set_layout, add_column, remove_column, set_align, set_small, indent, set_width, wrap_in_macro, set_macro, unwrap, move_block, copy_block, turn_into, find, replace, replace_all, split_cell, merge_cells, set_cell_colour, set_widths, sort_rows, headings, can_put, take_lost}`. Each change is one step of undo. It gives `Refused` when it can't be done, and then nothing changed.

**Behaviour**
- A layout has 2 to 5 columns. Taking a column away puts its content in the one before it, or from the first one in the next. The last two become blocks of the page again. An empty layout can be deleted with Backspace, and so can an empty macro. Confluence also gives layouts of one column. Those can be edited.
- Alignment and indents of paragraphs and headings, small text, colours, superscript and subscript. An alignment takes the indent away and the other way around, because Confluence answers 500 for a text with both.
- A macro with a body is a holder that you type in. One without is a whole block or a whole word. Both keep their parameters untouched until `set_macro`, which gets all of the parameters. A macro with tabs stays whole: no published schema says what can be in a tab.
- Text doesn't join over the edge of a column or macro, as with a table cell. New blocks stay in the column or macro where the caret is, and what isn't allowed there is refused. What is pasted and can't be there comes below the outermost block.
- Comment marks stay on their words while typing, splitting, joining, cutting and pasting inside the page. Pasting in another page or a copy of the block loses them. Words count as cut when at least as many letters with that comment are missing from the page as are pasted. When all their words are gone, `take_lost` gives `Lost(ids)` once, so the screen can say so. After undo it gives nothing.
- `turn_into` for the kinds in the block menu. Several blocks at once work as one step of undo. What has no words for it, such as a table between paragraphs, stays. `move_block` also puts blocks next to another one, which makes a layout or a column. A copy of a macro has no `localId`. It keeps its `macroId`: Confluence gives the second one another by itself.
- What Confluence doesn't allow can't be made: a layout inside anything, a macro with a body inside another, an expand in a table that isn't a `nestedExpand`, a panel in a panel. `Place::takes` is one table, and a test compares it with ADF's published schema. A macro that already is in another place, as in old pages, stays there. A block moves only when all that is in it can be in the new place too, so an expand with a table doesn't go into a cell. Wrapping and unwrapping follow the same rule. A table with such an old macro doesn't go into another macro either: moving and wrapping are refused, and when pasted it comes below.
- `find` has upper and lower case and whole words, goes through every text, and gives positions. Replacing keeps the marks of the first letter and every comment. Titles of expands and blocks that are one piece are left out: they have no positions.
- Rows sort by number, then by words, with empty cells last. Only full stops, commas, signs of money and percent are understood in numbers. One full stop or comma with three digits behind it is a sign of thousands, so `1.500` is 1500, unless nothing or a zero comes before it: `0,125` is less than one. Four or more digits before it make it a decimal sign too.
- Confluence reads the widths of columns from the first row. So new rows and columns get a width when the table has widths.
- **For Jira too:** a description with columns or an add-on with text can now be edited. Columns are below each other, as in the panel, and real ones come with C28. A macro is a box with its name, which the panel only gets with C05. The list after `/` and the insert menu leave out new blocks, such as an expand or a table, that can't be where the caret is. Open: headings, lists and quotes are still offered where they do nothing, such as a quote in a panel.

| Test | Asserts |
|---|---|
| `open_and_save` | `confluence.json` in and out is equal, byte for byte of the JSON value |
| `one_word` | one changed word changes one node |
| `what_may_be_where` | every block and every mark in every place, against the published schema |
| `comment_survives` | split a paragraph within a comment, join it again: one mark with the same id. Cut and paste: the same |
| `comment_lost` | delete the words: `Lost` has the id, undo brings it back |
| `random` | 10,000 random actions with a fixed seed: with all of these among them: the document always follows the schema, a refusal changes nothing, no letter gets lost, no comment is lost after undo, and undo to the start gives the start |
| `sort_with_merged_cells` | refused with a reason, nothing changes |
| `replace_all` | 1,000 hits in 100 ms in a release build, one undo |
| `nothing_falls_apart` | wrapping an expand with a table, card or expand in another expand, and unwrapping an old macro with a table in a cell, change nothing |
| `no_macro_in_a_macro` | an old macro in a table cell doesn't get into another macro by moving, wrapping or pasting |
| `layouts`, `columns`, `editing_columns_and_macros`, `macros`, `looks`, `widths`, `moving`, `copying`, `turning`, `merging_and_splitting`, `widths_of_columns`, `sorting`, `finding`, `replacing`, `headings` | each change, its refusals, and its undo |

### Task 6: Compare and merge texts (C07)

**Files:** Create `crates/core/src/wiki/{merge,compare,layers}.rs`.

**Public:** `merge(base, mine, theirs) -> Merge { title, doc, both: Vec<Both { place, base, mine, theirs, choice }> }` on `Text`, with `Merge::{choose(n, Choice::{Mine, Theirs, Each}), is_answered, lost, text}`; `compare(from, to) -> Vec<Change::{Same, Added, Removed, Changed { from, to, settings, words, inside }}>`; on the layers of a page, with the text of the copy as `site`: `follow(layers, site) -> Followed { conflict, is_editor_changed, lost }`, `question(layers, site) -> Option<(layer, Merge)>`, `answer(layers, site, answered)`, `store(layers, site, editor)`, `close(layers, site)`, `take_out(layers, n)`, `arrived(layers, made, Answer::{Came, Lost, Live})`, `kept(fetched, sent, made, answer)`; `Store::change_layers(id, act)`, and `layers::change_layers` on a transaction, which give both and store what `act` left.

**Behaviour**
- It works on the JSON of the texts, because `adf::Block` leaves out attributes that it doesn't know.
- Top-level blocks are paired by `localId`, then by `same`, then by likeness (`similar` over their words). Layouts are merged per column, lists per item and tables per row, as deep as the pair is clear. Otherwise the block is one piece.
- Changed by one: that one. Changed by both in the same way: once. Changed by both differently, or changed by one and removed by the other: `both`, and `doc` has mine first with theirs behind it until someone chooses, so the document never misses a text.
- A block that one person moved and the other changed is moved and changed when the pair is clear by `localId`. Otherwise both stay.
- Comment marks: a mark that they removed goes, also from a block that I changed. A mark that is only in theirs comes onto my words when those words are the same. If not, the comment goes on the list "lost its place".
- The result always follows the schema that Confluence takes.
- A title is merged by the same three: changed by one, that one. Changed by both, a conflict.
- Attributes and words are merged apart: one person ticks a task and the other changes its words, and both are there. The same attribute, or the words of one line, changed by both is a conflict.
- A question can't stand between the cells of a row, the columns of a layout, or a picture and its caption. Then the whole row, layout or picture is the question. So is a block that would be empty.
- **The cells of a row belong together by their place.** When one person adds, removes or moves a column and the other changes the table too, the whole table is the question: a row with equal cells can't tell which column went, and a value would end up below another header. A column with another header and other cells counts as another column, also when someone only corrected both. With only another header it's the same one. The header is the first row with a cell for each column, so not a title above it.
- A comment in a table that is taken whole goes with its own cell. When there is one more or less of the same cell, it lost its place, because nobody knows which one it was about.
- Long texts are compared letter by letter for half a second per merge at most. What is left then counts as different: that can cost a comment its place, and never words.
- A block that someone moved is found by its `localId`, or when it is the same and there only once. Without an id, one that was moved and changed counts as removed and new. So the old place is a question when the other person changed it, and both stay.
- Between two blocks that are clear, what is left is compared by its words, up to 40,000 pairs. Above that there can be a question too many.
- **Which comments there are follows theirs,** because only Confluence makes and removes them. One that has no place in its own block goes on its words in a new block, when these are there exactly once: someone split the paragraph. `Merge::lost` depends on the answers.
- `compare` works on the same pairs and gives the words that differ, also attributes ("picture is smaller", "macro has another setting").

**The layers of a page.** A text only says what I changed when the text it was written on is next to it. So everything of mine is a layer, `Layer { on, text, kind }`, and they lie on each other:

1. The site: the version that the copy has. It has only a text.
2. Each publish that waits, in order, with the text of the moment of the click.
3. The draft.
4. The open editor. The words it hasn't stored yet are a layer too.

`on` is the text below at the moment of writing. A title is part of a text. When something below changes, **one function moves everything, `follow`:** from the bottom up, for each layer whose `on` isn't what is below it now, `merge(on, text, below)` becomes the text, and `below` its `on`.
- What is above a "done" is tried again each time, because typing can solve its conflict too. So a conflict that `follow` reports always has a `question`.
- A conflict stops it there. That layer and the ones above stay as they are, and **having another `on` than what is below is the conflict.** Nothing else is stored about it, and its three texts are always at hand.
- An answer for every place gives that layer its new text, and `follow` goes on from there. Only the words of that layer are in the question. So an answer about a waiting publish never brings along what was typed after it.
- A draft that is `same` as what is below it goes.
- Everything in one transaction, with the editor's layer included when there is one. Closing the editor stores it and takes its layer away, unless it is in conflict.

**What the caller does.** `change_layers` around everything, so that the text and the layers change together. With an open editor, `store` with its letters comes first, also before `arrived`. Afterwards the editor takes the text and the `on` of the top layer. `answer` takes the `Merge` that was shown, and does nothing when the question is another one by now. Sync does the same through `take_texts` (task 14).

**Half an answer in a live doc.** Confluence can take my new block and keep one that I removed. Then the request counts as not arrived, and the removal goes out again. What I typed on in the new block meanwhile stays in the draft, and the block is there once (`half_an_answer_in_a_live_doc`).

**`store`** writes the editor's text into the draft only when the editor's `on` is the text of the draft, or of what is below when there is no draft. Otherwise the draft stays as it is, because its `on` may have words of others that the editor never showed. **The editor's layer is always stored too, with its own `on`,** also in a conflict, so a crash costs at most a second of typing. After a restart the editor opens on that layer.

**`close`** stores the layer that is there first, because after a crash, or when Confluence dropped something, only that layer has all of it.

**`take_out`** is the one way to remove a waiting publish that isn't under way, so also one that was refused: for "Cancel", and when a second "Publish" replaces the last waiting one. The layer above gets its `on`, and without a layer above it is the draft again. It only works when the `on` of the layer above is the text of the layer that goes. Otherwise there is a conflict in between, and giving it another `on` would hide that. Then "Cancel" asks to solve it first, and the second publish stays a layer of its own.

**When a publish has arrived,** `arrived(sent, made)`: `made` is the version that this `PUT` made, **never the newest one.** `kept` is what really arrived of `sent`, compared per block, mark and attribute:
- The same in what was fetched and in `sent`, so I didn't change it: that, whatever `made` has. The next lines are only about what I changed.
- The same in `sent` and `made`, by `adf::same`: that.
- Not in `made` at all: not in `kept` either. Confluence dropped it.
- `made` has something else there, and the `PUT` had an answer: what `made` has. Only Confluence can have changed it, so a message is enough.
- `made` has something else there, after a lost answer: `kept` has what was fetched before sending. So when `made` still has the old value, my change counts as not sent and stays mine. That is also how formatting that I took away stays away. When it has a third value, `follow` makes it a question.
- Comment marks stay in `kept`: when one isn't in `made`, someone deleted that comment.
- **A live doc:** `kept` is `sent`. The rule for live docs in task 14 has checked that every change of mine is in the answer, and all other differences are the work of others.

Then:
- The layer goes, the bottom becomes `made`, and `follow`. Comments and words of others that are in `made` come along that way.
- When `kept` isn't `sent`, the layer above gets `kept` as its `on` first, and keeps its text. So what didn't arrive still counts as my change, it is in the draft, and the page says "Confluence changed something in this page". Without a layer above, the publish itself becomes the draft, on `kept`. When the layer above is in conflict, the publish stays as a layer "done", on `kept`, and is never sent again. When the conflict is solved, the layer above gets the `on` of "done", and then "done" goes.
- The newest version comes after that, as an ordinary `follow`.

Undo in the editor starts again when `follow` changes anything in its text, also a comment mark or an attribute. When only the layers below changed, the steps stay.

These rules were tried in a small model with 80,000 random orders for pages and 60,000 for live docs, of typing, storing, publishing, cancelling, restricting, undo, a crash of the editor, versions by someone else and by this account elsewhere, comments that come and go, formatting, dropped content, and requests that arrive, arrive late, never arrive or lose their answer. Of these, 50,000 and 38,000 had no answer to a conflict, and there nothing was lost, came back or went too early. In the others it was 20 and 17 times. The ones that were looked at had an undo that brought back words which the answer had rejected, and the answer stayed. The model doesn't have words inside a block, so also no two people in one paragraph of a live doc, nor dropped content or half an answer in a live doc, browser changes, titles, and steps that aren't a text. Those have their own tests.

| Test | Asserts |
|---|---|
| `different_paragraphs` | both changes are in it, `both` is empty |
| `same_paragraph` | one conflict, with three texts, and `doc` has both sentences |
| `i_delete_you_change` | a conflict, never a silent delete |
| `mark_removed_by_them` | goes, without a conflict |
| `comment_by_them` | they add only a comment on a word: my publish keeps its mark |
| `table_row` | I add a row, you change another cell: both |
| `reordered` | a moved block isn't there twice |
| `nothing_disappears` | random edits on both sides, fixed seeds: every inserted word is in `doc` or in `both` |
| `large` | 2,000 blocks in 200 ms, in a release build. Measured: 0.35 s in a debug build on a busy computer. The release build isn't measured yet, that is for C59 |
| `layers_never_lose` | the same random orders with fixed seeds, for pages and live docs, with two kinds of formatting. At each `PUT`: no text of someone else goes that I never replaced myself, nothing that someone removed comes back, and nothing typed after a waiting restriction is in it. At the end every word is on the site, in the draft, or was removed by someone |
| `the_check_can_fail` | the same test, or for `store` always writing `the_editor_is_in_conflict`, finds each of these mistakes: `made` is the newest version, `made` may have less than what went out, dropped content isn't kept, undo survives `follow`, all layers follow the site instead of the layer below, `store` always writes, `take_out` always works. The seeds are fixed. What `kept` does with a value that I didn't change, and with a third value, is in `kept_after_a_lost_answer` |
| `cancel_below_a_conflict` | a draft in conflict above a waiting publish: "Cancel" asks to solve it first, and Kim's words are on the site at the end. The same with a second publish |
| `letters_conflict_with_what_came_in` | the editor is in conflict and I type for a minute, the process is killed, I start again, solve and publish: my letters are there, and Kim's new paragraph too |
| `conflict_below` | a conflict in a waiting publish asks only about that publish, and then the ones above follow |

### Task 7: CQL (C08)

**Files:** Create `crates/core/src/wiki/cql.rs`, `crates/core/src/wiki/cql/{parse,answer,fields,words,suggest}.rs`, `crates/core/src/wiki/cql/answers.json`, `crates/core/examples/compare_cql.rs`.

**Public:** `parse(text) -> Result<Cql, CqlError { at, message }>`; `answer(&Cql, &dyn Pages, &Now) -> Answer::{Known(Vec<Hit>), Ask(Vec<Hit>)}`, where `Ask` has the hits that are certain; `trait Pages` with `pages`, `spaces`, `has(kind)`, `text(hit)` and `starting(letters)`; `words(text, Join::{All, Any}) -> Result<Words, CqlError>`, the syntax of the search box, with `Words::matches(text)`; `suggest(text, at) -> Suggested`.

**Behaviour**
- What Confluence does is measured, see "CQL" in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md). Its answers to more than 300 queries are in `answers.json`, and the tests compare with those.
- The types of a query are those of `jql.rs`. The parser is its own, because CQL takes other words, dates and places for `not`.
- Fields: `ancestor`, `parent`, `content`, `id`, `created`, `creator`, `contributor`, `favourite`, `label`, `lastmodified`, `mention`, `owner`, `space`, `space.key`, `space.title`, `space.type`, `space.category`, `subtype`, `text`, `title`, `siteSearch`, `type`, `watcher`. CQL has no `status`: it never finds drafts, archived content or what is in the trash, so `Pages::pages` leaves those out. Functions: `currentUser()`, `currentSpace()`, `now()`, the starts and ends of a day, week, month and year, `favouriteSpaces()`.
- Each part of a query says yes, no or maybe about a page. One maybe that decides gives `Ask`. Maybe is: a field that isn't loaded, a text that isn't stored, a parent that isn't in the copy, a field or function that Jirst doesn't know, a kind of space other than global and personal, and `contributor` for anyone but who made the page or changed it last.
- A kind that the copy doesn't have, such as comments, counts too: `space = C01` without a `type` asks Confluence until the copy has comments, files and spaces.
- `siteSearch` always asks and gives no hits itself, because Confluence ranks and leaves out. So does `recentlyViewedSpaces()`, because the copy doesn't know what someone opened in the browser.
- In `~`, a text with `AND` and `OR` next to each other without brackets, with `NOT` at the start, or with `~`, `^`, `+` or `-` asks. So does a page that only has another form of the word, also a plural, because that depends on Confluence's dictionary. "French" for "France" and "happiness" for "happy" count as another word: of the second kind 19 pairs were tried, and Confluence found none.
- Dates are in the time zone of the account. A date without a time is the whole day, and other times compare in minutes. The first day of the week comes from who calls, and isn't Jira's.
- In the search box, words together are joined by who calls: `Any` as Confluence does it, or `All`. It ignores accents and capitals, finds plurals, and `AND` goes before `OR`. An operator that nothing follows yet counts as nothing.
- `starting` makes a search in texts fast. Whoever has the words of the copy (C03) fills it in. Without it every text is read. Queries without a text took 20 to 165 ms for 20,000 pages in a debug build (2026-12-27). Queries with a text aren't measured yet, because the store isn't there.
- `compare_cql` asks the test site and a copy the same 60 queries and prints the differences. It waits 30 s after the last write, because CQL lags.

**Help** (`confluence-search-syntax`): every sentence is built, and `as_the_help_page_says` has its examples. `*` or `?` at the start of a word is refused, as the page says.

| Test | Asserts |
|---|---|
| `answers_like_confluence` | each recorded query gives the recorded pages, or asks and gives none that Confluence doesn't |
| `never_answers_what_confluence_refuses` | each recorded refusal is an error or asks |
| `precedence` | `a or b and not c` as Confluence reads it |
| `not_equal_and_empty` | `label != x` finds a page without labels, and asks when the labels aren't loaded |
| `time_zone` | `lastmodified >= startOfDay()` for an account in Tokyo |
| `unknown_field` | `Ask`, with the text unchanged |
| `kinds_that_the_copy_does_not_have` | asks only when such a kind could be in the answer |
| `contributor_before_the_last` | Kim may have made the change before Bob's: `Ask`, with what is known |
| `a_text_that_is_not_stored` | asks, unless its title, its labels or another part of the query decides |
| `error_place` | `label = ` points behind the `=` |
| `phrase_with_a_slash` | `"Dev/Prod"` finds "Dev & Prod" |
| `forms_of_a_word` | another form of a word is never certain |
| `made_in_the_same_second` | the next field of `order by` decides |
| `ids_of_files` | the order of files, pages and folders by `id`, and that `id = 123` isn't the file `att123` |
| `the_same_number_twice` | a space with the number of a page doesn't change what is below that page |
| `narrowing_never_loses_a_page` | what `starting` leaves out isn't in the answer |

### Task 8: A fake Confluence (C09)

**Files:** Create `crates/core/src/fake_wiki.rs`, `crates/core/src/fake_wiki/{pages,saving,lists,comments,files,around,tree,tests}.rs`, `crates/core/src/fake_wiki/documented.txt`, `crates/core/src/fake_wiki/recorded/*.json`, `scripts/record-wiki.py`.

**Public:** `FakeWiki::start() -> FakeWiki`. Each copy acts as one person, and `other_person()` gives the same Confluence for Kim.
- **What is there:** `space`, `page`, `blog`, `folder`, `file`, `comment`, `inline_comment`, `label`, `restrict`, `publish`, `text`. `send(line, body)` does any request as this person without the network.
- **What goes wrong:** `trouble(Trouble)` for the next change, `trouble_at(part, Trouble)` for the next request with that in it, also when it only reads. `arrive_late()` does what got lost before it arrived. `sign_out()`, `sign_in()`, `forbid(operation)`, `plan(Plan::{Free, Paid})`, `on_save(f)`.
- **When:** `before(n, part, f)` and `after(n, part, f)` for someone else's turn around a request, `delay`, and a clock of its own that moves a second per change and with `wait`. `search_lags(time)` counts on that clock.
- **What was asked:** `requests()`, `forget_requests()`. `answer_with(line, status, json)` for a request that the fake doesn't know.

**Behaviour:** it answers as the real one was measured to:
- Resolving a comment leaves its place in the list.
- A restriction that would lock out the caller is refused, and `read` for someone takes their `update` away.
- 404 in the new API and 403 in the old one after `sign_out`, also in the middle of a list.
- 409 for a wrong version, 200 without a new version for the same body, 400 for a title that exists, 400 for an unknown node, dropped attributes, the changes of the table on saving.
- `sort=-modified-date` that doesn't move for a label or a move; search that lags behind by a time that the test chooses.
- Trash, archive with a task, copy with a task, drafts, live docs, `annotation` marks for new inline comments, 302 for files to another port that checks that no login comes along.
- `Trouble::{Refuse, DoAndAnswer, LoseBefore, LoseAfter}` as in `fake_jira`, plus `SlowDown`.
- A request that isn't in the documentation gives a failing test, not a 404. `documented.txt` has every address of both APIs with what can be in its query. The thread that answers can't fail a test, so it keeps what was wrong and the last copy of the `FakeWiki` panics with it. Addresses that Atlassian marks as going away fail too, and so does a documented question that the fake doesn't work out (`worked_out` in `fake_wiki.rs`).

**Tests:** `recorded/` has the requests and answers of the test site, one file per subject, and a test sends each to the fake and compares: everything that was recorded is there, and nothing else. What the test site can't do comes from the documentation and has its own tests: restrictions, archiving, a second person.

**Left out, with the block that adds it when it needs more than `answer_with`:** making and changing a space, templates, conversion, views, searching people, and a database after someone opened it. Also what Confluence does by itself in a browser: merging what is published into a draft (the fake leaves the draft as it was), and the 30 seconds after which a live doc is published. A `GET` right after a `PUT` always has the new version, while the site was sometimes one behind. Groups have no members, so a page for a group is hidden from everyone who isn't on its list. Archiving a page moves its children up: the help says that those left behind get a new parent, and nobody measured which.

### Task 9: Write a page as a file (C10)

**Files:** Create `crates/core/src/wiki/export.rs`, `crates/core/src/wiki/export/{html,word,markdown,pdf,tests}.rs` and `styles.css` there. Modify `adf/markdown.rs`.

**Public:** `Pack { site, pages: Vec<ExportPage { id, space, title, level, doc, macros, files, comments }>, options, links, bytes }`; `html(&Pack, put)`, `markdown(&Pack, put)`, `word(&Pack, out)`, `pdf(&Pack, to, browser, stop)`, which all give a `Report { too_wide, left_out }`; `in_folder(folder)`, a `put` that writes in a folder; `find_browser() -> Option<PathBuf>`; `clean_up()`; `Options { contents, page_break, paper, landscape, comments }`.

- `put` gets the path and the bytes of each file, so the same export goes in a folder or a zip. An error from it stops the export.
- `macros` has what each macro shows, next to the macro itself as `adf::read` gives it, because not every macro has an id. That of a chart or drawing is a picture with a media id of its own.
- `bytes` gives a file by its media id, and a picture on another site by its address. It is asked when a file is written, so that the pictures of 300 pages are never in memory together. For Word it is asked twice, and a picture that is gone the second time is in `left_out`.
- For C46: Word through `files::write_whole`, a zip with its own `put`, `clean_up()` at the start of the app, and a page without its text as a page with that as its only line.

**Behaviour**
- One HTML writer for all of ADF: layouts as columns, panels with a sign, expands open, tables with their widths and colours, code, charts and drawings as pictures, macros as the result that was handed over. The result of a macro in a line becomes one line, with code and cards in it. Every text is escaped, and an address with another scheme than `http`, `https` or `mailto` becomes text. A colour only counts when it is `#` with hex or a name. The file has a policy that allows no scripts and fetches nothing.
- What isn't there has a note in the file and a line in `left_out`: a macro without a result, a file without bytes, a synced text. A picture on another site without bytes becomes a link, so opening the file asks nothing of that site.
- HTML and Markdown have a file per page next to each other, their files in `files`, and with several pages an `index`. Word and PDF have all pages in one file.
- Word: that HTML in a `.doc` with pictures inside, which is what Confluence's own export is too. The parts are those of a mail. Columns are a table there. Seen in Word on 2026-12-27: it takes no second class, puts a bullet before each item of a list whatever the style says, makes one of two tables with nothing between them, and starts a list from 0 at 1.
- PDF: Edge or Chrome with `--headless --print-to-pdf` and a profile folder of its own that is deleted afterwards. It needs no network. A limit of 60 seconds plus 1 per page, after which the process and its children are stopped. Without a browser: "Install Edge or Chrome, or export HTML and print it". The folder can only be read by this person, and `clean_up` deletes one that stayed after a crash and is older than a day.
- Several pages in one file: a list of contents, headings one level deeper per level of the tree, links between the pages work. A wide table gets smaller letters, down to 6 points, and then the page is in `too_wide`, for the advice to choose landscape. How wide a table is, is guessed from its longest words.
- Markdown goes through `adf::to_file`, next to `to_markdown`, which gives nothing when something would get lost. Pictures are in a folder next to it. Panels are quotes, merged cells are empty cells, colours are gone. A link to a heading goes to the wrong one when the result of a macro above it has a heading with the same words, or a cell of a table has. Not tried: what GitHub makes of a heading with a line break.
- Names of files go through `files::safe_name`, two equal titles get a number, also when only the capitals or the way an accent is written differ.
- Seen on 2026-12-27: Edge made a PDF of two pages in 1.6 s with `--headless --no-first-run --user-data-dir --no-pdf-header-footer --print-to-pdf`. Links inside the page and letters such as é, 日 and 😀 came along. It writes an error about a pipe to its log although it worked, so go by the file and the exit code.

**Help** (`export-content-to-word-pdf-html-and-xml`, `customize-exports-to-pdf`, `wide-tables-may-be-cut-off-in-pdf-export`), read on 2026-12-27 in a summary, not word by word. Built: contents, sheets, paper, landscape, and headings by their depth in the tree. Left out: a title page, headers, footers, page numbers, margins and style sheets of a space, which an administrator sets in the browser; XML and CSV, which are for moving a whole space; line numbers in code.

| Test | Asserts |
|---|---|
| `scripts_are_text` | `<script>` in a title, a link `javascript:` and an attribute with a quote stay harmless |
| `everything` | `everything.json` and `confluence.json` as HTML and Markdown have every word |
| `links_between_pages` | a link to a page in the same pack goes to its place, one outside to the site |
| `macros`, `anchors_in_results`, `pictures_and_files`, `picture_that_goes_away`, `comments_are_a_choice` | results, one inside itself, what is missing and is named, and one copy of each file |
| `an_error_stops_it` | nothing is written after a full disk |
| `tables`, `wide_tables`, `room_of_a_cell`, `tables_and_columns_in_word` | heads, merged cells, numbers, smaller letters and when landscape helps |
| `markdown_reads_back`, `list_of_pages_in_markdown`, `heading_with_the_words_of_the_title` | text that looks like html or Markdown stays text, and links go to the right heading |
| `browser_hangs`, `no_browser`, `old_folders_go` | a program that never ends is stopped, also by the person; no process and no folder stays |
| `strange_titles` | `CON`, `a/b`, 300 letters and an emoji give files on Windows |
| `on_windows` | Edge makes a PDF with two pages, letters outside ASCII and a picture. Also runs with Chrome elsewhere |

### Task 10: Read Word, HTML and Markdown (C11)

**Files:** Create `crates/core/src/wiki/import.rs`, `crates/core/src/wiki/import/{docx,html,folder,tests}.rs`. Modify `crates/core/Cargo.toml`, `editor/html.rs`, `editor/paste.rs`, `adf/markdown.rs`. New: `zip` with only deflate, `quick-xml` and `encoding_rs`. The last two were in the lock file.

**Public:** `read(path) -> Result<Vec<Imported { title, doc, files: Vec<(name, Arc<bytes>)>, children, left_out: Vec<String> }>, ImportError>`, and `read_many(paths)` for at most 30 at once, where a bad file doesn't stop the others.

In `doc` a picture is `media` with `type: file` and its name in `files` as `id`. `edits::new_ids` can put the real ids there after the upload. A picture on the web stays `external`.

**Behaviour**
- `.docx` with `zip` and `quick-xml`: headings, lists by their numbering, tables with merged cells, bold, italic, underline, strike, colours, links, pictures, line and page breaks (a rule), footnotes and endnotes at the end. Shapes, charts, diagrams and equations leave a note with their words in the text and a line in `left_out`. It becomes html first, so lists, cells and marks go through the same code as the rest. Styles are found by their name, which is English in every language of Word.
- Also a line in `left_out`: comments, hidden text, the table of contents, headers and footers, numbers in front of headings, a table in a table (its words stay). Text that was removed with "Track changes" isn't imported.
- HTML through `editor::from_html_file`, next to `from_html` for pasting: it also takes colours, pictures and the title. Pictures come from its folder, never from outside it. A zip or folder of HTML and Markdown files gives a page per file, with folders as parents. `index` and `readme` are the page of their folder.
- **Confluence's own export has no folders.** All pages are next to each other, and the breadcrumbs in each name its parent. `index.html` has the order, and isn't a page itself. An export is recognised by `breadcrumbs`, `main-content` and `title-heading` together, because websites have the first two as well. `left_out` names the list that was taken out. Not checked against a real export: the test data is made after its known shape.
- Markdown through `adf::from_file`, next to `from_markdown` for typing: tables, tasks, pictures, reference links, front matter and html count there, a new line inside a paragraph is a space, and it can be longer than 32,767 characters.
- The title is that of the file (`<title>`, the style "Title"), or else the heading it starts with, or else its first large heading, or else its name.
- Limits from the help: 100 MB per file, 30 files at once. In a zip or folder: at most 10,000 files and 1 GB unpacked, no path outside its folder, no symbolic links. XML without external entities. Of the texts and pictures, 150 MB stays in memory, for all files of one `read_many` together. Pictures above that are left out by name. One page has at most 8 MB of HTML or 50 MB of Word's XML.
- Pictures of a kind that Confluence can't show, such as `.emf`, leave their name in the text.

**Help** (`import-content-into-confluence-cloud`, `import-data-from-html-to-confluence`), read on 2026-12-27 in a summary, not word by word. It now names 5 MB per document and 100 MB with attachments, and 50 MB together with 10 MB each for several files. Jirst takes 100 MB per file, because the limit that counts is that of a page. Left out: Google Docs, OneDrive and Notion, which need an account there. A Notion export as HTML or Markdown works as such, also as a zip in a zip. Making a space from a zip is for C46.

Left out: Word files in a zip or folder (they are named), links between the imported pages (counted), the background of cells, and widths.

| Test | Asserts |
|---|---|
| `word_file` | a file from Word with the parts that people use most, checked in as a test file |
| `rest_of_word`, `links_in_word` | comments, endnotes, charts, diagrams, highlight, signs of special fonts, numbers in front of headings, rows that start later, long titles, and the part of an address behind `#` |
| `what_word_hides` | fields, tracked changes, hidden text, styles based on others |
| `merged_cells` | merged both ways, a row without cells of its own, a table in a table |
| `zip_bomb` | stops at the limit with a message, also when the zip lies about sizes |
| `bomb_memory` | memory stays below 200 MB. It measures the whole program, so it's ignored: run it by itself |
| `path_out_of_the_zip` | `../../x` is left out, also for pictures and links on disk |
| `broken_file` | an error with words, never a crash. Also a `.doc` renamed to `.docx` |
| `nested_lists` | three levels, numbers that start at 4, and that go on after a paragraph |
| `html_file`, `markdown_file`, `folder_of_files`, `export_of_confluence` | text, pictures, titles, the tree, and what is left out |
| `folded_lines_and_html_in_markdown`, `tag_in_a_title` | what differs from typed and pasted text, and that pasting stays as it was |
| `website_with_breadcrumbs`, `parts_of_a_zip` | no page is lost next to an export, and one bad part doesn't stop the others |
| `picture_ids_can_be_replaced` | `edits::new_ids` finds the pictures |
| `many_at_once` | 31 are refused, and one bad file doesn't stop the others |

### Task 11: Databases without a screen (C12)

**Files:** Create `crates/core/src/wiki/databases.rs`, `crates/core/src/wiki/databases/{read,view,sums,export,tests}.rs`.

**Public:** `Database::read(fields, entries, names)` with the JSON of the API, and `Database { fields, has_fields, entries, unread, unread_fields, names }`; `Field { id, name, kind, options, format }`; `Value`; `Ref`, what a cell points to; `View { name, layout: Layout::{Table, Cards, Board, Calendar, Timeline}, filters: Filter, sorts, order, hidden, widths, sums, cover, group }`; `View::apply(&Database, zone) -> Shown { fields, entries, sums, left_out, unsure, unread }`; `Test::all(kind)`, `SumKind::all(kind)` and `can_sort(kind)` for the menus; `csv`, `html`; `sum(kind, values)`.

**Behaviour**
- Reads all 18 field types in confluence.md, and keeps a type it doesn't know as `Unknown` with its text. A looked-up field that comes as `null` is `Hidden`, shows "Open in Confluence to see this" and never counts as empty. A list with one unreadable part is unreadable as a whole. An unticked checkbox is "No" and not empty, as in Confluence.
- An entry that comes twice, because pages overlap while someone changes the database, is there once with its last values. One that can't be read counts in `unread`, so the screen can say that it is missing.
- Without fields the entries still work, with "Field 1" and the kinds that the entries give. `has_fields` is false then, and no view says that a field is gone.
- Filters are groups of "all" or "any" inside each other. The operators per type are those of Confluence, seen in the browser: is, is not, contains, doesn't contain, is empty, isn't empty, and for numbers and dates less, at most, more, at least. For tags and people "is" means exactly these, and "contains" at least one of them. "Is not" and "doesn't contain" also show empty entries. A file is only empty or not. A rule that isn't finished does nothing.
- A filter or sort on a field that is gone or of another kind now is left out and named in `left_out`. So the view keeps the name of the field next to its id. The same goes for the picture of cards, which is a field with files, and for the field of a board, calendar or timeline.
- An entry whose filter depends on something unknown, such as a person without a name in the copy, isn't shown and counts in `unsure`.
- Sorting on several fields. Numbers as numbers, dates as dates, "Item 2" before "Item 10", tags in the order of their options, several links or people by the one that comes first in the alphabet. What is unknown and then what is empty come last in both directions.
- Sums: count, unique, empty, percent empty, and for numbers sum, average, smallest, largest, over the entries that are shown. Two cells with the same tags in another order are one unique value. A number that can't be read makes a sum "Unknown".
- CSV through `query::write_table`, with its protection against formulas. Numbers go in as they are stored, links with their address. HTML as a table, for a file and for the clipboard, with the same protection. Both have what the view shows. An empty view gives everything.

**Help** (`filter-your-data`, `sort-fields`, `perform-simple-calculations-on-your-data`, `export-your-database-data`): built, apart from the buttons, which are for C40. Left out: PDF, because someone can print the HTML; the calculations in an exported file, because the help doesn't say that Confluence does that.

Tests: `every_test` has one line per operator and type; `null_is_not_empty`; `field_is_gone`; `formula_in_csv`; `ten_thousand_entries` filtered, sorted and summed in 100 ms, in a release build. Measured in WSL on 2026-12-27: 24.137688ms.

### Task 12: Templates without a screen (C13)

**Files:** Create `crates/core/src/wiki/templates.rs`, `crates/core/src/wiki/templates/{storage,built_in,tests}.rs`, `recorded.json`.

**Public:** `Template { id, name, about, labels, from: From::{Space(id), Site, Blueprint}, variables: Vec<Variable { name, kind: Kind::{Line, Lines, Choice(Vec<String>)} }>, storage }`; `read(json) -> Option<Listed { templates, unreadable }>`; `keys(&Template)`, `ask_words(keys)`, `heard(keys, adf)`; `fill(&Template, &Filling { answers, words, today, me }) -> Result<String, Unreadable>`; `title(pattern, today, space_name, space_key)`.

**The way to a page:** `keys` of the template, 500 at a time through `ask_words`, that text to `convert/async/atlas_doc_format`, `heard` for the words, which can be kept. Then `fill`, and its text to the same address. A template of someone's own has no keys and goes straight to `fill`.

**Behaviour**
- Reads `at:declarations` and `at:var` with `quick-xml`. The same name is asked once and filled in everywhere, and its first declaration counts. A variable that isn't in the text isn't asked. An answer is escaped before it goes into the storage format, and characters that XML doesn't allow are left out, because one of them spoils the page. A line break in an answer of several lines becomes `<br/>`, and a space inside a setting of a macro or an instruction. Names and options are read with the entities of HTML, because Confluence writes `é` as `&eacute;`.
- Everything else in the storage format stays as it was, letter for letter.
- `at:i18n` keys get the text from the answer of Confluence when it gives one, and otherwise the last part of the key that says something, as words. Words with `at:rawxhtml` can have markup, so they are asked first and put in before the conversion. Left to the conversion of the page, `<a href=...>` would be readable on it. Some Dutch words of Confluence are broken: those lose their tags and keep their text.
- Instructions are `ac:placeholder`, and the conversion makes ADF placeholders of them.
- What a blueprint fills in itself: today, who makes the page, and an empty place for the list of articles with the same labels, because the template doesn't say which labels. Only a variable with `at:rawxhtml` is one of these, so someone's own variable with that name is asked.
- Left out of the list: 147 of the 286, the pages with an overview that a blueprint puts above its pages, and "Share a link". Only Confluence can fill those. A name or description that is only a key gets words or stays empty, but only when it comes with Confluence.
- Some emoji in templates are written as `\uD83D\uDCCB`. They become the emoji. Comments in the storage format go, because the conversion makes a block of them that it can't read.
- `title` knows `@currentDate`, `@spaceName` and `@spaceKey`. The date is `2026-12-27`, as Confluence writes it.

**Help** (`create-a-template`, `create-a-global-template`), sentence by sentence: variables of three kinds, one name in several places, instructions and labels are built. The size of a field of several lines is left out, because our fields grow. Making and changing templates, their description and who may do that is C43. "No pictures or files in templates" is a rule of Confluence, and C43 says so when someone tries.

| Test | Asserts |
|---|---|
| `recorded_blueprints` | eleven well-known ones of the test site come out without leftovers of `at:`. No request tells which are used most |
| `escaping` | the answer `<b>&"` is that text on the page |
| `one_name_three_places` | asked once, filled three times |
| `choice_without_answer` | the first choice, as in Confluence |
| `plain_in_a_setting` | no tags inside a setting of a macro |
| `own_variable_with_a_known_name` | it is asked |
| `words_of_confluence` | known, unknown, with markup and with broken markup |
| `emoji_and_comments` | also an emoji of several parts, and half of one stays as it is |
| `one_broken_template` | the others are read, and it is counted, not gone |
| `recorded_own_template` | accents in names and options, and a name with a dot stays |
| `every_kind_of_entity` | Greek letters, numbers, and what only looks like an entity |
| `plain_in_an_instruction` | a space for a line break |
| `list_without_a_name` | its options don't go to another list |
| `title_of_a_button` | each word once, also when the name of a space has one in it |

### Task 13: Keeping the copy right (C14)

**Files:** Create `crates/core/src/wiki/{sync,calls}.rs`, `crates/core/src/wiki/calls/{lists,content,comments,files,spaces,tasks,people}.rs`, `crates/core/src/wiki/sync/{first,changes,compare,extras,comments}.rs`, `crates/core/src/wiki/store/{progress,tasks}.rs`, `crates/core/examples/copy_wiki.rs`, `crates/app/src/wiki/copy.rs`. Modify `crates/core/src/sync.rs` only to start and stop it, to pass on `focused` and to pass its events along.

**Public:** `WikiSync::{start, look, ask, stop}`, which `SyncHandle::wiki()` gives; `WikiCommand::{Focus, Open(id), Watch(space), Now, Tasks, CopyAgain { loses_drafts }}`; `WikiEvent::{Tree(space), Changed(Vec<id>), Gone(Vec<id>), CantOpen(id, Asked), Spaces, Tasks, People, Progress { texts, of }, ExtrasComplete, Problem(Option<String>), Unreadable { loses_drafts }, NeedsUpdate, SignIn}`, which come as `SyncEvent::Wiki`; `Store::{is_copied, texts_complete, extras_complete, tasks, find_files}`; `calls/` with one file per feature, where later blocks add theirs; `WikiAsk::ask(call) -> Result<T, Asked>`, the one way for a screen to ask something. It does the login check of 401, 403 and 404 for everyone, so no other block writes its own.

**How it is built:** sync is a list of parts (`Part`), each with the moment it is due. The first one in the list that is due goes. A part that fails waits by itself, 5 to 60 seconds without a connection and otherwise 5 minutes, and the others go on. Between two requests of a long list the open page and the changes go first. After a 429 the same request goes again, so a long list doesn't start from the beginning. A new part is a line in `Part` and in `work`.

**Behaviour**
- **First copy:** spaces, then all pages (`status` current and archived, 250 per request, no text), blog posts, and by CQL folders, whiteboards, databases, smart links and slides. This is the comparison below, on an empty copy. The lists are read with `sort=id`, so nothing slips from one page to another. Pages of all spaces come mixed, so the trees grow together, and `Store::is_copied` says when all of them are whole. A space that someone opens meanwhile goes in between, whole. Then the texts, the last changed first, 100 ids per request.
- **Which texts are missing follows from the copy:** each page whose stored text has another version than the page. So a restart goes on where it was, and a change that a round missed heals by itself. It gets the newest 20,000, and everything that this person opened, starred, or has in a space that they starred. When Confluence can't give 100 at once, it asks for a quarter of them, down to one, which is then left out until that page changes, or for an hour.
- **Changes:** every 15 s focused and 60 s in the background: the first 50 of pages, blog posts, footer and inline comments and files by `-modified-date`, further back until the last one of a request is known with the same version. The last one, because someone can have opened the first already. The text and everything around it follow. A new comment on words brings the text of its page too, because its mark comes without a new version. The table `text_again` remembers that until the text came, also over a restart.
- **Files:** name, page and version of all files, by `-modified-date` as the rest, so that search finds them (`find_files`). The whole list is compared every hour, so a file deleted elsewhere goes. Their bytes come when someone looks at them.
- **Comparison of comments:** the lists of inline and footer comments without their texts, every 10 minutes, as for pages. It finds what was resolved, reopened or deleted, because none of those moves a comment in the list. The first time the texts come along. Those on a page in the archive or the trash are left as they are, because nobody could measure whether the lists have them. The same holds for files.
- **Comparison:** every 10 minutes, the lists without texts for all spaces. It finds moves, renames, new and missing content, and changes that a round missed. Search lags, so something in the tree that it gives another place or title is asked for by its id, at most 50 of them. `Watch(space)` compares one space at once.
- **Removing:** only when all requests of a list came, the last one had no `next`, and `check_sign_in` afterwards says that the login is alive. What is on the list for removal is then asked for once by id: pages and blog posts 200 in a request, and each folder, smart link, whiteboard and database at the address of its kind, because their only list is CQL, which lags. A slide has no address, so it goes when two comparisons in a row miss it. In an archived space it stays, because search never finds anything there. What is in the trash stays, with that status, until it is gone there too. When more than a quarter of the copy goes at once, and more than 50, only what the next comparison also misses goes. The same rule holds for comments and files.
- **Extras:** labels, emoji, likes, stars, who last contributed and page status and restrictions (people and groups, seeing and editing, for the lock in the tree) don't show up as changes. One request per minute goes round over everything in the copy, 200 ids at a time in the order of their ids (the measured search with `expand`). When search can't give 200, it asks for a quarter, down to one, which it then steps over until the next round. A round in which search never answered doesn't count. The open page and what just changed are asked first, three times when search doesn't know them yet. Search never overwrites what Confluence said about the page itself in the last minute. For 20,000 pages the first round takes 100 minutes, and it goes on there after a restart. Until it is done, CQL about a label, a like or a star answers `Ask`, and `Store::extras_complete()` is false. Every list, count and filter on labels, status, stars or restrictions asks that and says "Still reading labels" next to its result.
- **Open(id):** at once, with `include-…` and the comments. A page that isn't in the copy (new, or without a stored text) works the same, whatever its kind. `Changed` follows when it worked, `Gone` after a 404 with a live login, and `CantOpen` with the reason for everything else, after which it tries again by itself. The words for a 404 are "This is gone, or you can't see it".
- A time is the one that Confluence gives, never the clock of the computer. Overlapping by 50 is why no marker is needed.
- **Tasks:** what is assigned to you, and what you made, every 5 minutes and when a screen asks. `calls/tasks.rs` and the table `task` are the one place for them. Its `tasks(Of::{Me, Space, Page, Person})` asks Confluence for what isn't yours, for C42 and the reports of C56.
- **Names of people** come as soon as something has an account id without one, once per start.
- **Categories and rights of a space** come one space per request, last of all, and again every hour. At once for a space that someone looks at.
- 429: the shared wait of `Client`. Confluence waits a second longer, so Jira's own round goes first.
- Someone's rights change: their view shows after the next comparison. Pages that come back are fetched again.
- A space that this person leaves disappears with everything in it, by the same rules as removing. When Confluence as a whole refuses them twice in a row, 10 minutes apart, the copy is emptied. Drafts stay.
- Someone without Confluence has a thread that sleeps and asks again every hour, and no file.
- An own change is written by task 14. Sync doesn't replace a content that has a pending edit with something older: the store skips each older version.
- **A copy that can't be read:** the window says so, with "Copy again". That keeps drafts when the copy can still be emptied. When the file is too broken for that, or doesn't open, they are lost with it, and the question says that. The command carries what the person agreed to, so a yes to the first question never deletes drafts. A screen that holds a `Store::read_only` closes it at `Unreadable { loses_drafts: true }`, because Windows doesn't delete an open file. A file in use or a full disk is no reason to delete anything: sync tries again by itself. A copy from a newer Jirst stays as it is, and the window says to update.
- **Open:** no screen shows `Problem` yet. The sidebar of Confluence (C21) is the place, as the status of Jira is in that of Jira.

**Help** (`view-a-page`, `delete-restore-or-purge-a-page`, `archive-pages`): what counts as gone, archived or in the trash.

| Test | Asserts |
|---|---|
| `dead_login_in_the_middle` | page 3 of 3 of a list gives 404: nothing is removed, and sync stops |
| `dead_login_everywhere` | every list and every question about one thing gives 404 or 403: the same |
| `dead_login_with_empty_lists` | the lists are empty instead, as for what everyone can see: the same, also for comments, files, tasks and the open page |
| `signs_out_once` | `SignIn` comes once |
| `missed_change` | more than 50 pages change while the computer sleeps: all of them come, also when someone opened the newest first |
| `moved_page` | shows at its new place within one comparison, also in another space, without fetching its text again |
| `trashed_parent` | its children move up |
| `archived_isnt_gone` | stays, with that status |
| `restricted_from_now_on` | leaves with its words, comments and files, and comes back with its text |
| `list_changes_while_reading` | a page is changed and one is made between request 1 and 2: nothing is removed |
| `restart_in_the_first_copy` | goes on at the text where it was, and no text is asked twice |
| `restricted_to_a_group` | a lock in the tree for a page that was never opened. Limited for editing only: another sign |
| `status_by_someone_else` | on a page that was never opened, after one round |
| `label_by_someone_else` | shows after one round of extras, and at once on the open page, also when search is behind |
| `extras_of_something_new` | they come although search didn't know the page at first |
| `resolved_by_someone` | a known comment on a page that isn't open is resolved: the copy has it after one comparison, and C41 can tell it. Deleted: gone, and its answers stay |
| `new_comment_on_words` | the text gets its mark without a new version |
| `file_deleted_elsewhere` | gone from search within an hour |
| `file_never_opened` | a file on a page that was never opened is found by name, offline |
| `folder_made_just_now` | a folder that CQL doesn't have yet isn't removed, and one that just moved stays at its new place |
| `label_before_the_first_round` | `extras_complete` is false until the round is done, also after a restart |
| `slow_down` | a 429 for Confluence makes the round of Jira wait too, and the list goes on where it was |
| `without_confluence` | 403 on the first request and a live login: no file and no other request |
| `loses_confluence` | refused once: the copy stays. Twice: only drafts stay |
| `most_of_it_gone` | 80 of 82 pages disappear at once: the second comparison removes them |
| `text_that_fails` | one text that Confluence can't give doesn't keep the others away, and is asked again after an hour |
| `folder_that_fails` | the same for one folder during a comparison |
| `moves_out_of_a_space_that_goes` | a page that moved away before its old space went stays |
| `damaged_file` | "Copy again" first tries to keep the drafts, then says that it can't, and ends in a whole copy |
| `made_by_a_newer_jirst`, `file_in_use` | nothing is deleted. The second goes on by itself |
| `stops_before_the_text_of_a_comment` | a restart between a comment on words and its text |
| `extras_that_fail`, `comment_that_fails` | the same as `text_that_fails` |
| `answer_in_two_parts` | an answer about what is missing that has a `next` removes nothing |
| `opens_something_shared_just_now` | its comments come with their answers |
| `part_that_fails` | says so once, and the rest goes on |
| `older_list_loses` | a list from before an own change doesn't take it back |

`copy_wiki` prints the times for the test site. The targets with 20,000 pages are measured against the fake with 100 ms per request, by the ignored test `twenty_thousand_pages`. On a busy computer, 2026-12-27: the tree after 14 to 20 s, 4,000 to 7,000 texts in 30 s, which is at most 160 s for all of them, and a comparison in 12 to 18 s. The test site, with 131 pages, is whole after 5 s.

### Task 14: The queue and publishing (C15)

**Files:** Create `crates/core/src/wiki/{edits,publish}.rs`, `crates/core/src/wiki/edits/{send,lost,rename}.rs`, `crates/core/src/wiki/publish/store.rs`, `crates/core/src/wiki/store/edits.rs` (the rows of the queue), `crates/core/src/wiki/merge/browser.rs`, `crates/core/src/wiki/calls/pages.rs`. The queue of Jira stays as it is: only the names of the states are the same.

**Public:** `WikiEdit { id, content, step: name, about, data, state, made, next_try }`, with `WikiState::{Waiting, Sending, Asks, Conflict, Unsure, Refused(Why)}`. On `Store`: `publish(content, message, now)`, `rename(content, to, now)`, `edits`, `edit`, `retry`, `drop_edit`, `restore_and_publish`, `shown(content)` (the text and title with what waits), `conflict(content)` with `solve(content, merge)`, `browser_changes(edit)` with `answer_browser(edit, BrowserAnswer::{Mine, Take(merge)}, now)`, `remarks(content)` with `clear_remarks`. `WikiCommand::Send` after each of these that changes something. `WikiEvent::{Edits, CommentsLost(page, marks)}`.

**Adding a kind of change:** a line in `STEPS` (`edits.rs`) with a name that never changes and a `Step`, one file each. `Store::add_edit(content, (step, about), data, now)` puts one in the queue. `Step::send` does it with `WikiSyncer::write`, which remembers that it may have arrived. `Step::arrived` says after a lost answer `Yes`, `No` (and it can't come any more, so it goes again at once), `NotYet` (it goes again after two minutes) or `Unknown` (the person has to say). `Step::after` gets the page again when Confluence has it. `Step::replace` lets a change take the place of an earlier one. A change that shows without being a text has `Step::lay`, `lay_space` or `lay_text`, and goes in with `Store::set` (`edits/around.rs`), which gives its `Undo`. `arrived` and `after` then work by themselves for what is on the page.

**Behaviour**
- One queue, in order per content. Content that Confluence doesn't have yet waits. Other content goes on. A page below one that isn't made yet waits for it, see task 15.
- An edit that someone has to look at, so also one that was refused, holds up the later ones of that content. A text must never go before the restriction that it waited for.
- A 5xx on one page waits longer each time, from 5 seconds to 5 minutes, and the others go on. Without a connection nothing counts as an attempt.
- Sync stores a text through `take_texts`, which has the layers follow in the same transaction. `change_layers` gives the text that a request was based on as `site` while that request is under way, so nobody has to think of it.
- **Publish** works on the layers of C07. The states below are `Progress` in `publish.rs`, stored with the edit.

**Publishing is a row of stored states,** each written before its request, so that a restart, a lost answer and a normal answer go the same way:
1. **Look.** Fetch title, text and version, and with `get-draft=true` what someone has in the browser. The version becomes the bottom layer, and `follow`, **also when the number is the same,** because a new inline comment puts its mark in the text without a new version. When this publish is in conflict nothing is sent, and it asks.
2. **Ask,** when the browser has changes that aren't published. State "asks", with the page in the list of waiting changes, so it also works when the page isn't open. "Look at them", "Take them along", "Publish mine". Nothing says which version those changes started from. So for each block that differs: when the browser's is the same as that block in an earlier version, it is old, and it counts as the published one. If I changed that block too, mine stays. Otherwise it is a question, with both. A block that only the browser has, and no earlier version, is added. **A block that is published and isn't in them is a question, never a removal.** The result becomes the text of the publish layer, and `follow` brings it to the draft and the editor. "Publish mine" says that their text goes, and offers "Copy their text". The answer holds for the changes that were shown and for more typing by the same person in the next ten minutes. After that it asks again. For a live doc this isn't asked: there the published text is the bottom, and Confluence merges.
3. **Send.** Store the fetched text and version, the browser text, and the exact number, title and text that go out. `PUT` with the fetched version plus one, and for a page that was never published version 1. From here until step 5 no new version goes under the layers. A 409 goes back to 1, at most five times, and then waits for the next round. A 409 after an earlier answer got lost goes to 4, because the first request may have arrived late.
4. **Lost answer.** Look in the list of versions for the one after the fetched one, by `createdAt`, also when there are newer ones. By this account, and with the same blocks and words as what went out, after the known list of `adf::same`: that is `made`. Marks and attributes may differ, because Confluence drops those. `arrived` finds out which of them are there, so a change of only formatting isn't lost when this version turns out to be something else. **A version by this account with less in it isn't mine:** it can come from the browser or another computer, while the request never arrived. No newer version: send again after two minutes. Something else: back to 1.
5. **Tidy up,** after an answer and after 4: `arrived(sent, made)`. Then read the text of the version it was based on once more. A comment mark that wasn't in the fetched text came in between, and is put back in the newest version with another `PUT`, which goes under the layers like any version. After **both** answers of step 2, read `get-draft` again. When it still has exactly the text that was shown or taken along, the published text goes over it, because otherwise "Update" in the browser undoes mine. Measured in C09: after publishing the text of the draft, the draft had the added words twice, so it is no longer exactly that text. That counts as the same draft too. When it has more, the page says that someone still has changes on an old version.

**A live doc** can come back with words of others in the same paragraph, so this rule replaces "the same words" of step 4 as well. There a request also arrives on top of later versions, so after a lost answer every version by this account since the fetched one can be it, not only the next. When every word, mark and attribute that I added or changed is in the answer, and what I removed isn't, it has arrived: `kept` is `sent`, and `made` goes under the layers. Otherwise it hasn't: the layer stays with its own `on`, `made` becomes the bottom, and `follow` sends the rest again or asks. If the same thing is missing twice, it stops and says so, also when Confluence itself changed it. Never does the text that was sent go on top of an answer that has more in it.

**Decided while building:**
- "Take them along" compares the blocks at the top of the text. A layout or table that differs is one question.
- Changes in the browser that are exactly an earlier version aren't a question: someone opened the editor and typed nothing. They stay there.
- At most 200 versions are read to see what is old. What is older than that is a question.
- "The same person" is the author that Confluence gives with those changes.
- A page that is in the trash when an answer is missing isn't sent again, because that would bring it back.
- When the same thing is missing twice in a live doc, the publish is refused with "Confluence keeps leaving something out of this text". "Cancel" makes it the draft again.
- Right after a change the site can still give the version before it. An older version than the copy has waits 3 seconds.
- What the page says afterwards is a `Remark`: Confluence changed something, or old changes are still in the browser. They go when someone read them or publishes again.
- Tidying up that is refused, or that fails six times, is left as it is. It counts its own tries, not those from before the text arrived. A comment that can't go back then is on the list "lost its place". Only when Confluence can't even be read six times does nobody hear of it.
- What the browser has after the answer counts as the same text only when each block is one that was shown or published, or has the words of both and nothing else, in the same order. Only what is new since the text that I published on can be there twice. In doubt it stays there, with the remark, and so it does when tidying up stops halfway.
- "Restore and publish" brings a page back once. When it goes to the trash again before the text went out, it asks again.
- Another title takes the place of a rename that was refused or in conflict. Going back to the title that the page has takes that rename away, so what waits behind it goes. A later rename that waited behind it starts from the title that the site has.
- An edit that can't be read is `Refused(Unreadable)`. It holds up only its own page, new texts still come in, and "Cancel" takes it away.
- "Publish" on a page that was never published works without a change too.
- Measured: the first publish gives version 1 a new, later time. So a lost answer there is found like any other.

**A step that isn't a text** (a tick, status, owner, label) works on what the site has when its turn comes. The version that comes out goes under the layers.

**Cancelling a waiting publish** goes through `take_out`, and so does replacing it.

- **Refused:** 400 with an unknown node or a text that is too long, 403 and 404 with a live login: "refused" with the reason, and the draft stays. A dead login: waits, without counting as an attempt.
- The page shows the new text at once, with "Waiting".
- Deleting or trashing a page elsewhere while an edit waits: "This page is in the trash", with "Restore and publish" and "Copy my text".
- **Each step names what it is about:** the page with a label, a task, a person in a list, a field. A later change to exactly that replaces an earlier one that wasn't sent, **only when it is the last waiting change of that content,** and for a publish only when `take_out` allows it. Otherwise it goes behind it: publish, restrict and publish again keep that order, and a secret text never goes before its restriction. Comments and files never replace each other.

**Help** (`edit-content-offline`): conflicts, "keep mine, theirs, or combine". Left out: creating offline is impossible in Confluence and works in Jirst.

| Test | Asserts |
|---|---|
| `both_changed_different_blocks` | published with both, version is theirs plus one |
| `both_changed_one_block` | conflict, nothing sent, draft there |
| `typed_after_publish` | a colleague's new paragraph was merged in while it was sent, and I typed on: publishing the rest keeps that paragraph and doesn't conflict with myself |
| `live_doc_answer_has_their_words` | also in the same paragraph: no question, no draft left, and the second save keeps them |
| `live_doc_they_delete` | Kim deletes a paragraph that I didn't touch, during my save: it stays away after my second save |
| `answer_lost_after` | not twice, no second version |
| `answer_lost_and_someone_published` | theirs stays, merged |
| `dropped_mark` | the fake drops an attribute: message, the draft still has the attribute, and the comparison shows it |
| `changed_by_confluence` | the fake makes a width of 333 into 334: a message, no question, and 333 in the draft |
| `status_during_a_draft` | a new status with unpublished words in the draft: they are still there |
| `typed_on_in_the_same_paragraph` | and a colleague's change was merged into it while it was sent: it asks, and the paragraph is never there twice |
| `request_lost_and_i_delete_elsewhere` | my publish never arrives, and I delete a paragraph in the browser: both are true at the end. The same with a tick by this account |
| `request_lost_and_only_formatting` | I take bold away, the request never arrives, and I set the status in the browser: the bold is gone at the end, or gone in the draft. The same for a changed date, and in a live doc. Other bold that I take away in the browser meanwhile stays away after the next publish |
| `refused_then_shorter` | a text that is too long is refused, and the shorter one goes |
| `late_arrival` | the first request arrives after I looked, and the second gets 409: one version, and what Kim removed since stays away |
| `comment_deleted_while_sending` | no draft with a dead mark |
| `answer_lost_then_kim_edits_and_adds` | and a restart: I type and publish again, and Kim's sentence and paragraph are there |
| `live_doc_same_paragraph` | we both type in it, and Kim adds another one: the second save keeps both |
| `dropped_attribute_and_comment_between` | the draft has the attribute, the site has the mark, also after the next publish |
| `publish_label_delete_publish` | what I deleted after the first publish is gone at the end |
| `two_publishes_one_sentence` | no question about my own words, also with a new picture in both |
| `conflict_before_a_restriction` | publish, restrict, type a secret, publish, and the first is a conflict: the secret isn't in the answer, and in no request before the restriction is there |
| `typed_while_the_answer_comes` | letters between the last store and the answer are in the editor and in the draft |
| `take_along_then_browser_publishes` | my text stays, also with a lost answer and a restart |
| `solved_once` | "Mine" in a conflict, then publish: one version, and it doesn't ask again |
| `old_browser_changes` | they started from version 3, Bob published a very different 4, I take them along: Bob's new paragraph is there or asked about, and so is the sentence that he changed and the browser person never touched |
| `publish_restrict_publish` | all offline: the second text goes last, and not at all when restricting is refused |
| `dead_login` | 404 on `PUT` with a dead login: waits, doesn't say "gone" |
| `comment_while_editing` | draft on version 5, a comment is added on version 5, publish without sync in between: its mark is in what is published |
| `renamed_meanwhile` | a colleague renames, I publish a text: the new title stays. Both rename: a conflict |
| `my_own_rename` | F2 while a draft is open: publishing keeps the new title and doesn't conflict |
| `unpublished_in_the_browser` | the question comes, and each of its answers does what it says |
| `lost_answer_then_a_colleague_deletes` | the site is two versions ahead of my draft, my publish loses its answer, Jirst restarts, a colleague deletes my paragraph: it doesn't come back |
| `publish_mine` | and then someone publishes the old changes in the browser: my text stays. Also with a lost answer and a restart |
| `browser_changed_after_the_answer` | it asks again |
| `comment_between_get_and_put` | its mark is back within the same step. Also with a lost answer and a restart |
| `two_labels_offline` | both, and also two ticks, two comments, and Kim added and Bob removed |
| `signing_out_and_in` | another account never sends the edits of the first |
| `known_words_after_the_answer` | after the answer someone types words that the page already has: they stay in the browser, with the remark |
| `comment_after_many_tries`, `comment_that_cant_go_back` | five errors before the text arrived don't cost a comment its place, and one that can't go back is told |
| `browser_that_cant_be_tidied` | Confluence refuses the new text for the browser: the remark is there |
| `in_the_trash_again` | restored once, in conflict, and in the trash again: it stays there |
| `rename_that_was_stopped`, `two_renames_and_a_stopped_one`, `unreadable_edit` | neither holds up more than it should |

### Task 15: New pages and files (C58)

**Files:** Create `crates/core/src/wiki/edits/{create,files}.rs`, `crates/core/src/wiki/store/new.rs` (the tables of new files and of real ids).

**Public:** the steps `create` and `file`. On `Store`:
- `create(draft, Spot { make: MakeAs::{Page, LiveDoc, BlogPost}, space, parent }, message, now)`. `draft` is a temporary id from `edits::new_id`, whose layers have the text. It is also what publishes a new page again after it was refused, with another title or place.
- `keep_file(name, FileBytes::{Here, Path}, now)`, which gives a mark. A picture with `edits::waiting_id(mark)` as its id is that file, and it goes along with the publish of its text. `new_file(mark)` and `file_bytes(mark)` show it until then.
- `add_file(content, name, FileBytes, now)` for a file without a text.
- `store_editor(content, on, text, now)`, which an open editor uses instead of `layers::store`, because it can still have marks of files that Confluence has by now.
- `real_id(id)`, for a screen that still has a temporary one. `WikiEvent::Made { was, id }` tells it. Everything in `Store` that takes the id of a page that isn't sent yet also takes the old one.

**Behaviour**
- **New pictures and files, on a new page and on an existing one:** first every file, each `fileId` stored when its answer is there, then their ids go into the text, then the text goes. C32, C38 and pictures in comments use this. A new file gets a name that is free on the page ("image 2.png") before it goes, because the same name is refused and would hold up the whole text. The files that were there are stored first, so after a lost answer only a new one with that name and size is it.
- **Create:** first look for the title in the space, because creating twice is refused by its title. With a page of that title by this account, with the same text, and made after the last answer that the site gave before the edit was sent (its time, never this computer's): arrived. Otherwise: "There is a page with this title already", with "Open it" and another title. When this person can't see that page, only another title. Creating with files is a draft in Confluence, then the files, then publishing. When the answer to making that draft gets lost, an empty draft stays on the site that no request can find. That is accepted. A crash in between goes on with the id that was stored before each next step.
- A page or file that waits behind a parent or page that isn't made yet gets the real id when that is there.

**Decided while building:**
- A page whose text is all there is goes in one request. When something else has to be there before the text, such as a file or a restriction, or when its first version has a comment, there is a draft first. That follows from what is in the queue between `create` and the publish, so C26 and C34 have nothing to do for it but put their edit before the publish.
- **A live doc can't be a draft in Confluence** (measured): it is there at once, with a made-up title. So with files it is made with its title and no text, and the text is its second version.
- After a lost answer it isn't looked for by its title, because someone can have given it another one. It is what this person made in that space after the newest thing that was there before, also in the trash, with this text as its first version.
- **Confluence compares names of files without capitals, and doesn't refuse one with other capitals: the new file takes the place of the old one, without a word** (measured). So a free name is one that differs in more than capitals. Between looking and sending, a second of a colleague is left in which that can still happen. Their file is a version then, and not lost.
- Titles are compared without capitals too. A page and a blog post can share one (measured), unlike what the first version of the fake thought.
- A picture that is cut from the text before it went takes its file out of the queue. The same mark on another page is a file of its own there, because Confluence shows a file only on its own page. Taking back the edit of a file puts its name in the place of the picture, and the text goes.
- The bytes are in the copy of Confluence itself (up to 100 MB, larger ones stay on the disk), and not next to those of Jira: that file lets go of everything that no edit of Jira names.
- Files that no text and no edit names go at a start, when they are a day old.
- A picture without a size gets its own when its file is there. Confluence does the same, and that looked like a change: in a live doc the picture came twice (seen on the test site).
- **Another place, when Confluence has a draft of it already** (`create` again, after a file or the publish was refused or taken back): the place goes along with the publish, and the draft moves there right before its text does, so the text is never public at the old place. It is compared once more in the transaction that marks the publish as sent, and a next publish takes it over, whatever stands in between. Confluence can't move a draft of a blog post (measured), give a live doc back that is there already, or turn one kind into another. Then `create` gives `NotNow::HasPlace`, and with a place below a page that isn't published `NotNow::AboveIsNew`. When someone deleted that draft in the browser, the publish is refused with `Gone`, and the text stays here.
- Right before the request that makes a page, its place, text and what waits behind it are read again, in the transaction that marks it as sent. So a place that is corrected just before that counts.
- A page below one that nobody published is refused with `AboveIsNew`, also when the one above is a draft in Confluence. It goes by itself once the one above is published, here or in the browser.
- "Copy again", and a space that goes from the copy, keep the row of a draft in Confluence that this person writes on, because no list has it. While the copy doesn't know the home page of a space, `create` without a page above gives `NotNow::NoPlace` for such a draft.
- `TitleTaken` also comes after another title for a page that exists.
- **Left for others:** sending on a thread of its own with progress (C32): until then sync of Confluence stands still while a file goes out, and stops at once when Jirst does. A file that isn't a picture has to be in a `mediaGroup` (C38), because Confluence makes that of it, and a `mediaSingle` would count as changed by Confluence. Pictures in a comment (C30) can use `store::fill_in` for their text. Folders and smart links are for C35.

| Test | Asserts |
|---|---|
| `create_lost_after` | one page |
| `title_exists` | refused, with the draft. After another title it goes |
| `power_cut_between_steps` | for each step of creating with two files: start again, one page, two files |
| `same_name` | `image.png` on a page that has another `image.png`: published with both, also after a lost answer |
| `two_pictures_on_an_old_page` | a crash after each step: two files, one version |
| `child_of_a_new_page` | both made offline: both arrive, in order. Also when the one above has trouble or a file, and it says so when that one isn't published at all |
| `arrives_late`, `lost_and_changed` | one page when the first request arrives after all, and when someone renamed, changed or trashed it before Jirst looked |
| `typed_on_while_lost` | nothing twice, nothing lost |
| `title_taken_meanwhile` | also by a page that this person can't see. Taken back, it is a draft again |
| `restricted_before_its_text` | the secret isn't in a request before the restriction |
| `name_taken_meanwhile` | another name, and one file after a late first request |
| `unreadable_new_page_and_file` | an edit that is damaged in the copy never goes out, and taking it back leaves a text that can |
| `another_place_for_a_draft`, `no_other_place` | published at the new place and nowhere before, also when the answer to the move gets lost; says so when Confluence can't |
| `another_place_just_before_it_goes` | the last choice counts, with and without a picture |
| `another_place_for_a_publish`, `same_place_while_lost` | the last choice counts, also at the first request of the publish and with an edit between two of them; the same place is no other place |
| `copy_again_and_a_child`, `child_of_a_draft_that_is_published_after_all` | the child waits for the one above, and goes when that is published |
| `draft_outlives_its_space` | its row stays |
| `file_and_in_the_trash_again` | "Restore and publish" is about once |
| `picture_that_was_cut`, `picture_that_is_refused`, `picture_from_another_page` | see above |
| `picture_without_a_size` | nothing is left in the draft, and one picture, also in a live doc |
| `editor_still_has_the_mark` | typing goes on in the open editor, with the old id and the mark: no question and no second file |
| `file_on_the_disk`, `file_without_a_text`, `file_of_a_page_in_the_trash` | says that the file changed; goes without a new version; restores and goes |
| `real_id_takes_over`, `new_content_is_everywhere` | no temporary id is left, and a new table that has one makes the test fail |

## Five cases that must not go wrong

1. A page of 400 blocks is open in the editor for a day. Meanwhile three people publish it, one renames it and one moves it. "Publish" gives one version with everything, under the new title, at the new place.
2. Confluence is down for an hour and gives 500, 404 and empty lists in turn. Afterwards the copy, the drafts and the waiting changes are as they were.
3. Two copies of Jirst run on two computers with the same account and the same page. Neither overwrites the other.
4. A page has a macro of an app that Jirst never saw. After ten edits around it, its JSON is what it was, apart from what Confluence itself adds.
5. The computer goes to sleep during "Publish" and wakes up on another network with an expired login. After signing in, the text arrives once.
