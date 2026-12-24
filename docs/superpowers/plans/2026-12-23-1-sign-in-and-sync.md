# Sign-in and sync implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Windows app you sign in to with an API token, which copies your whole Jira site to an encrypted file, keeps it up to date and lists your spaces and boards.

**Architecture:** `jirst-core` holds the Jira client, the local copy and sync, and knows nothing about the screen. One background thread syncs with plain blocking requests and writes to SQLite. The GPUI app reads through its own connection and redraws when sync sends an event.

**Tech stack:** Rust 1.100.1 (edition 2024), gpui-kit 1.1.0, rusqlite 0.44 (SQLCipher), ureq 3.6, keyring 4.2, chrono 0.4, serde_json 1, async-channel 2.5, getrandom 0.4, dirs 7, thiserror 2. Tests: tempfile 3, tiny_http 0.12.

**Spec:** [2026-12-23-part-1-boards-design.md](../specs/2026-12-23-part-1-boards-design.md)

This is the first of three plans for part 1. It covers feature map rows F001 to F005, F009 and F010. Plan 2 covers JQL and boards. Plan 3 covers the work item panel, dragging, comments, search and pending edits.

## Global constraints

- Only documented Jira APIs ([ADR 0002](../../adr/0002-official-jira-apis-only.md)).
- `jirst-core` never depends on GPUI.
- Names in the code and on screen follow [GLOSSARY.md](../../../GLOSSARY.md). "Space", "work item" and "work type" everywhere except in raw Jira API fields.
- Tokens and Jira content never go into logs, error texts or `Debug` output.
- No real Jira data in the repo. Tests use made-up people and work items.
- Nothing in this plan writes to Jira.
- The code compiles on Windows, Mac and Linux. Windows is where the app is tried.
- All code is our own. MIT license.

## Review focus

1. Jira answers a bad token with an empty list instead of an error. The local copy must stay as it is. (Task 5)
2. The laptop slept for three days. The first check after waking must ask for all three days. (Task 5)
3. Someone pastes a full board link, or an address outside Atlassian, as the site. The first works. The second is refused before the token is sent. (Task 2)
4. A work item changes while the first copy is running. The local copy must end with the newest version. (Task 4)
5. The app is started twice. The second one says Jirst is already running and closes. (Task 6)

## Changed while building

- **Every check asks Jira who we are before `changes_since` moves.** Jira answers a search with a dead token with an empty list, so an empty answer proves nothing.
- **The account is checked after reading, not before**, in `refresh_references`, `first_copy` and `compare_ids`. That also covers a token that stops working halfway. When Jira lists no work items at all while the local copy has some, `compare_ids` asks a second time before it removes them.
- **A part of sync that fails doesn't stop the others.** Changes, lists and removals each run, and the first error is reported. Lists and removals wait 5 minutes after a failure. A sign-in error or a request to slow down still ends the round.
- **Large sites:** sync itself counts the site before the first copy and sends `ChooseSpaces`. That works the same after signing in, after "Copy again" and after a restart. Chosen spaces are stored and queried by id: a space can get another key, and Jira finds nothing for an unknown key without giving an error.
- **Rows in the sidebar stay under the pointer** when a click adds rows above them, as far as the list can scroll. A double-click counts once. For the same reason a starred board stays listed under its space.
- **On a large site the sidebar lists only the chosen spaces**, because boards of the others would be empty.
- **Extra event `Failed { reason }`** for errors that aren't about the connection or the sign-in.
- **`remove_work_items` gives back the keys** it removed, so the event can name them.
- **Boards without permission** count as empty, for people without a licence for software spaces. For the other lists it is an error, and the old list stays.
- **`JIRST_DIR`** points Jirst to another data folder. `scripts/drive.sh` uses it to try the Windows app without touching the owner's data.
- **OpenSSL makes the first Windows build of each slot slow** (17 minutes). After that it is seconds, so don't clean `%USERPROFILE%\jirst-build`.
- **Known limits:** if Windows deletes the token but then refuses to delete the key of the local copy, signing out can't be finished after a restart. The encrypted copy stays until the same account signs in again. A work item that was hidden, changed and shown again within 10 minutes keeps its old version until its next change. A page of 100 work items has to arrive within 60 seconds. On a site with few boards the sidebar can't scroll, so rows still move when you open or star a board. If one of the lists keeps failing, the first copy doesn't start. After starting without a connection, lists and removals wait 5 minutes.

## Files

| File | Holds |
|---|---|
| `Cargo.toml`, `rust-toolchain.toml`, `LICENSE`, `.gitignore` | Workspace setup |
| `scripts/win.sh` | Runs cargo on Windows from WSL |
| `crates/core/src/site.rs` | Site address parsing |
| `crates/core/src/api.rs` | Jira client and its errors |
| `crates/core/src/model.rs` | Types shared by the client, local copy and app |
| `crates/core/src/store.rs` | The local copy |
| `crates/core/src/session.rs` | Keychain, data folder, sign in and out |
| `crates/core/src/sync.rs` | First copy, changes, removals, timing |
| `crates/core/src/fake_jira.rs` | Test-only Jira server |
| `crates/app/src/main.rs` | Startup and the window |
| `crates/app/src/sign_in.rs` | Sign-in and space choice screens |
| `crates/app/src/shell.rs` | Main window: sidebar, empty board area, status bar |
| `crates/app/src/testing.rs` | What the screen tests share |
| `crates/core/examples/copy_site.rs`, `make_site.rs` | Copy a real site and print sizes; make a large made-up copy |
| `scripts/drive.sh` | Drives the Windows app: input and screenshots |

---

### Task 1: An empty window on Windows

**Files:** Create `Cargo.toml`, `rust-toolchain.toml`, `LICENSE`, `.gitignore`, `scripts/win.sh`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/app/Cargo.toml`, `crates/app/src/main.rs`

**Interfaces:**
- Produces: packages `jirst-core` and `jirst`; `scripts/win.sh <cargo arguments>`.

- [x] **Step 1: Windows tools.** Rust, Strawberry Perl (for building OpenSSL) and Visual Studio Build Tools, installed on 2026-12-24 with winget.

- [x] **Step 2: Rust and the GPUI packages in WSL.** Installed on 2026-12-24.

- [x] **Step 3: Create the workspace.** `rust-toolchain.toml` pins channel `1.100.1` with rustfmt and clippy. Workspace lints forbid `unsafe_code`. `crates/core` uses rusqlite with `bundled-sqlcipher` on Mac and `bundled-sqlcipher-vendored-openssl` elsewhere. `crates/app` uses `gpui-kit = "=1.1.0"`, with `test-support` as a dev-dependency.

- [x] **Step 4: `scripts/win.sh`** exists. Fix it here if it doesn't hold up.

- [x] **Step 5: Write the failing test** in `crates/app/src/main.rs`

```rust
#[gpui_kit::test]
fn window_shows_the_app_name(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| EmptyWindow);
    view.read_with(cx, |view, _| assert_eq!(view.title(), "Jirst"));
}
```

Run: `cargo test -p jirst`. Expected: fails, `EmptyWindow` not found.

- [x] **Step 6: Implement `EmptyWindow`** with `title(&self) -> &'static str`, drawn in the centre. Open it with `gpui_kit::application().with_assets(..)`, `gpui_kit::init` and `gpui_kit::open_window`. Window title "Jirst", size 1280 by 800. No console window in release builds.

- [x] **Step 7: Verify on both systems**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`. Expected: passes.
Run: `scripts/win.sh run -p jirst`. Expected: a Windows window titled "Jirst". Take a screenshot.

- [x] **Step 8: Commit** `feat: empty window on Windows`. Set F001 to `done` in the feature map.

---

### Task 2: Site address and Jira client

**Files:** Create `crates/core/src/{site,api,model,fake_jira}.rs`

**Interfaces:**
- Produces:

```rust
// site.rs
pub struct SiteUrl(String);                       // "https://example.atlassian.net"
impl SiteUrl { pub fn parse(input: &str) -> Result<SiteUrl, SiteError>; pub fn host(&self) -> &str; }

// model.rs
pub struct Token(String);                         // Debug prints "Token(***)"
pub struct Credentials { pub site: SiteUrl, pub email: String, pub token: Token }
pub struct Account { pub account_id: String, pub display_name: String }
pub struct WorkItem { pub id: u64, pub key: String, pub space_key: String,
                      pub updated: DateTime<Utc>, pub fields: serde_json::Value }
pub enum RefKind { Space, Board, Filter, Status, Field, WorkType, Priority }
pub struct Reference { pub kind: RefKind, pub id: String, pub name: String, pub json: serde_json::Value }

// api.rs
pub enum ApiError { SignIn, NotAllowed, NotFound, SlowDown { wait: Duration }, Offline,
                    Refused { status: u16, messages: Vec<String> }, Unexpected(String) }
pub struct Page { pub items: Vec<serde_json::Value>, pub next: Option<String> }
impl Client {
    pub fn new(credentials: Credentials) -> Client;
    pub fn myself(&self) -> Result<Account, ApiError>;
    pub fn search(&self, jql: &str, fields: &str, max: u32, next: Option<&str>) -> Result<Page, ApiError>;
    pub fn work_items(&self, ids: &[u64]) -> Result<Vec<WorkItem>, ApiError>;   // batches of 100
    pub fn complete(&self, raw: serde_json::Value) -> Result<WorkItem, ApiError>;
    pub fn count(&self, jql: &str) -> Result<u64, ApiError>;
    pub fn references(&self, kind: RefKind) -> Result<Vec<Reference>, ApiError>;
}
```

- [x] **Step 1: Write the failing site tests**

```rust
#[test] fn accepts_what_people_paste() {
    for input in ["example", "example.atlassian.net", " https://example.atlassian.net/ ",
                  "http://EXAMPLE.atlassian.net", "https://example.atlassian.net/jira/software/c/projects/AB/boards/7?x=1"] {
        assert_eq!(SiteUrl::parse(input).unwrap().host(), "example.atlassian.net", "{input}");
    }
}
#[test] fn refuses_other_hosts() {
    for input in ["", "example.com", "https://example.atlassian.net.evil.com", "https://evil.com/example.atlassian.net",
                  "https://me@evil.com", "a b"] {
        assert!(SiteUrl::parse(input).is_err(), "{input}");
    }
}
```

- [x] **Step 2: Implement `SiteUrl::parse`.** The result is always `https`. Allowed hosts are exactly one name before `.atlassian.net`.

- [x] **Step 3: Write `fake_jira.rs`** (only under `#[cfg(test)]`), a `tiny_http` server on 127.0.0.1:

```rust
FakeJira::start() -> FakeJira
fake.client() -> Client                              // a private constructor allows http here only
fake.set_items(Vec<Value>); fake.set_references(RefKind, Vec<Value>)
fake.set_token_valid(bool); fake.answer_as_anonymous(bool)
fake.fail_next(status: u16, headers: &[(&str, &str)])
fake.before_page(n: usize, f: impl FnOnce(&FakeJira) + Send + 'static)
fake.requests() -> Vec<String>                       // method, path and decoded query
```

It understands only the JQL that sync sends: `project in (..)`, `created >=`, `updated >= "-Nm"`, `updated <= "-Nm"` and `ORDER BY updated DESC`.

- [x] **Step 4: Write the failing client tests**

| Test | Asserts |
|---|---|
| `sends_basic_auth` | `myself()` returns the account when email and token match |
| `bad_token_is_sign_in_error` | 401 gives `ApiError::SignIn` |
| `rate_limit_gives_wait_time` | 429 with `Retry-After: 7` gives `SlowDown { wait: 7 s }`; without the header, 30 s |
| `server_error_is_offline` | 503 and a refused connection both give `Offline` |
| `refusal_keeps_jiras_reason` | 400 with `{"errorMessages":["No such field"]}` gives `Refused` with that text |
| `does_not_follow_redirects` | a 302 to another host gives `Unexpected`, and that host gets no request |
| `gets_all_comments` | an item with `comment.total` 120 and 20 included ends with 120 comments, without duplicates |
| `drops_empty_fields` | `null` fields and `avatarUrls` other than `48x48` are gone after `complete` |
| `reads_all_pages_of_boards` | 120 boards over 3 pages give 120 references |
| `token_never_in_debug` | `format!("{credentials:?}")` doesn't contain the token |

- [x] **Step 5: Implement `Client`.** It makes one attempt per call and never sleeps; sync decides when to try again. Timeouts: 10 s to connect, 60 s in total. Redirects are off. Endpoints:

| Call | Endpoint |
|---|---|
| `myself` | `GET /rest/api/3/myself` |
| `search` | `GET /rest/api/3/search/jql` |
| `work_items` | `POST /rest/api/3/issue/bulkfetch` |
| `complete` | `GET /rest/api/3/issue/{key}/comment`, only when comments are missing |
| `count` | `POST /rest/api/3/search/approximate-count` |
| Space, Filter | `GET /rest/api/3/project/search`, `GET /rest/api/3/filter/search?expand=jql` |
| Status, Field, WorkType, Priority | `GET /rest/api/3/status`, `/field`, `/issuetype`, `/priority` |
| Board | `GET /rest/agile/1.0/board` |

- [x] **Step 6: Run `cargo test -p jirst-core`.** Expected: all pass. **Commit:** `feat: Jira client`.

---

### Task 3: Encrypted local copy

**Files:** Create `crates/core/src/store.rs`, `crates/core/src/session.rs`

**Interfaces:**
- Consumes: `WorkItem`, `Reference`, `RefKind`, `Credentials`, `Account`, `Client::myself`.
- Produces:

```rust
// store.rs
pub struct DbKey([u8; 32]);
impl Store {
    pub fn open(path: &Path, key: &DbKey) -> Result<Store, StoreError>;   // StoreError::WrongKey when unreadable
    pub fn save_work_items(&mut self, items: &[WorkItem]) -> Result<(), StoreError>;   // newest `updated` wins
    pub fn work_item(&self, key: &str) -> Result<Option<WorkItem>, StoreError>;
    pub fn work_item_ids(&self) -> Result<HashSet<u64>, StoreError>;
    pub fn remove_work_items(&mut self, ids: &[u64]) -> Result<(), StoreError>;
    pub fn replace_references(&mut self, kind: RefKind, all: &[Reference]) -> Result<(), StoreError>;
    pub fn references(&self, kind: RefKind) -> Result<Vec<Reference>, StoreError>;     // by name
    pub fn setting(&self, name: &str) -> Result<Option<String>, StoreError>;
    pub fn set_setting(&mut self, name: &str, value: &str) -> Result<(), StoreError>;
}

// session.rs
pub trait Secrets { fn get(&self, name: &str) -> Result<Option<String>, SecretsError>;
                    fn set(&self, name: &str, value: &str) -> Result<(), SecretsError>;
                    fn delete(&self, name: &str) -> Result<(), SecretsError>; }
pub struct Keychain;                                 // implements Secrets, service name "Jirst"
pub struct Session { pub credentials: Credentials, pub account: Account, pub db_path: PathBuf, pub db_key: DbKey }
pub fn sign_in(dir: &Path, secrets: &dyn Secrets, client: &Client, credentials: Credentials) -> Result<Session, SessionError>;
pub fn resume(dir: &Path, secrets: &dyn Secrets) -> Result<Option<Session>, SessionError>;
pub fn sign_out(dir: &Path, secrets: &dyn Secrets, session: Session) -> Result<(), SessionError>;
```

- [x] **Step 1: Write the failing tests**, with an in-memory `Secrets`:

| Test | Asserts |
|---|---|
| `keeps_work_items_after_reopening` | saved items come back equal after closing and opening |
| `file_is_unreadable_without_the_key` | the file bytes contain neither a saved summary nor `SQLite format 3` |
| `wrong_key_is_reported` | another key gives `StoreError::WrongKey`, and the file is unchanged |
| `older_version_never_overwrites_newer` | saving `updated` 10:00 after 11:00 keeps 11:00 |
| `reading_works_while_writing` | a second `Store` reads during an open write |
| `sign_in_checks_the_token_first` | a bad token gives `SignIn` and leaves no files or secrets |
| `signing_in_again_keeps_the_copy` | a new token for the same account keeps the db key and work items |
| `sign_out_removes_everything` | no database files, no session file, no secrets |
| `no_keychain_stores_nothing` | failing `Secrets` gives `SessionError::NoKeychain` and leaves no files |

- [x] **Step 2: Implement `Store`.** Tables: `work_item(id INTEGER PRIMARY KEY, key TEXT UNIQUE, space_key, updated INTEGER, fields TEXT)`, `reference(kind, id, name, json, PRIMARY KEY(kind, id))`, `setting(name PRIMARY KEY, value)`. The key goes in as `PRAGMA key = "x'<64 hex>'"` before anything else. Then `journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`. `PRAGMA user_version = 1` marks the layout. A moved work item keeps its id and gets a new key, so saving has to free an old row that still holds that key.

- [x] **Step 3: Implement `session.rs`.** The data folder is `dirs::data_local_dir()/Jirst`. `session.json` there holds site, email, account id and display name, no secrets. The database is `<host>-<account id>.db`. Secrets are named `<host>/<account id>/token` and `/db-key`.

- [x] **Step 4: Run `cargo test -p jirst-core` here and with `scripts/win.sh test -p jirst-core`.** Expected: all pass on both; the Windows run proves the encrypted database builds there. **Commit:** `feat: encrypted local copy`.

---

### Task 4: First copy of a site

**Files:** Create `crates/core/src/sync.rs`

**Interfaces:**
- Consumes: `Client`, `Store`.
- Produces:

```rust
pub enum SyncEvent { ReferencesChanged, WorkItemsChanged { keys: Vec<String> },
                     Progress { done: u64, total: u64 }, Synced { at: DateTime<Utc> },
                     Waiting { until: DateTime<Utc> }, Offline, SignInNeeded }
pub struct Syncer { /* client, store, account id, event sender */ }
impl Syncer {
    pub fn new(client: Client, store: Store, account: Account, events: async_channel::Sender<SyncEvent>) -> Syncer;
    pub fn refresh_references(&mut self) -> Result<(), SyncError>;
    pub fn first_copy(&mut self, now: impl Fn() -> DateTime<Utc>) -> Result<(), SyncError>;
}
pub fn choose_spaces(store: &mut Store, keys: &[String]) -> Result<(), StoreError>;
```

- [x] **Step 1: Write the failing tests**

| Test | Asserts |
|---|---|
| `copies_every_work_item` | 250 items on the fake end up in the store |
| `newest_first` | after one page, the store holds the 100 most recently changed |
| `continues_after_an_interruption` | `Offline` on page 3, then a second `first_copy` completes, and pages 1 and 2 aren't fetched again |
| `change_during_the_copy_is_not_lost` | an item from the last page changes before page 2; after `first_copy` and one `fetch_changes` (Task 5) the store has the new version |
| `copies_only_chosen_spaces` | after `choose_spaces(["AB"])`, only `AB` items are asked for and stored |
| `empty_site_finishes` | no items gives `Synced`, not an error |

`change_during_the_copy_is_not_lost` stays `#[ignore]` until Task 5.

- [x] **Step 2: Implement.** References first, then work items with `fields=*all`, 100 at a time.
  - Query: `<scope> ORDER BY updated DESC`. Scope is `created >= "1970-01-02"`, or `project in ("AB", "CD")` when spaces were chosen. Jira refuses queries without any restriction.
  - Save each page in one transaction, together with setting `first_copy_oldest`.
  - Continue with `<scope> AND updated <= "-Nm"`. N is the whole minutes since `first_copy_oldest`, minus 1, and at least 0. Relative times avoid Jira reading a date in the user's time zone.
  - Save the start time as setting `changes_since` before the first page. Set `first_copy_done` at the end.

- [x] **Step 3: Try it on the test site.** Add `crates/core/examples/copy_site.rs`, which reads `JIRST_SITE`, `JIRST_EMAIL` and `JIRST_TOKEN_FILE`, copies to a temporary folder, and prints counts, duration and file size. It prints no Jira content. Create at least 120 work items on the test site first with `scripts/test-jira.sh`, so there is more than one page.

Expected: the count equals what Jira shows for the site.

- [x] **Step 4: Run all tests. Commit:** `feat: first copy of a site`.

---

### Task 5: Staying up to date

**Files:** Modify `crates/core/src/sync.rs`

**Interfaces:**
- Produces:

```rust
pub fn minutes_to_ask(since: DateTime<Utc>, now: DateTime<Utc>) -> i64;
impl Syncer {
    pub fn fetch_changes(&mut self, now: DateTime<Utc>) -> Result<(), SyncError>;
    pub fn compare_ids(&mut self) -> Result<(), SyncError>;
}
pub enum Command { Focused(bool), Now, Stop }
pub struct SyncHandle { /* command sender, thread */ }
impl SyncHandle { pub fn start(syncer: Syncer) -> SyncHandle; pub fn send(&self, command: Command); pub fn stop(self); }
```

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn asks_for_the_whole_gap_plus_two_minutes() {
    let t = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
    assert_eq!(minutes_to_ask(t("2026-01-05T10:00:00Z"), t("2026-01-05T10:00:15Z")), 3);
    assert_eq!(minutes_to_ask(t("2026-01-02T10:00:00Z"), t("2026-01-05T10:00:00Z")), 4322);
    assert_eq!(minutes_to_ask(t("2026-01-05T10:00:00Z"), t("2026-01-05T09:00:00Z")), 1440); // clock went back
}
```

| Test | Asserts |
|---|---|
| `picks_up_a_change` | a changed summary reaches the store, and `WorkItemsChanged` names only that key |
| `unchanged_items_send_no_event` | the two-minute overlap returns an item we already have, and nothing is sent |
| `removes_deleted_items` | an item gone from Jira is gone after `compare_ids` |
| `fetches_items_that_became_visible` | an id we don't have is fetched, however old it is |
| `anonymous_answer_deletes_nothing` | with `answer_as_anonymous(true)`, `compare_ids` gives `SignInNeeded` and the store is unchanged |
| `half_a_list_deletes_nothing` | `Offline` on page 2 of the ids leaves the store unchanged |
| `failed_check_is_repeated_in_full` | after `Offline`, the next check still starts from the last success |
| `waits_as_long_as_jira_asks` | after `Retry-After: 2`, no request for 2 s, and `Stop` still works at once |
| `sign_in_error_stops_asking` | after a 401, one `SignInNeeded` and no more requests |

- [x] **Step 2: Implement.**
  - `fetch_changes` asks `<scope> AND updated >= "-Nm" ORDER BY updated DESC` and moves `changes_since` only after every page is saved.
  - `compare_ids` first calls `myself()` and checks the account id. Then it reads all ids with `fields=id`, 5000 per page. It removes nothing unless every page arrived. If Jira returns no ids at all while we have some, it removes nothing and sends `SignInNeeded`.
  - Remove `#[ignore]` from the Task 4 test.

- [x] **Step 3: Implement the loop.** Changes every 15 s with the window in front, every 60 s otherwise. Ids every 10 minutes. References every 60 minutes. `Focused(true)` and `Now` check at once. `Offline` retries after 5, 10, 20, then every 60 s. It waits on the command channel with a timeout, so commands always get through.

- [x] **Step 4: Run all tests. Commit:** `feat: keep the local copy up to date`. Set F003, F004 and F005 to `done`.

---

### Task 6: Signing in and out

**Files:** Create `crates/app/src/sign_in.rs`. Modify `crates/app/src/main.rs`

**Interfaces:**
- Consumes: `session::{sign_in, resume, sign_out}`, `Client::count`, `sync::choose_spaces`, `SyncHandle`.
- Produces: `SignIn` and `ChooseSpaces` views. `App` with `enum Screen { SignIn, ChooseSpaces, Main }` and `pub fn screen(&self) -> Screen`.

- [x] **Step 1: Write the failing screen tests**, with an in-memory `Secrets` and a stubbed sign-in function:

| Test | Asserts |
|---|---|
| `sign_in_button_needs_all_three_fields` | disabled until site, email and token are filled |
| `wrong_site_is_explained_before_sending` | `example.com` shows "Use your Atlassian address, like example.atlassian.net", and the sign-in function isn't called |
| `bad_token_keeps_what_you_typed` | shows "Jira didn't accept this email and token", and site and email stay filled |
| `starts_on_the_main_screen_when_signed_in` | with a saved session, the first screen is `Main` |
| `large_site_asks_for_spaces` | a count of 50,001 goes to `ChooseSpaces`; 50,000 goes to `Main` |
| `sign_out_asks_first` | the first click shows a question, and data goes only after confirming |

- [x] **Step 2: Build the sign-in screen.** Fields: Site, Email, API token (hidden characters). The link "Create an API token" opens `https://id.atlassian.com/manage-profile/security/api-tokens`. Enter submits. Network calls run on a background thread. With no internet it says "Can't reach Jira. Check your connection." With no keychain it says "Jirst can't reach this computer's keychain, so it can't store your sign-in safely."

- [x] **Step 3: Handle a database that can't be opened.** On `StoreError::WrongKey`, show "The local copy can't be opened." with a "Copy again" button that deletes only the database file and starts over.

- [x] **Step 4: Allow one running app.** Hold `File::try_lock` on `jirst.lock` in the data folder. If it's taken, show "Jirst is already running." and quit. Test `second_start_is_refused` in core as `session::lock(dir: &Path) -> Result<Lock, AlreadyRunning>`.

- [x] **Step 5: Try it on Windows** with the test site: sign in, close, open again (no sign-in), start a second one (refused), sign out (data folder empty). Take a screenshot of each screen in light and dark.

- [x] **Step 6: Commit:** `feat: sign in and out`. Set F002 to `done`.

---

### Task 7: Main window with spaces and boards

**Files:** Create `crates/app/src/shell.rs`, `crates/core/examples/make_site.rs`

**Interfaces:**
- Consumes: `Store::references`, `Store::setting`, `SyncEvent`, `SyncHandle`.
- Produces: `Shell` with `pub fn open_board(&mut self, board_id: &str, cx: &mut Context<Self>)` and `pub fn current_board(&self) -> Option<&str>`. Plan 2 fills the board area.

- [x] **Step 1: Write the failing screen tests**

| Test | Asserts |
|---|---|
| `boards_are_listed_under_their_space` | board locations decide the group; boards without a space come under "Other boards" |
| `starred_boards_come_first_and_stay` | starring adds a board to Starred, also after a restart; it stays under its space too |
| `opens_on_the_last_board` | after a restart, `current_board()` is the last opened one |
| `last_board_was_deleted` | nothing is selected and nothing crashes |
| `recent_shows_the_last_five` | newest first, without duplicates; opening one that is listed already only moves it at the next start |
| `business_board_opens_the_browser` | a board in a space whose type isn't `software` calls the open-link function and doesn't become current |
| `status_bar_texts` | "Copying 1,200 of 8,393 work items", "Synced just now", "Synced 4 min ago", "Offline. Showing what's stored.", "Jira asked us to wait 30 s", "Sign in again to keep syncing" |

- [x] **Step 2: Build the window** as sketched in the spec: sidebar with Starred, Recent and Spaces, the board's name above an empty board area, status bar at the bottom. The sidebar can be resized and scrolls with 500 boards. It follows the system's light or dark setting. A menu under your name has "Sync now" and "Sign out". Clicking "Sign in again" asks only for a new token.

- [x] **Step 3: Connect sync.** Start it after sign-in. Send `Focused` when the window gets or loses focus. Stop it when the app closes.

- [x] **Step 4: Measure starting.** `make_site.rs` creates a local copy with 10,000 made-up work items, 40 spaces and 200 boards. In release builds, `JIRST_TIMING=1` prints the time from process start to the first drawn sidebar.

Run on Windows, five starts. Expected: each under 1 second. The release build is measured at the end of part 1.

Measured on 2026-12-24 with a debug build: 976, 842, 847, 815 and 817 ms.

- [x] **Step 5: Try it on the test site.** Check that all spaces and boards are there, the count matches Jira, and an edit made with `scripts/test-jira.sh` arrives within 20 seconds. Write down how long the first copy took and the file size per 1,000 work items. Over 25 MB per 1,000 breaks the owner's limit on disk space: find out which fields cause it before going on.

Measured on 2026-12-24: all 135 work items in 2.4 seconds, 4.8 MB per 1,000. An edit arrived after 16 seconds.

- [x] **Step 6: Commit:** `feat: main window with spaces and boards`. Set F009 and F010 to `done`.

- [x] **Step 7: Check Mac.** Add `.github/workflows/ci.yml`, which builds and tests on Mac once a week and by hand (`workflow_dispatch`). Windows and Linux are tested on this computer. Run it once. Expected: green.
