//! Fills a folder with a made-up local copy, to measure Jirst with a lot of work items:
//! 10,000 work items, 40 spaces and 200 boards. Open it with the same `JIRST_DIR`.
//!
//! JIRST_DIR=/some/empty/folder cargo run -p jirst-core --example make_site

use std::{env, error::Error, path::PathBuf};

use chrono::{Duration, Utc};
use jirst_core::{
    model::{Account, Credentials, RefKind, Reference, Token, WorkItem},
    session::{self, Keychain},
    site::SiteUrl,
    store::Store,
};
use serde_json::{Value, json};

const SPACES: u64 = 40;
const BOARDS: u64 = 200;
const WORK_ITEMS: u64 = 10_000;

/// Names that real sites have and that break layouts. The first spaces and boards get them.
const HARD_NAMES: [&str; 6] = [
    "Northwind Industries Holdings: Customer Onboarding and Implementation (Europe, Middle East and Africa)",
    "Q",
    "Поддержка клиентов",
    "顧客サポートと導入支援チームのボード",
    "Donaudampfschifffahrtsgesellschaftskapitän",
    "🚀 Growth & <b>Launch</b>",
];

fn name(kind: &str, id: u64) -> String {
    let hard = HARD_NAMES.get(id as usize - 1);
    hard.map_or_else(|| format!("{kind} {id}"), |name| name.to_string())
}

fn main() -> Result<(), Box<dyn Error>> {
    // Asked for by name, so this never touches the folder of a real sign-in.
    let dir = PathBuf::from(env::var_os("JIRST_DIR").ok_or("set JIRST_DIR to an empty folder")?);
    if dir.join("session.json").exists() {
        return Err("this folder already holds a sign-in".into());
    }
    let credentials = Credentials {
        site: SiteUrl::parse("jirst-made-up-site")?,
        email: "sam@example.com".into(),
        token: Token::new("made-up"),
    };
    let account = Account {
        account_id: "made-up".into(),
        display_name: "Aleksandra Wiśniewska-Kowalczyk van den Heuvel".into(),
    };
    let session = session::remember(&dir, &Keychain, credentials, account)?;
    let mut store = Store::open(&session.db_path, &session.db_key)?;

    let reference = |kind, id: u64, name: String, json: Value| Reference {
        kind,
        id: id.to_string(),
        name,
        json,
    };
    let spaces = (1..=SPACES).map(|id| {
        let json =
            json!({"id": id.to_string(), "key": format!("S{id}"), "projectTypeKey": "software"});
        reference(RefKind::Space, id, name("Space", id), json)
    });
    store.replace_references(RefKind::Space, &spaces.collect::<Vec<_>>())?;
    let boards = (1..=BOARDS).map(|id| {
        // The last space has no boards, and board 3 opens in the browser.
        let kind = if id == 3 { "business" } else { "software" };
        let location = json!({"projectId": id % (SPACES - 1) + 1, "projectTypeKey": kind});
        let json = json!({"id": id, "type": "kanban", "location": location});
        reference(RefKind::Board, id, name("Board", id), json)
    });
    store.replace_references(RefKind::Board, &boards.collect::<Vec<_>>())?;

    let now = Utc::now();
    let items = (1..=WORK_ITEMS).map(|id| {
        let space_key = format!("S{}", id % SPACES + 1);
        let updated = now - Duration::minutes(id as i64);
        let text = format!("Made-up text of work item {id}. ").repeat(40);
        WorkItem {
            id,
            key: format!("{space_key}-{id}"),
            updated,
            fields: json!({
                "summary": format!("Made-up work item {id}"),
                "project": {"key": space_key},
                "updated": updated.to_rfc3339(),
                "description": {"type": "doc", "version": 1, "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": text}]}
                ]},
            }),
            space_key,
        }
    });
    store.save_work_items(&items.collect::<Vec<_>>())?;
    println!("{WORK_ITEMS} work items, {SPACES} spaces and {BOARDS} boards are ready");
    Ok(())
}
