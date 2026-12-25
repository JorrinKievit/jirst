//! Copies a site to a temporary folder and compares our answers to JQL with Jira's, for the
//! queries of the tests and for every saved filter, sub-filter and custom filter on the site.
//! Also compares what each board starts from: the work items that its own filter finds. And what is
//! in its backlog and open sprints.
//! Only reads from Jira, and prints no Jira content.
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     cargo run -p jirst-core --example compare_jql

use std::{collections::HashSet, env, error::Error, fs, thread, time::Duration};

use chrono::Utc;
use jirst_core::{
    api::{ApiError, Client},
    backlog::{self, ListKind},
    board::{
        self, Answers, Backlog, BoardKind, BoardSettings, BoardView, Column, HideDone, Subtasks,
    },
    facts::Index,
    jql::{self, Names},
    model::{Account, Credentials, RefKind, Token},
    query::{Basic, FieldFilter, Test},
    site::SiteUrl,
    store::{DbKey, Store},
    sync::{SyncError, Syncer},
};
use serde_json::Value;

/// What Jira takes in one request.
const ITEMS: usize = 50;
const QUERIES: usize = 10;
/// The newest work items. More of them would take minutes.
const COMPARED: usize = 200;

struct Query {
    /// Tells where it comes from, without its text if that is from the site.
    title: String,
    jql: String,
    /// The tests say that we can answer it.
    ours: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let dir = env::temp_dir().join(format!("jirst-compare-jql-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let result = compare(&client, account, &dir);
    fs::remove_dir_all(dir)?;
    match result? {
        0 => Ok(()),
        wrong => Err(format!("{wrong} queries are wrong").into()),
    }
}

fn compare(client: &Client, me: Account, dir: &std::path::Path) -> Result<usize, Box<dyn Error>> {
    let (path, key) = (dir.join("copy.db"), DbKey::random()?);
    let (events, _) = async_channel::unbounded();
    let store = Store::open(&path, &key)?;
    let mut syncer = Syncer::new(client.clone(), store, me.clone(), events);
    syncer.first_copy(Utc::now)?;
    syncer.refresh_space_lists()?;
    syncer.find_week_start(Utc::now())?;
    let store = Store::open(&path, &key)?;
    for board in store.references(RefKind::Board)? {
        let refreshed = patiently(|| match syncer.refresh_board(&board.id) {
            Err(SyncError::Api(error)) => Err(error),
            other => Ok(other),
        });
        match refreshed {
            Ok(stored) => stored?,
            Err(error) => println!("board {}: {error}", board.id),
        }
    }
    drop(syncer);

    let index = Index::load(&store)?;
    let names = Names::load(&store, &me.account_id)?;
    let mut ids: Vec<u64> = index.iter().map(|item| item.id).collect();
    ids.sort_by_key(|id| std::cmp::Reverse(*id));
    ids.truncate(COMPARED);

    // Jira leaves a field out of work items that don't use it, but still finds its old value.
    let fields = store.references(RefKind::Field)?.into_iter();
    let filled = fields.filter_map(|field| {
        let jql = format!(
            "cf[{}] is not EMPTY",
            field.id.strip_prefix("customfield_")?
        );
        let title = field.id;
        let ours = false;
        Some(Query { title, jql, ours })
    });
    let filled = ask_all(client, &filled.collect::<Vec<_>>(), &ids, &names, &index)?;
    let hidden: HashSet<u64> = filled.into_iter().flatten().flatten().collect();
    ids.retain(|id| !hidden.contains(id));
    println!(
        "left out {} work items with a value that Jira hides",
        hidden.len()
    );

    let queries = queries(&store, &index, &me)?;
    let (mut same, mut to_jira, mut wrong) = (0, 0, 0);
    let answers = ask_all(client, &queries, &ids, &names, &index)?;
    for (query, different) in queries.iter().zip(answers) {
        let (count, answer) = match different {
            Some(ids) if ids.is_empty() => (&mut same, "same".into()),
            Some(ids) => (&mut wrong, format!("{} DIFFERENCES", ids.len())),
            None if query.ours => (&mut wrong, "goes to Jira, but NOT IN THE TESTS".into()),
            None => (&mut to_jira, "goes to Jira".into()),
        };
        *count += 1;
        println!("{}: {answer}", query.title);
    }
    println!(
        "{} work items: {same} the same, {to_jira} go to Jira, {wrong} wrong",
        ids.len()
    );
    Ok(wrong + compare_boards(client, &store, &index, &names)?)
}

/// How many boards start from other work items than in Jira, or from another order.
fn compare_boards(
    client: &Client,
    store: &Store,
    index: &Index,
    names: &Names,
) -> Result<usize, Box<dyn Error>> {
    let mut wrong = 0;
    for board in store.references(RefKind::Board)? {
        let Some(mut settings) = store.board_settings(&board.id)? else {
            continue;
        };
        if settings.kind.has_sprints() {
            wrong += compare_backlog(client, &settings, index, names)?;
        }
        // One column with everything, and nothing that takes a card off the board.
        let statuses = store.references(RefKind::Status)?.into_iter();
        settings.columns = vec![Column {
            name: String::new(),
            statuses: statuses.map(|status| status.id).collect(),
            min: None,
            max: None,
        }];
        // The list that Jira gives leaves them out for scrum boards only.
        let epics = Some(settings.kind != BoardKind::Scrum);
        (settings.kind, settings.backlog) = (BoardKind::Kanban, Backlog::None);
        settings.sub_filter = None;
        let view = BoardView {
            hide_done_after: HideDone::Never,
            subtasks: Some(Subtasks::AsCards),
            epics,
            ..BoardView::default()
        };
        let answers = Answers::default();
        let ours = board::build(&settings, &view, index, names, &answers, Utc::now());
        if !ours.asks.is_empty() {
            println!("board {}: goes to Jira", board.id);
            continue;
        }
        let ours = ours.lanes.iter().flat_map(|lane| &lane.cells[0]);
        let ours: Vec<u64> = ours.map(|card| card.id).collect();
        let theirs = all_in(client, &board.id, "issue")?;
        let same = ours == theirs;
        wrong += usize::from(!same);
        let answer = if same { "the same" } else { "DIFFERENT" };
        let (ours, theirs) = (ours.len(), theirs.len());
        println!(
            "board {}: {ours} here, {theirs} at Jira, {answer}",
            board.id
        );
    }
    Ok(wrong)
}

/// How many lists of a backlog have other work items than in Jira.
fn compare_backlog(
    client: &Client,
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
) -> Result<usize, Box<dyn Error>> {
    let (view, answers) = (BoardView::default(), Answers::default());
    let page = backlog::build(settings, &view, index, names, &answers, Utc::now());
    if !page.asks.is_empty() {
        println!("backlog of board {}: goes to Jira", settings.id);
        return Ok(0);
    }
    let is_row = |id: &u64| {
        let kind = index.item(*id).and_then(|item| item.first("issuetype"));
        let kind = kind.and_then(|kind| names.work_type(&kind.id));
        kind.is_none_or(|kind| !kind.is_subtask && !kind.is_epic)
    };
    let mut wrong = 0;
    for list in &page.lists {
        let (name, path) = match list.kind {
            ListKind::Sprint(id) => (format!("sprint {id}"), format!("sprint/{id}/issue")),
            _ => ("backlog".into(), "backlog".into()),
        };
        let mut theirs = all_in(client, &settings.id, &path)?;
        theirs.retain(is_row);
        let ours: Vec<u64> = list.rows.iter().map(|row| row.id).collect();
        let answer = if ours == theirs {
            "the same"
        } else {
            "DIFFERENT"
        };
        wrong += usize::from(ours != theirs);
        let (board, ours, theirs) = (&settings.id, ours.len(), theirs.len());
        println!("board {board}, {name}: {ours} here, {theirs} at Jira, {answer}");
    }
    Ok(wrong)
}

/// Everything in a list of a board, in Jira's order.
fn all_in(client: &Client, board: &str, list: &str) -> Result<Vec<u64>, ApiError> {
    let (mut all, mut next) = (Vec::new(), None::<String>);
    loop {
        let (page, more) = patiently(|| client.items_in(board, list, "", next.as_deref()))?;
        all.extend(page);
        next = more;
        if next.is_none() {
            return Ok(all);
        }
    }
}

fn queries(store: &Store, index: &Index, me: &Account) -> Result<Vec<Query>, Box<dyn Error>> {
    let mut all = Vec::new();
    // The queries of the tests name work items that only the test site has.
    if index.by_key("BELV-1").is_some() {
        let tests: Value = serde_json::from_str(include_str!("../src/jql/answers.json"))?;
        for answer in tests["answers"].as_array().into_iter().flatten() {
            let title = answer[0].as_str().unwrap_or_default().to_string();
            let jql = title.replace("$ME", &me.account_id);
            let jql = jql.replace("$NAME", &me.display_name);
            let ours = true;
            all.push(Query { title, jql, ours });
        }
        all.extend(choices(&all, store, index, me)?);
    }
    let mut add = |title: String, jql: &str| {
        let (jql, ours) = (jql.to_string(), false);
        all.push(Query { title, jql, ours });
    };
    for filter in store.references(RefKind::Filter)? {
        if let Some(jql) = filter.json["jql"].as_str() {
            add(format!("filter {}", filter.id), jql);
        }
    }
    for board in store.references(RefKind::Board)? {
        let Some(settings) = store.board_settings(&board.id)? else {
            continue;
        };
        let custom = settings.custom_filters.into_iter().map(|filter| filter.jql);
        for (at, jql) in settings.sub_filter.into_iter().chain(custom).enumerate() {
            add(format!("board {}, query {}", board.id, at + 1), &jql);
        }
    }
    Ok(all)
}

/// What Basic writes for choices of every kind, and for some of the queries before.
fn choices(
    all: &[Query],
    store: &Store,
    index: &Index,
    me: &Account,
) -> Result<Vec<Query>, Box<dyn Error>> {
    let names = Names::load(store, &me.account_id)?;
    let mut found: Vec<Basic> = Vec::new();
    for query in all {
        let basic = jql::parse(&query.jql).ok();
        let basic = basic.and_then(|query| Basic::of(&query, &names, index));
        found.extend(basic.filter(|basic| !found.contains(basic)));
    }
    // A few of each kind of field.
    let mut seen: Vec<String> = Vec::new();
    found.retain(|basic| {
        let field = basic.fields.first().map(|it| it.field.clone());
        let field = field.unwrap_or_default();
        let count = seen.iter().filter(|it| **it == field).count();
        seen.push(field);
        count < 3
    });
    let day = |text: &str| text.parse().ok();
    for field in [
        "created",
        "duedate",
        "customfield_10049",
        "customfield_10050",
    ] {
        for (amount, unit) in [(7, 'd'), (2, 'w'), (1, 'M'), (1, 'y')] {
            found.push(one(field, Test::Last { amount, unit }));
            found.push(one(field, Test::Next { amount, unit }));
        }
        let (from, to) = (day("2026-12-24"), day("2026-12-24"));
        found.push(one(field, Test::Dates { from, to }));
    }
    for words in [
        "quotes",
        "a (b) [c]",
        "\"faster quotes\" quo*",
        "5\" pipe",
        "follow-up",
    ] {
        found.push(one("summary", Test::Contains(words.into())));
    }
    let query = |basic: &Basic| {
        let jql = jql::write(&basic.to_query());
        let words =
            matches!(basic.fields.first(), Some(it) if matches!(it.test, Test::Contains(_)));
        Query {
            title: format!("basic: {jql}"),
            jql,
            // Only Jira looks for words.
            ours: !words,
        }
    };
    Ok(found.iter().map(query).collect())
}

fn one(field: &str, test: Test) -> Basic {
    let field = field.into();
    Basic {
        fields: vec![FieldFilter { field, test }],
        ..Basic::default()
    }
}

/// Per query the work items that differ, or `None` if we can't answer it.
type Differences = Vec<Option<Vec<u64>>>;

/// Asks a few batches at a time. Jira refuses more.
fn ask_all(
    client: &Client,
    queries: &[Query],
    ids: &[u64],
    names: &Names,
    index: &Index,
) -> Result<Differences, ApiError> {
    let batches: Vec<_> = queries.chunks(QUERIES).collect();
    let mut all = Vec::new();
    for batches in batches.chunks(3) {
        let answers = thread::scope(|scope| {
            let asked = batches.iter();
            let asked = asked.map(|batch| scope.spawn(|| ask(client, batch, ids, names, index)));
            let asked: Vec<_> = asked.collect();
            let answers = asked.into_iter().map(|asked| asked.join().unwrap());
            answers.collect::<Result<Vec<_>, _>>()
        })?;
        all.extend(answers.into_iter().flatten());
    }
    Ok(all)
}

fn ask(
    client: &Client,
    queries: &[Query],
    ids: &[u64],
    names: &Names,
    index: &Index,
) -> Result<Differences, ApiError> {
    let now = Utc::now();
    let bound = queries.iter().map(|query| {
        let parsed = jql::parse(&query.jql).ok()?;
        parsed.bind(names, index, now).ok()
    });
    let bound: Vec<_> = bound.collect();
    let texts = queries.iter().zip(&bound);
    let texts = texts.filter(|(_, bound)| bound.is_some());
    let texts: Vec<String> = texts.map(|(query, _)| query.jql.clone()).collect();
    let mut theirs = vec![HashSet::new(); texts.len()];
    if !texts.is_empty() {
        for ids in ids.chunks(ITEMS) {
            let found = patiently(|| client.matches(ids, &texts))?;
            for (all, found) in theirs.iter_mut().zip(found) {
                all.extend(found);
            }
        }
    }
    let mut theirs = theirs.into_iter();
    let differences = bound.iter().map(|bound| {
        let (bound, theirs) = (bound.as_ref()?, theirs.next()?);
        let items = ids.iter().filter_map(|id| index.item(*id));
        let wrong = items.filter(|item| bound.matches(item) != theirs.contains(&item.id));
        Some(wrong.map(|item| item.id).collect())
    });
    Ok(differences.collect())
}

/// Waits as long as Jira says, and tries a few times when it can't be reached.
fn patiently<T>(mut request: impl FnMut() -> Result<T, ApiError>) -> Result<T, ApiError> {
    let mut tries = 0;
    loop {
        match request() {
            Err(ApiError::SlowDown { wait }) => thread::sleep(wait),
            Err(ApiError::Offline) if tries < 3 => {
                tries += 1;
                thread::sleep(Duration::from_secs(2));
            }
            answer => return answer,
        }
    }
}
