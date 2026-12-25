//! Asks the test site every question there is, and says what came back. It changes nothing, and
//! prints no Jira content.
//!
//! Needs a work item with a picture in its description, and one that has a move with a form:
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     JIRST_ITEMS=AB-1,AB-2 cargo run -p jirst-core --example ask_jira

use std::{
    env,
    error::Error,
    fs,
    time::{Duration, Instant},
};

use jirst_core::{
    api::{ApiError, Client},
    ask::{Among, FieldKind, Questions},
    model::{Credentials, RefKind, Token},
    site::SiteUrl,
    store::{DbKey, Store},
    sync::{SyncEvent, SyncHandle, Syncer, choose_spaces},
};

type Any = Box<dyn Error>;

fn main() -> Result<(), Any> {
    let items = env::var("JIRST_ITEMS")?;
    let (with_picture, with_form) = items.split_once(',').ok_or("two work items")?;
    let space = |key: &str| key.split_once('-').map(|(space, _)| space.to_string());
    let spaces: Vec<String> = [with_picture, with_form]
        .into_iter()
        .filter_map(space)
        .collect();
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let dir = env::temp_dir().join(format!("jirst-ask-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let (path, key) = (dir.join("copy.db"), DbKey::random()?);
    let mut app = Store::open(&path, &key)?;
    let (sender, events) = async_channel::unbounded();
    let mut syncer = Syncer::new(client, Store::open(&path, &key)?, account, sender);
    syncer.refresh_references()?;
    choose_spaces(&mut app, &spaces)?;
    let sync = SyncHandle::start(syncer);
    while !matches!(events.recv_blocking()?, SyncEvent::Synced { .. }) {}

    let result = ask(&sync, &app, with_picture, with_form);
    sync.stop();
    drop(app);
    fs::remove_dir_all(dir)?;
    result
}

/// Says how long a question took.
fn timed<T>(what: &str, ask: impl FnOnce() -> Result<T, ApiError>) -> Result<T, ApiError> {
    let start = Instant::now();
    let answer = ask();
    let failed = answer.as_ref().err().map(|error| format!(": {error}"));
    let time = start.elapsed().as_millis();
    println!("{what} in {time} ms{}", failed.unwrap_or_default());
    answer
}

fn ask(sync: &SyncHandle, app: &Store, with_picture: &str, with_form: &str) -> Result<(), Any> {
    let ask = sync.ask();
    let find = |key: &str| timed("find a key", || ask.find_key(key));
    let item = find(with_form)?.ok_or("no such work item")?;
    let pictured = find(with_picture)?.ok_or("no such work item")?;
    println!("  same as here: {}", {
        app.work_item(with_form)?.map(|it| it.id) == Some(item)
    });
    println!("  one that isn't there: {:?}", find("NOPE-1")?);

    let moves = timed("transitions", || ask.transitions(item))?;
    println!("  {moves:?}");
    for transition in moves.iter().filter(|it| it.has_form) {
        for field in timed("form", || ask.form(item, &transition.id))? {
            let kind = match &field.kind {
                FieldKind::Choice(all) => format!("choice of {}", all.len()),
                FieldKind::Choices(all) => format!("choices, {}", all.len()),
                FieldKind::Unknown => "unknown".into(),
                _ => "to fill in".into(),
            };
            println!("  {field:?} required: {}, {kind}", field.required);
        }
    }
    let _ = timed("form of a move that isn't there", || ask.form(item, "999"));

    for text in ["", "j", "zzzz"] {
        let people = timed("assignable", || {
            ask.assignable(Among::Item(with_form), text)
        })?;
        println!("  {text:?}: {}", people.len());
        let people = timed("mentionable", || {
            ask.mentionable(Among::Item(with_form), text)
        })?;
        println!("  {text:?}: {}", people.len());
    }
    let all = timed("query", || ask.query("project in (BTHR, BFOA)", 150))?;
    println!("  {} work items", all.len());
    let _ = timed("a query that is wrong", || ask.query("nonsense =", 10));

    let (ids, next) = timed("a page of a query", || {
        ask.query_page("created is not EMPTY ORDER BY votes", None)
    })?;
    println!("  {} work items, more: {}", ids.len(), next.is_some());
    for (jql, right) in [
        ("status = Done", true),
        ("nonsense = 1", false),
        ("status =", false),
        // As Basic writes special characters.
        (r#"text ~ "a \\(b\\) \\[c\\] 5\\\" d\\:e""#, true),
    ] {
        let wrong = timed("check", || ask.check(jql))?;
        println!("  as expected: {}", wrong.is_empty() == right);
    }
    for (field, typed, predicate) in [
        ("status", "do", None),
        ("status", "j", Some("by")),
        ("cf[10048]", "", None),
        ("labels", "zzzz", None),
    ] {
        let all = timed("suggestions", || ask.suggestions(field, typed, predicate))?;
        let tags = all.iter().any(|it| it.text.contains("<b>"));
        println!("  {field} {typed:?}: {}, with tags: {tags}", all.len());
    }
    let mine = timed("my columns", || ask.columns(None))?;
    println!("  {}", mine.fields.len());
    for filter in app.references(RefKind::Filter)?.iter().take(2) {
        let columns = timed("columns of a filter", || ask.columns(Some(&filter.id)))?;
        println!("  {} from {:?}", columns.fields.len(), columns.from);
    }
    println!(
        "words of JQL here: {}",
        app.jql_words()? != Default::default()
    );

    let pictures = timed("pictures", || ask.pictures(pictured, None))?;
    println!("  {} of them", pictures.len());
    if let Some(id) = pictures.first() {
        let small = timed("thumbnail", || ask.file(id, true))?;
        let large = timed("file", || ask.file(id, false))?;
        println!("  {} and {} bytes", small.len(), large.len());
    }
    let _ = timed("a file that isn't there", || ask.file("99999999", false));

    let start = Instant::now();
    let shown = app.transitions(item)?.is_some();
    println!("transitions here before the board opens: {shown}");
    sync.open_cards(vec![item, pictured]);
    while app.transitions(item)?.is_none() || app.transitions(pictured)?.is_none() {
        if start.elapsed() > Duration::from_secs(20) {
            return Err("they didn't come".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("  after it opens in {} ms", start.elapsed().as_millis());
    println!(
        "  equal to the question: {}",
        app.transitions(item)? == Some(moves)
    );
    Ok(())
}
