# Confluence: finding and reading implementation plan

**Goal:** Everything you look for or read in Confluence opens in Jirst, at once and also without a connection.

**Architecture:** Screens on the store and the reading view of [plan 40](2026-12-27-40-confluence-foundation.md). Each screen is a file in `crates/app/src/wiki/` with one line in `screens.rs`, `commands.rs` and `keys.rs`. Macros are worked out in the core and drawn by the app.

**Spec:** [2026-12-27-parts-6-7-8-confluence-design.md](../specs/2026-12-27-parts-6-7-8-confluence-design.md). Each task is one block in [confluence-blocks.md](../../confluence-blocks.md).

The global constraints of plan 40 hold here. What Confluence really does is in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md).

## Review focus

1. You read a page and someone publishes it. What you read stays where it is. (Task 2)
2. A page that you may no longer see leaves the screen, the side panel, the palette and the macros of other pages. (Tasks 1 to 4)
3. A macro includes a page that includes the first one. (Task 11)
4. A page says it is something else than it is: a link with the text of another address, a web page in a frame, a file with a false type. (Tasks 8, 12 and 14)

---

### Task 1: The content tree (C16)

**Files:** Create `crates/app/src/wiki/{tree,tree_view,hover}.rs`.

**Public:** `TreeView` on `Shell::wiki.tree`, with `space()`, `order()`, `set_order(Order::{Tree, Visits, Changed, Title})` and `reveal(id)`. It opens content with `Shell::go`. `tree::Tree` is the same without a screen. `ROW_ACTIONS` in `tree_view.rs` is the menu of a row, one line per feature. `hover::card(about)` with `About::read(store, id)`, used by later screens. `WikiCopy::{read, read_soon}` reads the copy, on this thread or another.

**Behaviour**
- A virtual list in the sidebar with the open space on top: name, star and menu. Pressing the star shows at once and goes to Confluence through the queue, also from the palette. `+` came with C29. Rows have the emoji or an icon of their kind, "Draft", "Live doc" for the reader's ear, and a lock when restricted.
- What is open stays open per space, also after a restart. Opening a page shows its row and opens what is above it.
- Right opens or goes in, Left closes or goes to the parent, letters jump to a title, Home and End.
- The orders "My visits", "Last updated" and "Title, A to Z" are flat lists. Numbers and signs come first in the last one. The choice is remembered per space.
- "Search by title" filters while you type, with the words joined by OR as in Confluence, and with the parents of each hit in grey. The syntax of the search box works here too (`words` of C08).
- After half a second on a row: title, who changed it and when, owner, "Edit" and "Star". A setting turns it off.
- Archived content is behind "Archived" at the bottom. What is in the trash isn't in the tree: it has the screen `Trash`.
- The menu of a row has what a later block adds through `row_actions`, a list with one line per feature. This block has "Open", "Open in side panel", "Open behind side panel", "Copy link" and "Open in browser". Alt and Ctrl with a click or Enter do the same as on a link.

**Decided**
- "Overview" and "Blog" are the first rows. What is below the page that is the overview starts at the top level, or every row of nearly every space would be one level deeper for nothing. Dropping something at the top level means below that page. When this person can't see the overview itself, what is below it still starts at the top.
- What is below something that this person can't see is behind "Other content", which is open at first.
- The tree goes along when another screen opens, and not when sync moves the open page to another space.
- The first time the open space is the one of last time, or else the first by name with a star, or else the first by name. Only a space that someone opens is remembered, and not one that Jirst chose. Another space starts with an empty search. Choosing another one is for the screen "Spaces" (C22) and quick search (C18).
- The last word in the search counts as the start of a word, because someone may still be typing it. Confluence's own rule isn't documented.
- "My visits" keeps its order while it is on the screen. The other lists change with sync, and what someone looks at stays in its place.
- Blog posts aren't in the flat lists. They are behind "Blog".
- In the tree a letter is never a shortcut. Signs such as `/` and `[` are.
- The whole of what a screen reader says is in the name of the row, so nothing is said twice.

**Help**

| In Confluence (`decide-how-you-see-pages-in-a-space`, `keep-content-organized`, `take-quick-action-from-the-page-title`) | Here |
|---|---|
| "Search by title", words joined by OR, and the syntax of the search | Built |
| The views Tree, My visits, Last updated and Title, remembered | Built, per space |
| The card with when it was updated and the owner, and turning it off | Built, with who updated it. "Share" and "watch" aren't on the card in Confluence either |
| Edit and star from the card | Built |
| "More actions" on a row: copy link | Built, with "Open" and "Open in browser" |
| Edit, rename, star, add to shortcuts, copy, move, archive and delete there | Built, the last ones with C35 |
| Dragging, only in the order Tree | Built with C35 |

| Test | Asserts |
|---|---|
| `twenty_thousand` | one space with 20,000 pages opens in 100 ms and draws only what shows |
| `reveal` | open a page five levels deep from the palette: its row is in view |
| `sync_while_open` | a page that comes in above doesn't move the row under the pointer or the focus |
| `moved_away` | the open page moves to another space: the row goes, the page stays and names the new space |
| `loop` | shows once |
| `comes_later_at_once`, `space_comes_later` | a page or space that sync brings after it was opened gets its row |
| `folds_in_place` | a row that opens or closes with the keyboard stays where it is, also with the pointer on another row |
| `keyboard` | the whole tree without a mouse, one Tab stop |
| `beside` | with the keyboard and the menu a page opens in the side panel, the main screen stays, and Escape goes back to the row |
| `spoken` | "Rounding, page, level 2, 3 of 7, closed" |

The test checks what is drawn. The time was measured in a release build: 36 ms to read 17,000 pages, see task 12 of [plan 43](2026-12-27-43-confluence-rest.md).

### Task 2: A page on screen (C17)

**Files:** Create `crates/app/src/wiki/{page,header,outline,side_panel,links}.rs`.

**Public:** `PageView::new(id, Where::{Main, Side}, …)`. What a feature adds to a page is one line in `HEADER`, `ACTIONS`, `BELOW` or `SIDE` in `page.rs`. `Shell::follow_link(link, How::{Here, Side, Behind})` opens any address, `Shell::open_content(id, …)` content by its id. Every `PageView` hears the news of sync through `hear`.

**Behaviour**
- From top to bottom: where it is (breadcrumbs, the middle ones in a menu when narrow), actions, header picture, title with emoji, page status, who changed it and when, text, labels, comments. Blog posts have their date and author.
- From the copy at once. A page without a stored text shows its title and lines that stand for text, and loads it.
- **Someone changed it:** when the top is in view and nothing is selected, the new text comes in quietly. Otherwise a bar "Kim changed this page. Show", and the place stays: the block at the top of the window is found again in the new text.
- "On this page" on the right has the headings, with the one you are at marked. It is there when the page itself has 1,010 pixels, which is the text of 760 with its edges and the column of 220. Below that it is behind a button. The window says too little, because the sidebar and the side panel take from it. The side panel always has the button.
- Going back shows the page where you left it. Opening with `#heading` or a comment scrolls there.
- A link to content opens in Jirst: plain in place, Alt or the menu in the side panel, Ctrl as a stack behind it. A work item opens in the panel of Jira. A link to elsewhere goes to the browser, and when its words are another address, it asks first.
- The side panel shows pages, work items and databases, one at a time, keeps its width, and can become the main screen.
- States: gone or not allowed, in the trash, archived (with the bar of Confluence), draft, offline with the time of the copy, a restricted parent.
- Folder, whiteboard, slides and smart link each have a page: title, who, when, what is below it, and the button to open them. A smart link shows its address.
- Comments are in plan 42, task 6 (C31). The card on a name came with C54. Smart links and embeds are in task 14.

**Decided**
- "Behind" is a queue: what someone opened first comes first when the side panel closes. A page that a work item takes the place of comes back too. "Next (2)" says how many wait: in the side panel, in the panel of a work item, and on the page itself when nothing is at the side. "Open as main screen" shows the next one.
- In a window without room for both, whatever someone opens on the main screen closes the page or work item in front of it, also when that screen was open already. Only the switch between Jira and Confluence brings it back.
- The side panel and the work item panel are the same place with one width, so it is remembered as one.
- A link in the side panel goes on in it, with its own "Back". Alt+Left goes back there while the keyboard is in it.
- A comment puts its mark in the text without a new version. That comes in at once, also while someone reads, because no words move.
- A link to an older version opens it in the history (C33). An old address with a title that the copy doesn't have goes to the browser. `/overview` opens the home page.
- A page counts as visited when it is on the screen for half a second, each time.
- The palette is about the page that someone reads: the one at the side when the keyboard is there or when it covers the other.
- Only the pages on the screen follow the news of sync. The others read the copy when they come back, but one that is gone loses its text at once.
- Sync keeps one page fresh, the one at the side. A main page without anything to read goes first, and one that didn't come gets its turn when the other works again.
- The menu of a breadcrumb or a row in a folder copies the address of its own kind. `viewpage.action` gives 403 for a folder and a smart link.
- A link to Confluence in a work item, on a dashboard or pasted in the palette opens here too, when the site has Confluence. The web links in the list of a work item still open the browser.
- The header picture is above the title, as wide as the text (C34).

**Help** (`view-a-page`, `get-to-know-the-new-and-simplified-content-layout`, `view-content-in-a-side-panel`, `insert-links-and-anchors`). Read as summaries on 2026-12-27.

| In Confluence | Here |
|---|---|
| Breadcrumbs, title with emoji, status, owner, who changed it and when, labels | Built. The exact time is in the tooltip |
| Live docs | Built for reading. The byline says "Live doc" |
| Links to a heading, comment or anchor, and copying the link of a heading | Built. Names of anchors are case sensitive |
| The side panel: one at a time, width remembered, closes with Escape, as main screen | Built for content and work items. Projects, teams and goals open in the browser |
| Commenting and editing in the side panel | Built, with C31 for comments |
| Read time, views, classification | Built in task 10 |
| Likes | Built in C31. Other reactions are for the browser (F290) |
| History | Built with C33 |
| Star, watch, copy, move, presenting | Star, watch, copy and move are built. Presenting: C47 |
| Who else is reading, names at the pointer | Left out, no API |

| Test | Asserts |
|---|---|
| `at_once` | a page in the copy shows without one request |
| `changed_while_reading` | scrolled to block 40, a new version with ten blocks above: block 40 is still at the top after "Show" |
| `selection_stays` | selected text isn't lost by sync |
| `gone` | with a live login says so and the tree goes on; with a dead one asks to sign in |
| `false_link` | a question with the real address, as task 12 decides |
| `one_at_a_time`, `without_room` | the queue behind the side panel, and a window without room for both |
| `main_screen_keeps_what_waits`, `nothing_hides_what_someone_opens` | nothing in the queue is lost, and what opens is in view, also at 720 pixels and from Jira |
| `keys_and_clicks_on_a_link`, `folder_from_the_keyboard` | Alt and Ctrl with a click and with Enter; one Tab stop for what is below a folder |
| `commands_are_about_what_is_read` | the palette copies the link of the page at the side when that is the one in view |
| `states` | draft, trash, hidden parent, smart link, not allowed, offline, a copy that can't be read |
| `both_pages_are_fetched` | what sync is asked for with two pages on the screen |
| `side_panel` | open, resize, restart: the same width; Escape gives the focus back to the link |
| `old_addresses` | `/spaces/KEY/pages/ID/Title`, `/pages/viewpage.action?pageId=`, `/display/KEY/Title`, `?focusedCommentId=`, `/spaces/KEY/blog/…`, `/folder/`, `/database/`, `/whiteboard/`, `/overview` |

### Task 3: Search (C18)

**Files:** `crates/core/src/wiki/{find,calls/search}.rs`, `crates/app/src/wiki/{finder,results,search,search_filters,labels}.rs`, `crates/app/src/palette/confluence.rs`.

**Public:** `find::Known::read(store)` is everything that search needs in memory. `find::quick(store, &known, typed, max) -> Quick` is for the palette, `find::advanced(store, &known, &Search, &now) -> Found` for the page, with `find::rows(…)` for what a result shows. `Search::{Filters(Filters), Cql(String)}`, where `Filters { words, titles_only, archived, fields, sort }` has the same `FieldFilter`s as Jira. `find::labels(&known, space)` and `find::related(&known, space, &labels)`. `calls::search::look(ask, site, &search, next)` asks Confluence. In the app, `Shell::wiki.finder` keeps one `Known` for everyone, `Results` is the list for any `Search`, and `Shell::search_confluence(words, …)` opens the page.

**Behaviour**
- **Quick search** in the palette: content, spaces, people and files. Title before text, starting before containing, recent and starred higher. With an empty box: what you opened last. Capitals and accents don't matter.
- **Advanced search:** Enter on "Search Confluence for …". Filters as in Confluence, results with the words marked, the parents, who and when. "Sort by": best, last changed, created. The filters are also shown as CQL, which can be changed.
- What the copy can't answer (texts that aren't stored, the content of files, comments, unknown fields) goes to Confluence, below the first results with "Also in Confluence", so nothing jumps.
- The filter on people goes to Confluence as well, because the copy only knows who made a page and who changed it last. The list of labels and its counts say so while the labels are still coming in.
- A search can be saved under a name, on this computer.
- Alt+Enter, Alt with a click and the menu of a result open it in the side panel, which is the preview.
- **Labels:** all labels of a space or of the site with how often they are used, as a list or by size, and content with one or several of them.
- Quick search opens a space on its overview (C22). A person has a profile (C54).
- **A file** opens its page, and over that the file, as when someone presses it there: a picture in the viewer, a document in its own program.

**Decided**
- The palette answers in the thread of the screen, from memory and the index of words, so an older answer can't come after a newer one. The page asks on another thread, and a new question ends the one before it.
- `Known` is read again at most once a second while sync brings news. Something that is gone leaves it at once, and leaves the results, also what Confluence gave.
- Words are joined by "or", as Confluence does, and the last one can be half typed. Results with all of the words in the title come first.
- New results that sync brings while someone looks come at the end. The next search orders them.
- Confluence is asked half a second after the last change, and not at all when the copy is sure.
- CQL that someone wrote stays when they look at the filters, until they change a filter. The filters don't follow it, because most queries don't fit in them.
- A search is kept in the copy of Jira, because "Copy again" throws away the settings of the Confluence copy. The title of a page in "Pages under" isn't stored with it: someone can lose the right to see that page.
- "Include archived spaces" is about spaces, as on the help page. Archived pages aren't found, in Confluence neither.
- Several labels stand in one screen as words with a space between them, because a label can't have one in it. All of them have to be there, as in Confluence.
- On the side of Jira a page opens on the main screen, also with Alt, because the side panel belongs to the side of Confluence.

**Help**, read sentence by sentence on 2026-12-27.

| In Confluence | Here |
|---|---|
| `search-for-pages-and-posts`: `/` or a click opens search, with what you saw last, and Enter opens "Advanced search" | `/` and Ctrl+K open the palette, which has both |
| Quick results are pages, posts, whiteboards, slides, people, files and spaces | Built. Whiteboards, databases and slides are found by title |
| Results have the words marked, when they changed and where they are | Built, also who changed them |
| Filters: space with "include archived spaces", contributor, type, last modified, label, pages under, titles only | Built. Several choices in one filter are joined by "or" |
| Filter on what a comment or file says | Built through Confluence |
| An answer from Rovo, and results from other products | Left out: no API |
| `confluence-search-syntax`: quotes, `AND`, `OR` and `NOT` in capitals, brackets, `?` and `*` inside or at the end of a word, signs that are ignored | Built, in the palette only quotes. For fuzzy, near and range searches the copy has only the words, and Confluence answers the rest below them |
| `use-labels-to-organize-your-content`: a click on a label shows what has it, all labels of a space or the site, popular labels by size, several labels together | Built. Adding and removing them too (C34) |
| `find-content-in-confluence-cloud`: recent, starred, the tree, search | Search is this block, the others are C21 and C16 |
| `insert-the-labels-list-macro`, `insert-the-popular-labels-macro`, `insert-the-related-labels-macro` | The page has all three: by name, by size, and "Related labels". The macros themselves are C50 |
| `insert-the-recently-used-labels-macro`: the labels that were added last, by whom and where | Left out here: the copy doesn't know when a label was added. The macro is C50 |

Measured with `make_wiki_site` in a release build on Windows, while other builds were running: a letter in the palette takes 6 to 47 ms, and a phrase that every text has the words of 79 ms. The page "Search" takes 120 to 270 ms for words that are in 20,000 pages, outside the thread of the screen. Reading `Known` takes 93 ms, also outside it.

Open: suggestions while someone writes CQL. C08 has `cql::suggest` for it, and this page has a plain field.

| Test | Asserts |
|---|---|
| `per_letter` | each letter its own answer, and an older one never replaces a newer one. The time for 20,000 pages is above |
| `accents` | "cafe" finds "Café", and Dutch "ij" isn't special |
| `strange_input` | `"`, `*`, `NOT`, `(`: no error on screen while typing |
| `restricted_page` | gone from the copy: gone from the results, also from what was open |
| `offline` | everything but "Also in Confluence", which says so |
| `labels_before_the_first_round` | the list says that it isn't complete |
| `keyboard` | arrows, Enter, Alt+Enter for the side panel |
| `asks_again_with_the_keyboard`, `back_to_the_result` | "Try again" below 40 results, and the arrows after "Back" |
| `nothing_here_and_more_there` | Confluence has more to give, which isn't "nothing" |
| `sorts_in_a_narrow_window` | the number gives way, and the order stays in view |
| `nothing_jumps`, `only_asks_when_someone_rests` | what sync brings comes at the end, and Confluence gets one question |
| `as_cql_and_back`, `saved_under_a_name` | the two ways to write a search, and what is stored of it |

### Task 4: Working out macros (C19)

**Files:** Create `crates/core/src/wiki/macros.rs`, `crates/core/src/wiki/macros/{contents,lists,formatting,params,site,preview,out,convert}.rs`, `crates/core/src/wiki/store/macros.rs`, `scripts/record-macros.py`.

**Public** in `wiki::macros`:

- `work_out(&Macro, &Around) -> Out`, with `Out::{Pages(…), Doc(Vec<Block>), People(…), Labels(…), Table(…), Contents(…), Search(…), Own { name, value, plain }, Problem(text), Ask}`. `Own` is for a macro that brings its own view, so nobody has to extend this list. `Problem` is a sentence for the person, such as that a page isn't there.
- `Around::new(page, doc, store, now, site)`: one for all macros of a page, because it reads the list of content once. `doc` is the text on the screen when that isn't the one in the copy.
- **`Out::plain()` is the same result as ordinary blocks.** Export, copying and the screen reader use that. `Out::spoken()` is a line for a screen reader, such as "Content with the label vat, 12 items".
- `known()` gives every `About { key, name, group, params, can_insert }`, with a `Param { name, old, label, kind, default, required }` for each choice. C36 uses it for its forms. The macros are a list with one line per file.
- `Converter::new(ask).convert(macro, page, doc, store, now) -> Kept` for `Out::Ask`, and `kept(…)` for what is there already. **Share one `Converter` for the whole app:** it keeps two of the same macro apart.
- `Pages` and `Table` have `gaps`, a sentence about what can be missing, and `empty`, the words for nothing. Previews never have macros in them, so a page can't show itself without end.

**Behaviour**, per macro with every parameter that its help page names:

| Group | Macros |
|---|---|
| Contents | `toc`, `toc-zone`, `anchor` |
| Lists | `children`, `pagetree`, `contentbylabel`, `content-report-table`, `blog-posts`, `recently-updated`, `recently-updated-dashboard`, `content-by-user`, `favpages`, `index`, `navmap`, `search`, `livesearch`, `pagetreesearch` |
| Again elsewhere (C50) | `excerpt`, `excerpt-include`, `include`, `details`, `detailssummary` |
| People and spaces (C50) | `contributors`, `contributors-summary`, `profile`, `profile-picture`, `userlister`, `spaces`, `space-details`, `change-history` |
| Labels (C50) | `listlabels`, `popular-labels`, `recently-used-labels`, `related-labels` |
| Formatting | `info`, `tip`, `note`, `warning`, `panel`, `code`, `noformat`, `section`, `column`, `status`, `expand`, `loremipsum`, `cheese` |

- `global-reports`, `network`, `create-space-button`, `align`, `center`, `bgcolor`, `highlight` and the others of the removal list go through `Ask`.
- Names of spaces such as `@self`, `@all`, `@favorite`, and labels with `+` and `-`. A page by title, by `KEY:Title`, a blog post by date, and `ri:page` in the parameters as Confluence stores it.
- The names of parameters come from pages on the test site that this block makes with each macro. The help doesn't have them all.
- `Ask`: the macro alone goes through Confluence's conversion with the id of its page, and the HTML through `editor::from_html`. Kept with the version of the page, for an hour, and thrown away as soon as any content leaves the copy, because it can have the title of a page that this person lost. Offline: what was kept, with its time. At most four at once, and never two of the same macro, because Confluence mixes up their choices.
- `convert` never sends anything but the macro itself, and only to the site.
- A text for a screen reader: "Pages with the label vat, 12 items".

**Help:** all pages `insert-the-…-macro` of these macros, sentence by sentence, and `learn-which-macros-are-being-removed`.

| Test | Asserts |
|---|---|
| `as_confluence_does` | per macro the pages of the test site give the same list as `export_view` (recorded) |
| `kept_result_names_a_lost_page` | A has a macro that names B, B goes: no table has the title of B, and A shows nothing of it offline |
| `plain_of_every_macro` | each known macro gives blocks that aren't empty |
| `labels_with_signs` | `+a -b c` |
| `speed` | a page with 20 macros over 20,000 pages in 100 ms |

**As built:** Jirst does what Confluence does, also where the help says something else ([what macros really do](../../../.agents/skills/atlassian-api/confluence.md)). These differ on purpose:

| Macro | Jirst |
|---|---|
| `index` | also has titles that start with an accent, below their letter, and with a sign, at the end |
| `blog-posts` | shows nothing for a space that doesn't exist, where Confluence shows every space |
| `toc` | a skipped level is `1.1`, without an empty level in between, and `outline` always works |
| `contentbylabel` without `sort` | the last changed first. Nobody can say what Confluence finds the best match |
| `favpages` | the last changed first. Nobody tells when someone starred something |
| `recently-updated` | without the space itself and its logo, which aren't in the copy |
| lists with files | the copy doesn't have the labels of files, nor who added them. `gaps` says so |

Left out, because the text of the page has another way to show it: first line and theme of `code`, border and title colours of `panel`, border of `section`, `subtle` of `status`, `class` of `toc`. The width of a list is in its parameters. A result of Confluence has no pictures. A list shows a part of the text for its first 500 items, and as blocks it is at most 30 levels deep. No macro of this block names a blog post by its date, or has `ri:page`: only `include` and `excerpt-include` do (C50). After an error or a minute without an answer Jirst can ask for a macro that Confluence is still working on, and what that does to their choices isn't measured. To Confluence go: `search` with operators, for a contributor, or in comments, files, profiles and spaces, a filter that the copy can't answer, labels that aren't known yet, and a pattern that Rust can't read.

**Open:** `speed` on a quiet computer. With 25 other jobs on 16 cores it took 147 to 280 ms, of which 70 to 130 for reading the list of content, which the macros of a page share. It runs in the background. `scripts/cargo.sh test --release -p jirst-core --lib -- macros::tests::speed --ignored --nocapture` measures it again.

### Task 5: Macros on screen (C20)

**Files:** Create `crates/app/src/wiki/macros.rs`, `crates/app/src/wiki/macros/{lists,contents,table,search,fallback}.rs`.

**Behaviour**
- Implements `Macros` of C05 for each `Out`. Lists are links, with previews when asked. Contents jump and follow. The tree macro opens and closes. Search macros search the copy. Reports are tables that sort by a click and have pages.
- They are worked out outside the thread of the screen. Their room is kept from the last time, so the text below doesn't jump.
- The rest: Confluence's own result with a thin line and its name. Then: the name, "Confluence works this out", "Open in browser". A macro from an app that isn't there any more says so.
- Old content in a `legacy-content` macro shows through the same way.
- A page with 200 macros asks for them when they come near the view.

**As built**
- `Works` in `wiki/macros.rs` is there once per page. It collects the macros that come near the view, works them out together on another thread, and asks Confluence for at most four at once. A macro that is on the page twice is worked out once.
- What sync brings in works them out again, at most once per second, and what shows stays until then. The macros of a page that is out of view hear it too, and wait until they come into view. When something left the copy, all results go at once, and an answer from before that is thrown away, because it can have a title that this person lost.
- The copy isn't open while Confluence works. `convert` takes a `Reach`, which opens the file only to read and to keep the answer.
- An error waits for "Try again". Without a connection it also goes on by itself once there is one.
- What is in a macro that Jirst doesn't know stays text of the page until there is a result, and stays when the app is gone. For `excerpt` and `details` that is all, and a hidden one shows nothing.
- Confluence saves some macros in a line, also a content tree and a search box. One that is alone in its paragraph shows as any other. Between words it shows when its result is one line, and else its name, which opens the browser. An anchor draws nothing.
- "Find more results" of the content report opens the page "Search" (C18) with the same labels, kinds and spaces.

**Help** (all pages of F233, F234 and F241 in [plan 44](2026-12-27-44-confluence-help-pages.md)), read on 2026-12-27.

| In Confluence | Here |
|---|---|
| Contents as a list or in a row, with numbers, bullets, indent, separator, and above or below a zone | Built. They change when the text on the screen does |
| Anchors | Built by C17. Here they take no room |
| Content tree: root, order, depth at the start, excerpts, expand and collapse all, search box, where you are | Built. It is one tab stop with arrows |
| Live search and content tree search: while typing, space, labels, kinds, size, words in the empty box, space or text below a result | Built over the copy, 20 results. Comments and descriptions of spaces aren't in the copy, and the box says so |
| Page index, navigation map | Built, with the letters on top as links, and as a grid |
| Child pages, filter by label, blog posts, favourite pages, search results | Built, with headings, excerpts and whole posts |
| Recent updates and content by user: themes, "Show more" | Built. Pictures of people are their letters. "Show more" stops at the most that the macro allows |
| Recently updated dashboard: all, favourite spaces, network | The first two. The network has no API |
| Content report table: columns, order, pages of 20 | Built |
| Global reports, wiki markup and macros of apps | Confluence's own result |
| Info, tip, note, warning, panel, expand, code, noformat, section, column, status | Blocks of the page since C05 and C19 |
| Cheese, lorem ipsum | Built |
| Legacy content | Confluence's own result. It has no comments in a line, as in Confluence |
| Macros on the phone | Left out, there is no app for it |
| Adding, changing and removing macros, their width, and the old editor | C36 for the first three. The old editor is gone from Confluence |

**Left out:** going to a heading in a macro of formatting goes to that macro, not to the heading in it.

| Test | Asserts |
|---|---|
| `nothing_jumps` | a macro above the view gets its result: what you read stays |
| `offline` | known ones work, the rest shows what was kept or the name |
| `failed_twice` | an error asks once more on "Try again", not by itself on each frame |
| `spoken` | name and number of results |
| `a_page_that_is_gone_leaves_the_list` | its title is off the screen at once |
| `asks_when_it_comes_near` | 200 macros: only the ones near the view go to Confluence |
| `press_a_result`, `results_stay_in_the_window` | the results are outside the box, and above it when there is no room below |
| `macros_in_macros` | the macros in two old panels keep what someone does in each |
| `nothing_stays_of_a_closed_page`, `out_of_view`, `keyboard_goes_on` | memory, pages that are hidden, and the focus after "Try again" and "Show more" |
| `menu_in_a_tree`, `map_with_the_keyboard` | the link menu is about the page under the pointer or the cursor, and boxes scroll into view |
| `what_is_in_a_macro_stays_readable` | offline, and when its app is gone |

### Task 6: Home, recent, starred and the sidebar (C21)

**Files:** Create `crates/app/src/wiki/{home,entries,space_shortcuts}.rs`, `crates/core/src/wiki/home.rs`.

**Behaviour**
- **For you:** the five you were in last, with what you did ("You changed this yesterday"). What happened: in spaces and pages you star, **with C41** also those you watch, and "Popular" by likes and comments of 7 days.
- **Recent:** visited, worked on, owned by me, drafts, with a filter on the title. Visits are what you opened in Jirst. "Worked on" also has `lastcontributed` from Confluence.
- **Starred:** spaces, then content.
- Entries of the sidebar can be hidden and moved, by dragging and with the keyboard, on this computer.
- Shortcuts of a space: a page, a space or an address, in your own order. The menu says that they are only yours.
- When sync has a problem, the sidebar says so, as it does for Jira. The words are in `WikiEvent::Problem`, and `None` takes them away. Until this is built, nothing shows them.
- Drafts and tasks have their entry here. What someone can do with a draft came with C29, see plan 42 task 4, and the tasks with C42, see plan 43 task 3.

**As built**
- `Store::home` in the core makes all lists in one read, away from the screen: the last five, visited, worked on, owned, drafts, starred, news and popular. `HomePage` shows them as "For you", "Recent", "Starred" and "Drafts".
- A row says the last thing you did there. When you opened a page within a day after you changed or commented on it, it says that you changed or commented, because opening it says less. The five are the ones you were in last, in the order of the times that they show.
- What happened is about the last 30 days, without your own changes. "Popular" counts comments of the last 7 days, and likes only of content that was made in those days: Confluence gives likes without a date.
- While the pointer is on the list, rows that sync brings wait behind "Show what changed" if they would move the others. What left the copy goes at once.
- What is on its way to the trash or the archive is out of the lists at once, as in the content tree. In Confluence, a comment doesn't change `lastcontributed` (measured on the test site), so "You changed this" is never about a comment.
- Drafts whose page is gone stay in the list, because the text is only there.
- A row whose star you take away in "Starred" stays until you come back, change the filter, or can't see it any more. So pressing it again undoes it, also after sync sent the first press.
- Shortcuts are in the settings on this computer, by id, so a title that this person lost isn't in them. One whose page went says so and stays until you remove it. They are above the content tree, and move by dragging or with "Move up" and "Move down" in their menu.
- When Jirst can't read the shortcuts of a space it shows no list and changes nothing, so a newer version of Jirst finds them again. When it can't save them, it says so and the list stays as it was.
- "Try again" next to a problem of sync also wakes the parts that were waiting after an error.
- "Drafts" lists what is on this computer. Each row says where it goes and how many words it has, and its menu opens, publishes and deletes it (C29). **With C41:** what you watch joins "What happened".

**Help** (`use-home-to-jump-into-work-and-see-whats-happening`, `what-is-the-new-navigation-in-confluence`, `save-a-page-for-later`), read on 2026-12-27.

| In Confluence | Here |
|---|---|
| Pick up where you left off, with what you did | Built, five rows |
| Discover what's happening: following, popular, announcements | "What happened" for what you star, and "Popular this week". Following people and announcements have no API |
| Recent: visited, worked on, drafts, owned, filter | Built. Visits are only those in Jirst, because Confluence doesn't give the others |
| Starred: spaces and content, star again to take it away | Built |
| Sidebar: show, hide and reorder entries | Built by C02, "Customize sidebar" |
| Shortcuts of a space | Built, but yours. Those that an administrator makes for everyone have no API |
| Calendars, apps, company hub, AI in the sidebar | Left out |
| Resize and collapse the sidebar | Built for Jira, and the same here |

| Test | Asserts |
|---|---|
| `first_day` | empty lists say what will come |
| `worked_on_elsewhere` | a change made in the browser is in "Worked on" (core and app) |
| `hidden_entry_in_the_palette` | an entry that is hidden is still there |
| `restricted_page_in_recent` | its title leaves every list, at once |
| `rows_wait_for_the_pointer`, `show_all`, `stars`, `pressed_stars_stay`, `pressed_star_follows_the_copy` | nothing moves under the pointer or the keyboard |
| `far_down` | "End" in a list of 300, and back to a row that moved |
| `drafts`, `on_the_way_out` | a draft whose page is gone, and what goes to the trash |
| `only_the_keyboard`, `keyboard_order` | the lists, and the order of shortcuts |
| `shortcut_to_a_page_that_went`, `typed_shortcut`, `dragged_shortcut`, `undo_in_another_space`, `unreadable_shortcuts`, `shortcut_that_cannot_be_saved` | shortcuts |
| `problem_in_the_sidebar`, `now_tries_again`, `now_opens_again` | the words of sync, and "Try again" |

### Task 7: Spaces, overview and blog (C22)

**Files:** Create `crates/app/src/wiki/{spaces,space,blog}.rs`, `crates/core/src/wiki/store/blog.rs`.

**Public:** `Store::posts(space) -> Vec<Post>` and `Store::start_of(id)`. `space::menu(menu, &About, shell)` is the menu of a space everywhere: in the sidebar, in the list of spaces, and above an overview, a blog and a space without an overview. A feature adds its line there. `space::buttons` is the star with that menu, `space::overview(id)` and `space::blog(id)` are the screens. `Shell::star_wiki_space(id, on)`. `SiteLink::WikiBlog { key }`.

**Behaviour**
- **All spaces:** cards or a list, which is remembered. Filter by title, by category, and by one of: all, starred, team, personal, archived. Icon, name, star, description, categories. A category on a card filters too.
- **A space** opens on its overview, which is a page. Above it are the name of the space, its star and its menu, next to "Edit".
- **Blog:** posts by month, newest first, with author, date and the start of the text. "Go to month" jumps. "New blog post" is above the list, and in the middle when there are none.
- The palette has "Open the overview of this space", "Open the blog of this space" and "Open your personal space".

**Decided**
- The overview opens as the page that it is (`Shell::settled`), so there is one editor and one step for "Back", whichever way someone came. The screen `Space` only shows without a page: there is no overview, this person can't see it, or the copy doesn't have it yet. When it comes, it takes the place of that screen.
- Archived spaces only show under "Archived", also when they have a star.
- A space that loses its star under "Starred" stays there until someone chooses something else or comes back, so nothing moves under the pointer.
- The number behind a category is how many spaces it would show with the other filters on. While Jirst still gets categories, the menu says so.
- "Your personal space" goes by the key: `~` and the account id without its signs (measured).
- The start of a post is read when its row is in view. The rows are equally high, so nothing moves when it comes. It leaves out macros, and has the words before the excerpt too, as a blog in Confluence.
- A blog that isn't open only hears what is gone. When it opens again, each text that shows is read again, and the old one stays until then. A text that can't be read says so, and is tried again after the next news. It doesn't take the other posts along.
- A post whose new title or text waits to be sent shows both, also without a connection.
- A star that Confluence refuses goes back everywhere at once.
- A post without a date is last, under "No date". A month is that of this computer.
- Alt and Ctrl with a click or Enter put a post, or the overview of a space, in the side panel, as everywhere.
- `/spaces/KEY/blog` opens here too, and so does the address of a space without an overview.

**Help** (`navigate-spaces`, `organize-your-space`, `use-labels-to-categorize-spaces`, `use-spaces-to-organize-your-work`, `what-is-a-space`, `customize-your-personal-space`, `set-up-your-space-homepage`). Read on 2026-12-27 as close paraphrases, not word by word.

| In Confluence | Here |
|---|---|
| The space directory: every space you can see, "Filter by title", categories | Built |
| Several categories on a space, and it shows under each | Built. A category without spaces isn't in the menu |
| The star next to the name, in the directory and in the sidebar | Built |
| The menu "Spaces" with recent and starred spaces, six spaces on "For you" | C21 |
| The overview is the first page, and you edit it like others | Built |
| The blog by date, newest first, older ones by scrolling | Built, with months and a way to jump |
| "+" next to "Blog" for a new post | Built with C29, under the pointer |
| Your personal space, from the menu of your profile | In the palette and under "Personal spaces". Making one is for C44 |
| Description, categories, home page, name, archiving and deleting, in the space settings | C44, with the edits of C52 |
| Header picture of the overview | Built, as on every page (C34) |
| What shows in the sidebar of a space, for everyone | Left out: no API |
| Shortcuts of a space | C21, your own |
| Reordering what is below the overview | Built with C35 |
| Macros on an overview, and the list of spaces as a macro | C19, C20, C24 and C50 |
| Watching a space, and who watches it | Built, in "Watch settings" of anything in the space (C34) |
| Templates and blueprints | C43 |
| Permissions and restrictions | Restrictions are built (C34). Permissions: C44 |
| Export of a page or a space | C46 |
| The picture that someone chose for a space | Left out for now: a team space has its first letter. The address of the picture is in `GET /spaces?include-icon=true`, and it is a file of a page that has no other use, so it needs the downloads of C23 |

| Test | Asserts |
|---|---|
| `three_hundred_spaces` | only what is in view is drawn, the filter, and the way back from nothing |
| `refused_star` | the list and the screen of a space take the star back |
| `click_on_a_space_that_went` | nothing happens |
| `cursor_stays_in_view` | after "Show as list", and after Tab to a list that the pointer moved |
| `still_copying_or_gone`, `copy_that_opens_again` | each says what it is, and "Try again" opens the overview |
| `archived_only_when_asked` | each of the five choices, with an archived space that has a star |
| `categories` | counts, unknown ones, a chip that filters, and the last space that leaves a category |
| `star_in_the_list` | shows at once, is saved, stays in its place |
| `keyboard` | arrows over cards and rows, the menu, Enter, and the list after a restart |
| `narrow` | 720 pixels |
| `overview_is_its_page` | one step for "Back", star and menu above the overview and not above another page |
| `no_overview` | none, one that is hidden, and one that comes |
| `long_blog` | 3,000 posts: what is drawn, the texts, and a new post that moves nothing |
| `posts_that_come_and_go` | the empty blog, drafts, a text that comes later, a post that goes while another screen is open |
| `addresses` | overview, blog, and a space without an overview |
| `newest_post_first`, `start_of_a_text` | in the core, with what waits to be sent |

### Task 8: Pictures and files in a page (C23)

**Files:** Create `crates/app/src/wiki/media.rs`, `crates/core/src/wiki/files.rs`. `panel/viewer.rs` shows the pictures of anything that implements `Shows`, so Confluence has no viewer of its own.

**Public:** `wiki::files::{name_of, fetch, keep, tidy}`; `Client::file_elsewhere`; `Media::file` with what Confluence says about a file; `PageMedia`, one per `PageView`, which a text asks through `Around::picture` and `Around::about_file`.

**Behaviour**
- Pictures by `fileId` with width, border, alignment, caption, link and alt text. Their room is there before they load, and it is the same in every state. Only one smaller than 160 by 120 grows when it can't be shown, to have room for the words.
- Only what is drawn is fetched, four at a time, and once. Of a page with many pictures, those that nobody looks at make room above 100 MB.
- A click opens the viewer of Jira's attachments with all pictures of the page. Files as a tile or in the text, with name, size and "Open". The rules of `may_open` hold: a program is only saved.
- A film shows a frame of itself. Films and sound open in the program of the computer, from a stored file.
- The redirect to another host is followed by hand, without the login, and only to `https`.
- The bytes are kept under page, file and version, so an old picture never shows for a new one. When a page leaves the copy, its files leave this computer, also when one was still on its way. That is also so for a file that another page shows, and for what someone opened, unless a program still has it. What was missed goes at the next start.
- A file that the copy doesn't know isn't gone yet: Confluence is asked for the list of the page first. Without a connection it says that it needs one.
- Whatever failed for want of a connection or a login is tried again when sync has the page. After "slow down", when that time is over.

**Decided**
- **The original, never a small one first.** Confluence gives the whole file whatever width someone asks for (measured, see `confluence.md`). So pictures are sharp at 150%, and one of more than 50 million pixels isn't decoded: "This picture is too large to show here", with "Open".
- A new version of a file gives the text another id without a new version of the page. So a file is found by its id, and otherwise by its name.
- SVG shows as a file, as in Jira.
- The viewer knows a picture by its id in the text, not by its version, so it goes on when a file changes.
- A file of a page that the copy doesn't have shows, but isn't kept: nothing would take it away again.
- A press on a file in a line says how it went in a message, because there is no room for it in the line. A tile says "Getting this file…" itself.
- A file of more than 100 MB is for the browser.
- **For C38:** a new file that Confluence doesn't have yet isn't drawn here.

**Help** (`display-files-and-images`). Read as a summary on 2026-12-27.

| In Confluence | Here |
|---|---|
| Size, caption, border, alignment, alt text, link on a picture | Built for reading |
| Preview of a picture | Built: the viewer |
| Files in a line or as a tile, preview and download | Built. A document opens in its own program. The viewer downloads pictures, the list of files (C32) the rest |
| "Failed to load" for a deleted file | Built: "This file is gone", with its name |
| Comment on a picture | Existing ones open (C31). A new one is for the browser, because the API asks for selected words |
| Adding, resizing, changing between line and tile, copying, removing, deleting | C38 and C32 |

| Test | Asserts |
|---|---|
| `login_stays_home` | the fake's file host refuses when an `Authorization` comes along |
| `shows_and_opens_large` | each picture is fetched once, the viewer has all of them, and the next time they come from this computer |
| `picture_of_a_restricted_page` | leaves the screen, the viewer and this computer with its page |
| `huge_picture` | 12,000 by 9,000 pixels isn't decoded, which would take 400 MB, and opens elsewhere |
| `false_type` | an `.exe` that says it is a picture isn't opened |
| `no_jump` | 30 pictures load above the view: what you read stays |
| `not_there` | "This file is gone", with its name, once Confluence said so |
| `new_version_of_a_file`, `each_version_is_its_own` | the new one shows |
| `without_a_connection`, `slow_down_comes_back` | each says why, and comes by itself |
| `file_of_another_page` | shows before that page is in the copy, and leaves the text and the viewer with it |
| `viewer_goes_on` | after a connection comes back, and after a new version, also for a picture that is out of view |
| `room_for_two_large_ones` | what is on the screen doesn't push each other out |
| `film` | a frame, and the program of the computer plays it |
| `list_from_before` | a new version and a deleted file show, also when Confluence told about the files before that |
| `page_leaves_before_the_answer` | Confluence is asked again |
| `file_of_an_unknown_blog_post` | asked as a page first, then as a blog post. The viewer says its alt text once |
| `opened_file_of_a_restricted_page` | a page that leaves while its file is on its way leaves nothing behind |
| `more_than_jirst_fetches` | says so, and fetches nothing |
| `file_from_search`, `file_that_comes_later` | a file that a search found opens over its page, also when the copy gets it a moment later |
| `pictures_while_editing` | the editor and its preview (C28) show them too |
| `message_about_a_slow_file` | "Getting" stays while it is on its way, and goes with the page |

A page of the test site shows its pictures: tried in the Windows app with "C23 pictures and files" (363689).

### Task 9: Charts and Jira in a page (C24)

**Files:** Create `crates/core/src/wiki/macros/{chart,jira}.rs`, `crates/app/src/wiki/macros/{chart,jira}.rs`.

**Behaviour**
- **Chart** of a table: bar, line and pie, with the settings that a real page has, drawn with `charts.rs`. Numbers with either separator, a percent or a currency. The old `chart` macro the same way for its pie, bar, line, area and scatter kinds, and otherwise through Confluence.
- **Jira macro:** a list with its columns, one work item, or a count, answered by the JQL engine from the local copy of Jira. It shows more than Confluence allows in one go and opens work items in Jirst. Another site, or a query that the copy can't answer completely: through Confluence. `jirachart` with the reports that exist, for pie, created and resolved, and two dimensions.
- The old gadgets give their name and the button.

**What Confluence really does** (measured on the test site on 2026-12-27)
- A chart doesn't point to the `localId` of its table. The table has a mark `fragment` with an id of its own, and the chart names that one in its mark `dataConsumer` and again in `dataConsumerFallback`. The rest of its settings is in `parameters.chartGroup`. More is in the skill `atlassian-api`, `confluence.md`.
- A chart of today draws the first series only when it is a pie, and calls the second row "North" "North (2)", unless the rows are added up. It leaves "€ 1.300" out. Jirst reads it.
- The old macro takes the last row for a pie of rows, and the first column for a pie of columns. It reads "2.900" as 2.9 and "50%" as a half, by the language of the macro.
- The list of today isn't a macro. It is a card with a `datasource`, and `export_view` gives only its link.
- The `gadget` and `roadmap` macros give an error, and `junitreport` is a macro that the site doesn't know.

**As built**
- How a table writes its numbers is decided for the whole chart: "1.300" next to "2,5" is a thousand and next to "2.5" it isn't. Alone it is a thousand. In the old macro its language decides then. Cells that aren't numbers are left out, and a line below the chart says how many.
- At most 500 rows are drawn. A pie has at most eight parts, with the smallest together.
- The colours of the writer become the nearest of Jirst's, so that they can be told apart in both themes.
- "Show as table" gives the numbers of any chart in rows. The names of a pie always stand next to it, also when the writer hid the legend, because only they say which part is which.
- Bars that lie down have their number next to them. More than 30 of them, or numbers below zero, stand up.
- Lists and charts of work items are drawn by the gadgets of a dashboard, so they look and work the same. A list has 20 rows to a page, or as many as the macro says up to 50, and all work items on the next ones.
- A column that Jirst doesn't know sends a macro to Confluence. In a list of today, which only the browser can show otherwise, it is left out.
- Until all work items were copied once, Confluence answers, because every count would be too low.
- When someone copies only some spaces, only a query that names copied spaces is answered here. When the copy can't answer a list of today, its link stays, with a line that says so.
- A link to a search in Jira opens in All work. All work has no place next to a page, so "open behind" and "open at the side" give it to the browser. So does an address without a query.
- An old chart whose table comes from another macro, or stands in an expand or a layout, goes to Confluence.
- When the copy of Jira can't be read, what is on the page stays. With nothing there yet, Confluence answers what it can, and a list of today says so with "Try again".
- A result of Confluence about work items only shows for an hour, and all of them go when a space of Jira is lost while the page is open. So nothing says how much is in a space that someone can't see any more.

**Help** (`charts-and-connected-data`, `insert-the-chart-macro`, `insert-the-jira-issues-macro`, `insert-the-jira-chart-macro`, `insert-the-jira-timeline-macro`, `use-gadgets-to-add-dynamic-content`, and from plan 44 `add-the-activity-stream-gadget`, `insert-the-junit-report-macro`, `use-macros-to-add-development-info-on-confluence-pages`)

| Page | Built | Left out, and why |
|---|---|---|
| `charts-and-connected-data` | the three types, axes, series, adding up, height, colours, points, smooth lines, direction, titles, legend and its place, following the table, also one in an expand | inserting, changing and removing one: C36. A line chart that lies down: nobody reads time downwards |
| `insert-the-chart-macro` | pie, bar, line, area, scatter; direction for bars, stacked, shapes, height, data before or after, titles, labels, legend, orientation of the data, language, colours | xy, time series and gantt, chosen tables or columns: Confluence draws them. 3D, opacity, exploded parts, width, picture format, background, border, bounds, ticks, angles and the label of a part: how Confluence paints its picture, and Jirst has its own way. `country` and `forgive`: the table itself tells. Attachments: they save that picture |
| `insert-the-jira-issues-macro` | lists of today and of before, by query or filter, columns, one work item with or without its summary, a count with a link | inserting and choosing columns: C59 does both with the macro from before, "Work items", which Confluence still takes and shows. Changing the list of today, turning a pasted search into a list and a new work item from the editor aren't built. The count view of today shows as a list |
| `insert-the-jira-chart-macro` | the three charts with their fields, period, days, adding up, open work items, versions and rows | width, border and the text below the chart: a chart is as wide as the page, and its numbers are in it |
| `insert-the-jira-timeline-macro` | the link that it is | the timeline in the page: see task 14 |
| `use-gadgets-to-add-dynamic-content`, `add-the-activity-stream-gadget` | the name of the gadget and "Open in browser" | what it showed: Confluence gives an error since 2022, and dashboards have them |
| `insert-the-junit-report-macro` | "The app that this is from isn't on this site any more" (C20) | the report: the macro is gone |
| `use-macros-to-add-development-info-on-confluence-pages` | a list of the pages above | Assets: see task 14 |

Tests: `chart_without_its_table`, `charts_of_a_table`, `old_charts`, `numbers_in_two_languages`, `jql_with_current_user`, `lists_of_today`, `charts_of_work`, `goes_to_confluence`, `jira_space_you_cant_see` (nothing about it, not even a count; also in the window: `a_lost_space_of_jira`), `spoken` (a chart gives its values as a table; also in the window: `a_chart_as_table`), `queries_from_an_address`, `jira_that_is_unreadable`, `an_old_result_about_jira`, `a_search_behind_the_page`, `a_high_chart_with_the_keyboard`, `large_numbers_next_to_bars`, `a_wide_list_shows_that_it_scrolls`, `one_failed_read_of_jira`, `legend_beside_a_chart`.

### Task 10: Details, views and related pages (C25)

**Files:** Create `crates/app/src/wiki/{details,related,rows}.rs`, `crates/core/src/wiki/{related,reading_time}.rs`, `crates/core/src/wiki/store/links.rs`, `crates/core/src/wiki/calls/{views,versions}.rs`.

**Public:** `details::SECTIONS`, one line per feature. `Store::{links_to, leads_to, knows_all_links}` for links between pages, `wiki::links::in_text(doc)` for the links in one text, `calls::versions::of` for the versions with their comments, `rows::Rows` for a list that is one Tab stop.

**Behaviour**
- "Details" is a button in the row above the page, and in the palette. The panel is a column of 300 pixels at the right, in the place of "On this page", when the page has 1,090. Below that it lies over the text. Escape closes it and gives the keyboard back to the button.
- Owner, made by and when, changed by and when, status, labels, read time (265 words per minute, as Confluence) with the number of words, views and viewers, links to this page and from it, files, classification when there is one, contributors with their number of versions, versions with their comments.
- A file opens over the page, as a file in the text does.
- Views, versions and classification are asked when the panel opens and kept for an hour, or until the page has a new version. That is asked for a minute after the last question at the earliest, because a live doc has one with every save. When a part of an answer has trouble, the rest shows, that part stays as it was, the panel says why, and it asks again after one minute, then two, up to an hour. A refusal hides that part, except that the views say so. Without a connection the panel says so in the place of the views, with "Try again", and asks by itself when the connection is back.
- Links to this page are found in the texts of the copy, also those by include and excerpt. The table `link` gets its rows when a text is stored. A copy from before that asks for all texts again, once. Until every text is read the list says that there can be more.
- **Related pages** below the text: up to five, by shared labels, links between them, the same parent and rare words that both have, with the reason. A setting turns it off. Nothing for a page without words of its own.
- Owner, status, labels and classification have a button to change them (C34).
- Views over the last eight weeks as a small chart, asked with a start date per week, only when someone opens it.

**Decided**
- The read time is in the byline too. So are the views, when they were known before the page came on the screen: a byline that grows while someone reads would move the text.
- The panel is closed on each page that someone opens, so nobody asks Confluence for numbers that nobody looks at. "Back" to a page that still has its view shows it as it was.
- It isn't there while someone edits. The text keeps the whole width then.
- Reading in Jirst isn't a view, because Confluence doesn't seem to count what goes through the API. So the panel says "in the browser" when there are none.
- One shared rare word can be chance, so there have to be two. A label that more than 50 pages have counts for a quarter. What is directly below the overview isn't related because of that.
- Contributors are counted in the last 1,000 versions, and the panel says so when there are more. A live doc makes a version with every save.

**Help** (read as summaries on 2026-12-27)

| In Confluence | Here |
|---|---|
| `get-to-know-the-new-and-simplified-content-layout`: Details with owner, views, length and read time, contributors, who made it and when, status, classification, labels, files and links | Built, with changing owner, status, labels and classification |
| Read time and views in the byline, the year in a date of an earlier year | Built. Every date of more than a week ago has its year |
| Who changed it last, at the date | In the byline itself |
| The bar at the bottom right with comments, details and reactions | "Details" is in the row above the page. So are comments (C31). Other reactions are for the browser (F290) |
| Breadcrumbs that hide while you type | Left out: they have a row of their own here |
| Loom, Atlassian Intelligence, buttons of apps | Left out, no API |
| Fixed or inline toolbar, selecting blocks, "More actions" | "More actions" is built (C34 and C35), and the rest in C49 |
| `view-insights-on-pages`: total views and different viewers, of people and agents together, and a chart | Built: totals, and views per week. Different viewers per week would need Confluence to give periods, and it only counts up to now |
| Only people or only agents, who looked, engagement, mentions, clicks on links | Left out: paid, and the API has none of it |
| `discover-relevant-content-with-related-pages`: at the end of the page and before the comments, with the reason, not on a page with only macros, only pages that you may see | Built, from what is in the pages instead of who reads what, because the API doesn't tell that. So it also works before several people read a page |
| An administrator turns it off for a space | A setting of your own, for all spaces. The API has no way to read that of a space |
| "Was this helpful?" | Left out, no API |

| Test | Asserts |
|---|---|
| `links_to_this_page` | by id, by old and short addresses, by title, by card, by include and excerpt; not from another site, the archive, the trash or itself |
| `leads_to_other_places`, `older_copy` | each place once; a copy without links reads them again and says so |
| `related_without_labels`, `related_by_labels`, `restricted_related` | the order and the reason; nothing of a page that this person lost |
| `views_per_week`, `who_made_them` | the calls, against the fake |
| `new_version_while_open`, `new_version_before_the_answer` | the open panel asks again, once |
| `trouble_in_a_part`, `waits_after_trouble` | what arrived shows, the rest stays with the reason, and it is asked again |
| `views_refused`, `offline`, `kept_for_an_hour` | what shows without an answer, and when Confluence is asked again |
| `file_from_details` | a file that isn't in the text opens |
| `panel_at_720`, `lists_follow_sync`, `spoken` | over the text, by keyboard, and with news of sync |

### Task 11: Macros that show other pages, people and labels (C50)

**Files:** Create `crates/core/src/wiki/macros/{reuse,report,people,labels}.rs`, `crates/core/src/wiki/macros/tests/elsewhere.rs`, `crates/app/src/wiki/macros/{reuse,people}.rs`. A report is drawn by `table.rs` of C20.

**Behaviour**, for the rows of the table in task 4 that say C50:
- An include in an include goes 5 deep, and deeper there is a link. A page inside itself says "This page includes itself". What comes from other pages counts against one limit of 2,000 blocks per macro, and then a line says that the rest is on the page itself.
- A page that this person can't see is left out of lists. An include of it says "There is no page called “X” here, or you can't see it", as for a page that doesn't exist.
- A report has a row for each content properties macro, from the first table in it. Heads are in the first column, or in the first row when only that has them. With both, the first row is about the two columns and is left out.
- A report has at most 1,000 pages, and says so when there are more.
- A column of a report where every filled cell is a number sorts as numbers, and the same for days. Otherwise it sorts as words. A click on a heading sorts, 30 rows to a page. `sortBy` can name a column that doesn't show; what Confluence does then wasn't measured.
- An include and an excerpt with its frame show where they come from, with a link. An excerpt "Without title and frame" only says it to a screen reader. All of them update when that page changes.
- Macros in an included page are worked out for that page, and become ordinary blocks, also those in a task, a synced block, a zone or a panel. None may stay: on the screen it would be about the wrong page, and a page in itself would draw without an end. A chart, a search box and what only Confluence can work out are a link to that page.
- Labels as a list or by size. A click goes to `WikiScreen::Labels`. One Tab stop, with arrows. People show their card and open their profile.
- `include` and `excerpt-include` can name a blog post by its date, as `/2026/12/27/Title`, and a page or blog post with `ri:page` or `ri:blog-post`.
- `contributors` is worked out here for the authors of one page with at most two versions, because the copy only knows who made a page and who changed it last. Everything else goes through `Ask`.

**Public:** `Out::Own` with a `Reused` for an include and an excerpt. `Out::People(People)`, `Out::Labels(LabelList)`. `Cell::Value` with a `Key` that says how it sorts, `compare` for two cells, and `Table::page` for the rows on a page.

**Measured** on 2026-12-28 in the space C50 of the test site, with `export_view`. The tests in `elsewhere.rs` have the same pages and answers.

| Macro | Confluence |
|---|---|
| `include` | Takes titles in any capitals. A blog post needs its day, and the day before was fine too. `A` in `B` in `A` gives an error in its place |
| `excerpt-include` | `name` in any capitals, also a hidden one. Without a name the first without a name, or else the first. A name that isn't there gives an empty frame |
| `detailssummary` | Columns by name. The last changed page first. A page without the macro isn't in it, one without a table is an empty row. A column name with a comma goes in quotes. Without a page's index it leaves rows out: the same question gave 0, 2, 4 and 11 rows in the first three minutes |
| `popular-labels` | 100 of the whole site by number, `heatmap` by name |
| `related-labels` | The labels next to one of the chosen ones, or of the page itself. Then its own are in it too, when they stand next to each other |
| `contributors` | "No contributors found" for most questions about a page of a minute old |
| `userlister` | Needs `groups`, and gives an error without. `*` is every group |
| `profile-picture` | The person is in `User`, for `profile` in `user` |

**Different on purpose:** empty cells of a report come last both ways, where Confluence puts them first from high to low. "1.200" is 1200 or 1.2 by the other numbers in its column, as in a chart. An excerpt name that isn't there says so.

**Through Confluence** (`Ask`): `contributors-summary`, `change-history` and `userlister`, which have a form, and `recently-used-labels`, `network` and `create-space-button`, which can't be put in a page any more. The copy doesn't have versions, groups or when a label was added.

**Forms:** `include`, `excerpt-include`, `detailssummary`, `contributors`, `contributors-summary`, `change-history`, `profile`, `profile-picture`, `userlister`, `listlabels`, `popular-labels` and `related-labels` can be inserted. The names of their choices were sent to the test site and came back the same. What Confluence's own form writes wasn't recorded.

**Help**, read on 2026-12-28 through a summary of each page.

| Page | Left out |
|---|---|
| `insert-the-excerpt-macro` | `atlassian-macro-output-type`, which only exists in the storage format |
| `insert-the-excerpt-include-macro` | A list of the excerpts of the chosen page: the name is typed |
| `insert-the-include-page-macro` | Nothing. A personal space is `~key:Title` |
| `insert-the-page-properties-macro` | Nothing |
| `insert-the-page-properties-report-macro` | The most rows on a page is 30, also when someone wrote more |
| `create-a-custom-report` | The button "Create from template" |
| `insert-the-contributors-macro`, `insert-the-contributors-summary-macro` | "Blog post date" in the form. In a page it goes to Confluence |
| `insert-the-change-history-macro`, `insert-the-user-list-macro`, `insert-the-network-macro` | Nothing else than Confluence's own result |
| `insert-the-create-space-button-macro` | Its button: Confluence gives nothing for it outside a browser |
| `insert-the-profile-picture-macro`, `insert-the-user-profile-macro` | The card and going to the profile: C54. The mail address, which the copy doesn't have |
| `insert-the-space-details-macro` | Who made the space and who manages it. A line says where that is |
| `insert-the-spaces-list-macro` | The tabs: it is the list that the macro names, or all. `new` goes to Confluence |
| `insert-the-labels-list-macro` | The groups by letter |

| Test | Asserts |
|---|---|
| `includes_itself`, `five_deep_and_not_too_much` | A includes B includes A: a message, no hang. The limits |
| `names_of_a_page` | a title, `KEY:Title`, a blog post by its date, and `ri:page` |
| `excerpt_by_name`, `includes_as_confluence_does` | several excerpts, one name, one hidden |
| `macros_of_the_other_page` | what is in an included page is about that page |
| `report`, `sorts_a_report`, `reports_as_confluence_does`, `report_in_a_report` | 200 pages, "columns to show" with a comma in a name, a number column sorted as numbers |
| `not_allowed` | an include of a page that isn't there or can't be seen looks the same |
| `source_changes`, `shows_another_page` | a new excerpt shows within one round, and nothing of a page that this person lost |
| `labels_as_confluence_does`, `labels_go_to_their_page` | the measured lists, and the arrows and Enter |
| `who_wrote_it`, `people_and_spaces`, `people_in_a_page` | when Confluence is asked and when not |

### Task 12: Addresses of Confluence, without a screen (C53)

**Files:** Modify `crates/core/src/permalink.rs`, and `crates/app/src/panel.rs` and `crates/app/src/panel/web_links.rs`, which use `SiteLink::Page` now. Create `crates/core/src/wiki/links.rs`.

**Public:** `SiteLink::{Content { id, kind, anchor, comment, version }, ByTitle { space, title, posted, anchor, comment }, WikiSpace { key, anchor, comment }}`; `SiteLink::page()`; `wiki::links::link_to(site, space key, content, anchor, comment) -> Option<Url>`; `wiki::links::is_honest(words, address) -> bool`.

**Behaviour**
- Reads the addresses `/spaces/KEY/pages/ID/Title`, `/spaces/KEY/blog/…`, both also with `edit-v2/ID`, `/folder/`, `/database/`, `/whiteboard/`, `/embed/`, `/overview`, `/pages/viewpage.action?pageId=` or `?spaceKey=&title=`, `/pages/resumedraft.action?draftId=`, `/display/KEY/Title`, `/display/KEY/2026/12/27/Title`, `?focusedCommentId=`, `?pageVersion=` and `#heading`, on the own site only.
- `kind` is `None` when the address doesn't say it: `viewpage.action?pageId=` and a short link go to blog posts too. Who opens it looks in the copy.
- A short link `/wiki/x/…` has the id in it: eight bytes in base64, lowest first, `-` for `/` and `_` for `+`, without the `A`s at the end. So Jirst reads it itself, also offline. The plan was to ask for it, but that address isn't in Atlassian's documentation ([ADR 0004](../../adr/0004-official-confluence-apis-only.md)), and it takes two redirects.
- `link_to` gives `None` for a new page that Confluence doesn't know yet, and for slides. A blog post gets `viewpage.action?pageId=`, because its own address has a day in the time zone of its writer. A draft gets `resumedraft.action`.
- Words that look like an address and go to another host aren't honest, also with letters that look alike, invisible ones, or another host before an `@`. In a sentence only words with `https://`, `www.` or a mail address count, and `report.pdf` is a file. What is stuck to the front, such as in `Login:bank.example` or `请看https://…`, doesn't hide the address. `README.md` alone is asked about, because `.md` is a country too.

**Help** (`insert-links-and-anchors`, the part about addresses). Built: links to headings, comments and anchors, whose names are case sensitive. Left out: `/wiki/Project+notes#anchor` without a space, which gives 404 on the test site; addresses of files (C32); links to pages that don't exist yet (C38).

Tests: `addresses`, `old_addresses`, `a_place_in_a_page`, `short_links`, `short_link_elsewhere` (another host with the same code), `plus_and_percent`, `chinese_title`, `false_link`, `honest_links`, `there_and_back` (every address that `link_to` makes is read again), `address_of_a_draft`, `no_address_yet`.

### Task 13: People, groups and profiles (C54)

**Files:** `crates/app/src/wiki/{people,profile}.rs`, `crates/core/src/wiki/{calls,store}/people.rs`.

**Public:** `profile::named(id, account, name, tab, child, cx)` goes around a name or picture: pointing at it shows the card, pressing it opens the profile. `profile::card(…)` is that card for a tooltip, and `profile::open(…)` opens a profile. `Shell::wiki.people` keeps what Confluence said about people. In rich text, `Around::has_profiles` makes mentions do the same. `Store::made_by` and `Store::changed_last_by` give the work of someone.

**Behaviour**
- "People" in the sidebar has the tabs "People" and "Groups" with a search by name. The people that the copy knows come at once. What only Confluence knows comes below them, 50 at a time, so nothing moves. Apps are left out.
- A profile has the picture, e-mail when it is shared, local time, what this person made and what they changed last (20 each), and their groups. Groups open with their members, when you may see those.
- The same card shows on names on the Confluence side: below the title of a page, on comments, mentions, details, posts, start screens, databases, macros, the settings of a space, and in "Watch" and "Restrictions".
- Someone whose account is closed is "Former user". Sync stores that as their name, so it is the same everywhere. An account that Confluence leaves out keeps the name from the copy (`Store::names_of`), also in the page history, "Contributors", "Watch" and "Restrictions", and is "Former user" only when there is none. Its profile says "This account is gone, or you can't see it."
- A link to `/wiki/people/<id>` opens the profile.
- "Profile" in the menu of the account and "Open your profile" in the palette.

**Decided**
- In a dialog a name shows its card and doesn't open the profile, because that would lose what someone was doing there.
- Where a name is inside a longer line of text there is no card: rows of the page history, files, search results, notifications, and "Kim resolved this".
- "Changed last" has what nobody else changed since. The copy only knows the last one who changed a page.
- What Confluence says about someone is kept for ten minutes, and only until Jirst closes. Without a connection after a start, a profile has the name and the work from the copy.
- `users-bulk` leaves out an account that doesn't exist. Whether it also leaves out one that you can't see isn't known, so a missing account never replaces a name. With a dead login it gives 404, so nobody becomes a former user because of that.
- Sync also stores which accounts are apps. They keep their name on what they made, and aren't in "People". A copy from before that asks again at the next start.
- In the rows of macros and databases a name is no Tab stop, because a long list would have hundreds. With the keyboard, someone finds the profile through "People".
- Former users aren't in lists to choose from, because they all have the same name.
- The setting for cards on content is also for cards on names.

**Help**

| In Confluence (`search-the-people-directory`, `edit-your-profile`) | Here |
|---|---|
| The people directory in the sidebar, and searching people | Built |
| Teams of Atlassian | Left out, Confluence has no API for them. Groups are built |
| Adding people or teams | Left out, for administrators in the browser |
| Your own profile from your picture | Built, in the menu of the account |
| Someone else's profile from their name or picture | Built |
| Changing your name, picture and e-mail address | Left out, no API. "Manage your account" opens the browser |

Tests: `person_with_their_work`, `person_without_email`, `group_you_may_not_see`, `former_user`, `dead_login_is_no_former_user`, `offline`, `search_people`, `card_on_a_name`, `no_cards`, `mentions`, `own_profile`, `work_of_a_person`, `keyboard`, `spoken`, `accounts_of_every_kind`, `names_of_accounts`, `apps_are_known`, `app_goes_from_an_open_list`, `people_in_a_field`, `name_in_a_dialog`, `picture_in_a_row`, `link_to_a_profile`.

Its tests ran on 2026-12-28, and the final check (C59) tried it.

### Task 14: Smart links, embeds and macros with files (C55)

**Files:** Create `crates/core/src/wiki/macros/{files,links}.rs`, `crates/app/src/wiki/macros/{files,links}.rs`. An embed of a page is in `reuse.rs`, because it is an include in a frame.

**Behaviour**
- **Smart links:** a link in a line shows the title from the copy, as before. A card has the icon, title, kind, space, last change and first words. For a work item it has its key, name, status, type and who does it.
- An embed of a page or blog post shows its text in a frame, at most 60 blocks. An embed of anything else, of an older version, of the page itself, or in another page is a card. So nothing draws without an end.
- What isn't in the copy says "Jirst doesn't have what this link goes to, or you can't see it", without the address, because that can have the title in it.
- **Web pages, YouTube and others:** a box with the name of the site, the address and "Open in browser". Nothing loads by itself. Cards to elsewhere, `widget`, `iframe` and the macros of Google Drive all use it. Only `http` and `https` open.
- `attachments` and `space-attachments` are a table that sorts by its headings, 20 rows to a page. Pressing a name opens the file. The button below it goes to the list of files (C32), where someone adds, renames, labels, deletes and saves them, and filters those of a space.
- `gallery` is a grid with the comments below the pictures. It is one Tab stop with arrows, and a picture opens large with the others around it. It shows 24 at first, because Confluence only gives whole pictures, and an icon for one of more than 10 MB.
- `viewpdf`, `viewdoc`, `viewxls`, `viewppt`, `view-file` and `multimedia` show their file as a file in the text does: a film with a frame of it, the others with their name and "Open".
- What waits to be sent counts: a new file, another name, a deleted one.
- Labels of files don't come with sync, and sync doesn't hear that one changed. A macro that shows them or filters by them asks each time the page comes on the screen, and again after that page changed. Without an answer, or with one that lacks a new file, it asks again after 30 seconds and then twice as long each time, six times in all. It starts over when the connection is back. Until then it says what it doesn't know.

**Public:** `Out::{Gallery, Web, Link}`, `Table::files`, `Around::labels_of`, `Open::InGallery`. `Macros::card` gets whether it is an embed.

**Measured** on 2026-12-28 in the space C55, one macro of a kind at a time: see `confluence.md`. `files_macro_with_patterns`, `files_of_a_space` and `galleries` have the same files and answers. The order of the files is Confluence's, also where the help says something else.

**Help**, read on 2026-12-28.

| Page | Built | Left out, and why |
|---|---|---|
| `get-started-with-smart-link-embeds` | a smart link in the content tree: making one (C29), its page with the address and "Open link" (C17) | playing or previewing what it goes to: it would load another site |
| `what-data-is-sent-and-received-when-pasting-a-smart-link` | the title when the link goes to this site | everything about other sites: Jirst sends them nothing. A card with its own title can't be saved, so the address is all that a page has |
| `insert-the-attachments-macro` | patterns, labels, order, another page, and the form | uploading, labels, deleting, previews and "download all" in the macro itself: the button goes to the list that has them. Older versions are there too, and a line says so. The number of rows: its name in the page isn't documented |
| `insert-the-gallery-macro` | all choices | inserting: Confluence is removing it |
| `insert-the-space-attachments-macro` | the space and the list | the filters in the page: they are behind the button. Inserting: as for the gallery |
| `insert-the-pdf-macro`, `insert-microsoft-office-macros` | the file and its page | what is in the file: it opens in the program for it. Inserting: Confluence is removing them, except Excel, and a file goes in the text itself (C38) |
| `insert-the-multimedia-macro` | the film with its size in pixels | starting by itself, sizes in percent |
| `insert-the-widget-connector-macro`, `insert-the-iframe-macro` | the box and the forms | the page itself, so its size, border and scrolling do nothing here |
| `insert-the-google-drive-macro` | the box | the document, and signing in to Google |
| `use-macros-to-add-visuals-and-images-to-confluence-pages` | a list of pages | carousel, cards and roadmap planner: their parameters aren't documented |
| `use-macros-to-include-media-on-confluence-pages`, `use-macros-to-add-development-info-on-confluence-pages` | lists of pages | Assets: the test site has none, so its list is a link |
| `insert-the-jira-timeline-macro` | the box with its address | the timeline in the page: that screen needs its board, filters and keys around it |

An icon in front of a link in a line is left out: a line of text can't have a picture in it.

Comments show smart links, cards and embeds in the same way. The name in "changed on 3 Dec by Kim" of a card is only words, without the card of C54.

Tests, in the core: `embed_of_a_restricted_page`, `embed_in_an_embed`, `title_from_the_copy`, `nothing_loads_by_itself`, `files_macro_with_patterns`, `files_of_a_space`, `labels_that_nobody_asked_for`, `a_file_that_waits`, `galleries`, `one_file`. In the window: `a_gallery_with_the_keyboard`, `files_of_a_page`, `labels_from_elsewhere`, `cards`, `cards_in_a_comment`, `a_card_in_columns`. What a screen reader hears is in all of these.

### Task 15: Task and decision reports, and synced blocks (C56)

**Files:** Create `crates/core/src/wiki/macros/{tasks,synced}.rs`, `crates/core/src/wiki/store/parts.rs`, `crates/app/src/wiki/macros/{tasks,synced}.rs`.

**Behaviour**
- **Task report:** `tasks-report-macro` asks `tasks(Of::…)` of C14 for each space and page it names, one after the other, and keeps an answer for a minute while someone looks. Until the first answer, and offline, it has only the tasks of this person and says so. After a failed question the old rows stay, with "Not up to date" and "Try again".
- A report about the whole site asks per person when it names people. Without people, and with a label that has a `:`, Confluence works it out.
- **Ticking** goes through `Shell::tick_task` (C42). The row stays, so another press takes it back. An answer from before the tick arrived doesn't undo it. In an included page the report is a link to that page.
- **Decision report:** `decisionreport` comes from the texts in the copy. The table `part` says which texts have a decision, so a report reads only those.
- **Synced blocks:** the frame of descriptions, with "From" and the title of the page, when that page changed, and "Edit in browser" for who may edit it. The source can be on a page or in a work item, for a copy on a page and for one in a work item. Its macros are worked out for the page of the source, through `reuse::take`. In a work item macros stay as they are, because no text there works them out.
- A source is found by the whole id in the copy, or by what comes after its last `/`. A copied page has the same source. An id like `confluence-page/{page}/{source}` counts only for that page, and never for a work item. For another id the oldest page counts.
- When the page of a source is gone or hidden, its words and title leave the screen at once.
- **Export:** Confluence works out the task report, because the copy has only the tasks of this person. A copy of a synced block is "Synced text" there.

**Public:** `macros::{task_report, TaskReport, TaskTable, TaskNews, synced_source, SyncedSource}`, `Cell::{Task, Due}`, `Store::synced_source`. `Around::synced` gives a `Synced`: there, still looked for, or missing. `PageMacros::synced` keeps them for a page.

**Measured** on 2026-12-28 in the space C56 of the test site, with `export_view`. The settings are in [confluence.md](../../../.agents/skills/atlassian-api/confluence.md).

**Different on purpose:** the whole decision report is there without waiting for Confluence's index, which was minutes behind.

**Forms:** both can be inserted. A new one is about the space of the page. Spaces are kept as keys and pages as ids, and `spaceAndPage`, which only Confluence's own form reads, goes along.

**Help**, read on 2026-12-28 through a summary of each page.

| Page | Left out |
|---|---|
| `insert-the-task-report-macro` | The template "Task report" with its button |
| `insert-the-decision-report-macro` | Nothing |
| `use-macros-to-add-reporting-info-to-confluence-pages` | Nothing here: it is about content properties and lists of people (C50) |
| `reuse-content-with-synced-blocks` | Making a source, "Synced locations", "Unsync everywhere" and asking for access: there is no API. Ticking a task inside a copy. A macro inside a source, which Confluence wraps when it saves: only a link to the page shows. The full title on hover: the title is never cut |

| Test | Asserts |
|---|---|
| `report_over_two_spaces`, `before_the_answer` | several spaces and pages, each task once; what shows before Confluence answers |
| `choices_of_a_task_report`, `what_a_task_report_cannot_say` | the measured order, filters and columns; what goes to Confluence |
| `ticked_here`, `refused_tick` (core); `tick_in_a_report`, `refused_tick_in_a_report` (app) | a tick stays when it arrives and goes when it is refused; the keyboard stays on the box |
| `task_ticked_elsewhere` | a task that someone else did is gone after a minute |
| `task_report_without_a_connection` | the line below it, "Try again", and a lost page |
| `decisions_as_confluence_does` | by title, undecided ones too, no empty ones, and the limit counts pages |
| `source_of_a_synced_block`, `source_that_includes_its_copy` | the page that the id names, someone who may only look, a loop |
| `synced_source_changes`, `synced_from_a_restricted_page`, `synced_between_jira_and_confluence` | new words come in, nothing stays of a lost page, both directions |
| `places_of_a_task_report`, `places_of_a_new_task_report` | the form writes keys and ids, and `spaceAndPage` goes along |

What a screen reader says is checked in those app tests, and not in a test `spoken` of its own.

## Five cases that must not go wrong

1. A page with 400 pictures and 60 macros on a slow connection: the text is there at once and what you read never moves.
2. You read offline on a train. Every page, list and search that was there before works, and what isn't says since when.
3. A colleague restricts a page. Within one comparison its title is nowhere: tree, recent, search, related, macros, notifications, links in work items.
4. An address with a long title, Chinese letters and `+` and `%2F` in it opens the right page.
5. Everything on these screens works with only a keyboard, at 720 pixels and in dark.
