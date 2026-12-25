//! Copies a site to a temporary folder and prints counts, time and file size.
//! Prints no Jira content.
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     cargo run -p jirst-core --example copy_site

use std::{collections::HashMap, env, error::Error, fs, time::Instant};

use chrono::Utc;
use jirst_core::{
    api::Client,
    facts::Index,
    model::{Credentials, RefKind, Token},
    site::SiteUrl,
    store::{DbKey, Store},
    sync::{EVERYTHING, Syncer},
};

fn main() -> Result<(), Box<dyn Error>> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let dir = env::temp_dir().join(format!("jirst-copy-site-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("copy.db");
    let key = DbKey::random()?;

    let (events, _) = async_channel::unbounded();
    let mut syncer = Syncer::new(client.clone(), Store::open(&path, &key)?, account, events);
    let start = Instant::now();
    let result = syncer.first_copy(Utc::now);
    let time = start.elapsed();
    result?;
    syncer.refresh_space_lists()?;
    syncer.find_week_start(Utc::now())?;
    let start = Instant::now();
    let (mut requests, mut state) = (0, Store::open(&path, &key)?.history_state()?);
    while state.known < state.all {
        syncer.fetch_history()?;
        requests += 1;
        let now = Store::open(&path, &key)?.history_state()?;
        if now == state && requests > 20 {
            break;
        }
        state = now;
    }
    let took = start.elapsed().as_secs_f32();
    println!(
        "history of {} of {} in {requests} requests and {took:.1} s",
        state.known, state.all
    );
    drop(syncer);

    let store = Store::open(&path, &key)?;
    println!("Jira counts {} work items", client.count(EVERYTHING)?);
    let count = store.work_item_count()?;
    println!("copied {count} in {:.1} s", time.as_secs_f32());
    for kind in RefKind::OF_SITE.into_iter().chain(RefKind::OF_SPACES) {
        println!("{kind:?}: {}", store.references(kind)?.len());
    }
    let size = fs::metadata(&path)?.len() as f64 / 1e6;
    println!(
        "{size:.1} MB, {:.1} MB per 1,000",
        size * 1000.0 / count.max(1) as f64
    );

    let (zone, week) = (store.time_zone()?, store.week_start()?);
    println!("time zone {zone:?}, the week starts on {week:?}");
    let start = Instant::now();
    let index = Index::load(&store)?;
    let time = start.elapsed().as_millis();
    println!("read the facts of {} in {time} ms", index.iter().count());

    let mut sizes: HashMap<String, usize> = HashMap::new();
    for item in store.work_items()? {
        for (name, value) in item.fields.as_object().into_iter().flatten() {
            *sizes.entry(name.clone()).or_default() += value.to_string().len();
        }
    }
    let mut sizes: Vec<_> = sizes.into_iter().collect();
    sizes.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    for (name, size) in sizes.iter().take(8) {
        println!("  {name}: {} KB", size / 1000);
    }
    drop(store);
    fs::remove_dir_all(dir)?;
    Ok(())
}
