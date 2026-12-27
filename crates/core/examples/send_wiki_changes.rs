//! Changes everything around one page of the test site through the queue, and takes it all back.
//! Prints what is still waiting after each round, without any Confluence content.
//!
//! The page needs an action item with the `localId` `t1`.
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt JIRST_PAGE=12345 \
//!     cargo run -p jirst-core --example send_wiki_changes

use std::{
    env,
    error::Error,
    fs,
    time::{Duration, Instant},
};

use chrono::Utc;
use jirst_core::{
    api::Client,
    model::{Credentials, Token},
    site::SiteUrl,
    store::{DbKey, StoreError},
    wiki::{
        Access, Extras, Of, PageStatus, Store, Undo, Watched, WikiCommand, WikiSync,
        calls::{restrictions, tasks},
        edits::NotNow,
    },
};

type Changed = Result<Result<Undo, NotNow>, StoreError>;

fn main() -> Result<(), Box<dyn Error>> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let page: u64 = env::var("JIRST_PAGE")?.parse()?;
    let client = Client::new(credentials);
    let account = client.myself()?;
    let dir = env::temp_dir().join(format!("jirst-send-wiki-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("send-wiki.db");
    let key = DbKey::random()?;
    let (sender, _events) = async_channel::unbounded();
    let sync = WikiSync::start(client, &account, path.clone(), key.clone(), sender);
    sync.look(WikiCommand::Open(page));
    let is_there = || {
        let store = path.exists().then(|| Store::read_only(&path, &key));
        let store = store.and_then(Result::ok)?;
        let content = store.content(page).ok()??;
        // The spaces come with the lists.
        store.is_copied().ok()?.then_some(content)
    };
    let start = Instant::now();
    let content = loop {
        if let Some(content) = is_there() {
            break content;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no copy");
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut store = Store::open(&path, &key)?;
    let before = around(&store, page)?;

    let status = PageStatus {
        name: "C26 busy".into(),
        colour: "#ff7452".into(),
    };
    let now = Utc::now();
    let space = content.space;
    let all: Vec<(&str, Changed)> = vec![
        (
            "labels",
            store.set_labels(page, &["C26 one", "c26/a+é"], &[], now),
        ),
        ("star", store.star(page, true, now)),
        ("like", store.like(page, true, now)),
        ("status", store.set_status(page, Some(&status), now)),
        ("emoji", store.set_emoji(page, Some("1f600"), now)),
        ("width", store.set_width(page, true, now)),
        ("tick", store.tick_task(page, "t1", true, now)),
        ("watch", store.watch(&Watched::Content(page), false, now)),
        (
            "watch space",
            store.watch(&Watched::Space(space), true, now),
        ),
    ];
    let mut undo = Vec::new();
    for (name, changed) in all {
        undo.push(changed?.map_err(|why| format!("{name}: {why}"))?);
    }
    let shown = around(&store, page)?;
    assert!(shown != before, "it shows at once");
    wait(&store, &sync, "changed")?;
    assert!(around(&store, page)? == shown, "Confluence has the same");
    let of = Of::Page(page);
    let is_done = || {
        sync.ask()
            .ask(|client| tasks::tasks(client, &of).map(|all| all[0].done))
    };
    assert!(is_done()?, "the action item is ticked");

    for it in &undo {
        let _ = store.undo(it, Utc::now())??;
    }
    wait(&store, &sync, "taken back")?;
    assert!(around(&store, page)? == before, "all of it is as it was");
    assert!(!is_done()?, "also the action item");

    // A free plan refuses this.
    let from = sync
        .ask()
        .ask(|client| restrictions::of(client, content.kind, page))?;
    let mut to = from.clone();
    to.access = Access::OnlySee;
    let _ = store.restrict(page, (&from, &to), &account.account_id, false, Utc::now())??;
    wait(&store, &sync, "restricted")?;

    drop(store);
    sync.stop();
    fs::remove_dir_all(dir)?;
    Ok(())
}

fn around(store: &Store, page: u64) -> Result<Option<Extras>, StoreError> {
    let mut extras = store.content(page)?.and_then(|it| it.extras);
    if let Some(extras) = &mut extras {
        extras.labels.sort();
    }
    Ok(extras)
}

/// Until nothing is on its way.
fn wait(store: &Store, sync: &WikiSync, what: &str) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    sync.look(WikiCommand::Send);
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let all = store.edits()?;
        let left: Vec<_> = all.iter().map(|it| (&it.step, &it.state)).collect();
        let is_stopped = |it: &jirst_core::wiki::edits::WikiEdit| {
            use jirst_core::wiki::edits::WikiState::{Sending, Waiting};
            !matches!(it.state, Waiting | Sending)
        };
        if all.first().is_none_or(is_stopped) || start.elapsed() > Duration::from_secs(60) {
            println!(
                "{what} after {:.1} s, {} left",
                start.elapsed().as_secs_f32(),
                left.len()
            );
            for it in &all {
                if let jirst_core::wiki::edits::WikiState::Refused(why) = &it.state {
                    println!("  {}: {why}", it.step);
                }
            }
            return Ok(());
        }
    }
}
