//! Copies a site to a temporary folder, then prints the notices of each round until stdin ends.
//! Press Enter for the next round. It prints words of the site, so only use it on a test site.
//!
//! JIRST_OWN_CHANGES=1 JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     cargo run -p jirst-core --example try_notices

use std::{env, error::Error, fs, io};

use chrono::Utc;
use jirst_core::{
    api::Client,
    model::{Credentials, Token},
    notices::{NoticeStore, Which},
    site::SiteUrl,
    store::{DbKey, Store},
    sync::Syncer,
};

fn main() -> Result<(), Box<dyn Error>> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let dir = env::temp_dir().join(format!("jirst-try-notices-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let (path, key) = (dir.join("copy.db"), DbKey::random()?);
    let (events, _) = async_channel::unbounded();
    let mut syncer = Syncer::new(client, Store::open(&path, &key)?, account, events);
    syncer.first_copy(Utc::now)?;
    println!("copied");
    let store = Store::open(&path, &key)?;
    while io::stdin().read_line(&mut String::new())? > 0 {
        syncer.fetch_changes(Utc::now())?;
        // What changed on work of this person goes first, and then the last changed.
        for _ in 0..3 {
            syncer.fetch_history()?;
        }
        for group in store.notice_groups(Which::default(), 100)? {
            println!("{}", store.key_of(group.item)?.unwrap_or_default());
            for it in group.notices {
                println!(
                    "  {} {:?} direct {}: {}",
                    it.id, it.kind, it.direct, it.words
                );
            }
        }
        println!("--");
    }
    drop((syncer, store));
    fs::remove_dir_all(dir)?;
    Ok(())
}
