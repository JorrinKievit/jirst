//! Copies the Confluence of a site to a temporary folder and prints counts and times.
//! Prints no Confluence content.
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     cargo run -p jirst-core --example copy_wiki

use std::{
    env,
    error::Error,
    fs,
    time::{Duration, Instant},
};

use jirst_core::{
    api::Client,
    model::{Credentials, Token},
    site::SiteUrl,
    store::DbKey,
    sync::SyncEvent,
    wiki::{Kind, Store, WikiEvent, WikiSync},
};

fn main() -> Result<(), Box<dyn Error>> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let dir = env::temp_dir().join(format!("jirst-copy-wiki-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("copy-wiki.db");
    let key = DbKey::random()?;

    let (sender, events) = async_channel::unbounded();
    let start = Instant::now();
    let sync = WikiSync::start(client, &account, path.clone(), key.clone(), sender);
    let mut waits = vec![
        ("trees", Store::is_copied as fn(&Store) -> _),
        ("texts", Store::texts_complete),
        ("labels and the like", Store::extras_complete),
    ];
    while !waits.is_empty() && start.elapsed() < Duration::from_secs(20 * 60) {
        std::thread::sleep(Duration::from_millis(20));
        while let Ok(event) = events.try_recv() {
            if let SyncEvent::Wiki(event @ (WikiEvent::Problem(_) | WikiEvent::SignIn)) = event {
                println!("{event:?}");
            }
        }
        if !path.exists() {
            continue;
        }
        let store = Store::read_only(&path, &key)?;
        let mut left = Vec::new();
        for (name, is_done) in waits {
            match is_done(&store)? {
                true => println!("{name} after {:.1} s", start.elapsed().as_secs_f32()),
                false => left.push((name, is_done)),
            }
        }
        waits = left;
    }
    sync.stop();

    let store = Store::open(&path, &key)?;
    let spaces = store.spaces()?;
    println!("{} spaces", spaces.len());
    let (mut other, mut archived, mut without) = (0, 0, 0);
    let mut kinds = [0; Kind::ALL.len()];
    for space in &spaces {
        let tree = store.tree(space.id)?;
        (other, archived) = (other + tree.other.len(), archived + tree.archived.len());
        for it in tree.rows.iter().chain(&tree.other) {
            kinds[it.kind as usize] += 1;
            without += usize::from(it.kind == Kind::Page && store.text(it.id)?.is_none());
        }
    }
    for (kind, count) in Kind::ALL.iter().zip(kinds) {
        println!("  {kind:?}: {count}");
    }
    println!("{other} below something out of sight, {archived} archived, {without} without a text");
    println!(
        "{} files, {} tasks",
        store.find_files(".")?.len(),
        store.tasks()?.len()
    );
    println!("{:.1} MB", fs::metadata(&path)?.len() as f64 / 1e6);
    drop(store);
    fs::remove_dir_all(dir)?;
    Ok(())
}
