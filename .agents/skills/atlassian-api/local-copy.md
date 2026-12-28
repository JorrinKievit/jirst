# Sync, pending edits and the local copy

## How it works

- One thread syncs (`sync.rs`). Only `edits/send.rs` writes to work items. The app reads through its own connection and draws again on a `SyncEvent`. `Ask` answers a question that someone waits for. Changes to sprints, versions, filters and dashboards go through `site_changes.rs`.
- One encrypted SQLite file per site and account. `LAYOUT` in `store.rs` is its version. A changed table or stored shape gets the next free number, a rewrite, and a test that opens an old copy. Check the number again when you rebase.
- A round: send edits, the first copy if needed, the open board and dashboard, changes, lists every hour, removals every 10 minutes. It asks for changes every 15 seconds with focus and every 60 without.
- `Client` tries once per call. 401 is `SignIn`, 429 and 503 with a wait are `SlowDown`, every other 5xx is `Offline`. So a lasting 500 looks like no connection.
- A pending edit is saved first and laid over Jira's version when it is read. Its states: waiting, sending, sent, refused, conflict, unsure. Edits of one `Subject` go in order.
- Several changes of Confluence content at once: `Store::start_batch(what, count, now)`, and then make the edits with that same `now`. They go out at two per second, and `Store::batches` says how far they are.
- Comments, logged time and new work items carry the property `jirst.edit`, to find them back after a lost answer. Files and notes can't: compare with the ids from before the first try.
- A new work item has a temporary id and a `new:` key. Any table with a work item id belongs in the test `real_id_takes_over`.

## The copy of Confluence

`wiki/store/` is a file of its own (`…-wiki.db`) with the same key. Its layout goes by name: a feature has a `Feature` in its own file with its steps, what it forgets when content or a space goes, and which rows only this computer has. `layout.rs` lists them. `None` in a `Content` means "not known yet", and storing it keeps what is there. `make_wiki_site` fills one.

Changes go through the queue in `wiki/edits.rs`, sent by the thread of `wiki/sync.rs`. A new kind is a `Step`. `Store::tree` already has the moves, trash and archiving that wait; `content` and `children` have the place that the site has. A change in the tree goes through `may_go` in `edits/audience.rs`, which asks when more people would see something. A new page has a temporary id until `take_real_id`, and a table with the id of a content has to be in `TEMPORARY` of `wiki/store/new.rs`. Until then only the edit that makes it can go. The text of a live doc is in the queue from the first letter, and `next_try` holds it until a pause (`wiki/live.rs`); any other edit of that content lets it go. The rows have what Confluence has, and reading lays what waits over them, so inside sync use `read_content` for the row itself. What others did is worked out in `wiki/notices.rs`, from `put_content`, `put_text` and `put_comments`, in the same transaction. `reader` says since when a space counts. What is in databases comes only while someone looks at one, see `wiki/databases/fetch.rs`. Texts of the site go in through `WikiSyncer::take_texts` and never through `put_text` alone, because drafts and waiting publishes lie on them.

`wiki/sync.rs` keeps it fresh on a thread of its own, in parts that are each due at a moment. Everything goes through `WikiAsk::ask`, which finds out whether a 401, 403 or 404 is a dead login, and only there. Whose text is missing follows from the versions in the copy, so nothing has to be remembered for it. A screen says what it shows with `WikiSync::look`, and hears about changes as `SyncEvent::Wiki`.

## Facts that surprised

- `INSERT OR REPLACE` doesn't fire a delete trigger. A rebuilt database starts `AUTOINCREMENT` at 1 again.
- `serde(default)` covers missing fields only: one unknown enum value loses the whole struct. `json_extract` fails on a damaged row: guard it with `json_valid`.
- The store keeps 50 answers of queries. The app keeps 10 screens.
- `ask_jira` can give `Ok` with `failed: true, complete: false`.
- `ReferencesChanged` is sent before `change()` returns its answer. After a reconnect, `WorkItemsChanged` comes before `Synced`.
- `compare_ids` only compares ids, so a change that was missed once never heals.
- Our clock can differ from Jira's: never compare times across them.
