//! A database, or one entry of it, inside a page. In the page it is only a card with a link.

use std::sync::Arc;

use chrono_tz::Tz;
use serde_json::json;

use super::{Around, Out};
use crate::{
    adf::{Block, Inline, Macro},
    permalink::{self, SiteLink},
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Kind,
        databases::{Database, Shown, View, entry_in, view_in},
    },
};

const CARD: &str = "jirst.database";
/// The rest is in the database itself.
const ROWS: usize = 10;

/// What a page shows of a database.
pub struct Inside {
    pub id: u64,
    pub title: String,
    /// As it is in the page.
    pub url: String,
    /// The name of Confluence's own view. Its filters aren't shared.
    pub view: Option<String>,
    /// To write times in.
    pub zone: Tz,
    pub part: Part,
}

pub enum Part {
    /// Nobody asked Confluence for it yet.
    NotAsked,
    /// Until someone opens it in a browser, Confluence doesn't give what is in it.
    NeverOpened,
    /// The link goes to an entry that isn't there.
    NoEntry,
    Rows {
        /// Only with the entries that show.
        database: Box<Database>,
        shown: Box<Shown>,
        /// How many there are.
        count: usize,
    },
}

/// A card with a database of this site as a macro. `None` for any other card.
pub fn database_of(url: &str, site: &SiteUrl) -> Option<Macro> {
    let SiteLink::Content {
        kind: Some(Kind::Database),
        ..
    } = permalink::read(url, site)
    else {
        return None;
    };
    Some(Macro::of(&json!({
        "extensionType": CARD,
        "extensionKey": CARD,
        "parameters": {"macroMetadata": {"title": "Database"}, "url": url},
    })))
}

pub fn is_database(it: &Macro) -> bool {
    it.app == CARD
}

/// [`Out::Ask`] when the copy doesn't have it, so only the link is left.
pub(super) fn of_card(it: &Macro, around: &Around) -> Result<Out, StoreError> {
    let url = it.params.raw["url"].as_str().unwrap_or_default();
    let SiteLink::Content { id, .. } = permalink::read(url, around.site) else {
        return Ok(Out::Ask);
    };
    let Some(content) = around.store.content(id)? else {
        return Ok(Out::Ask);
    };
    let copy = around.store.database(id)?;
    let wanted = view_in(url);
    let mut views = copy.iter().flat_map(|it| &it.views);
    let view = views.find(|it| Some(&it.id) == wanted.as_ref());
    let view = view.map(|it| it.name.clone());
    let part = match copy {
        None => Part::NotAsked,
        Some(copy) => match copy.database {
            None => Part::NeverOpened,
            Some(database) => rows(database, entry_in(url), around),
        },
    };
    let inside = Inside {
        id,
        title: content.title,
        url: url.into(),
        view,
        zone: around.now.zone,
        part,
    };
    Ok(Out::Own {
        name: "Database",
        value: Arc::new(inside),
        plain: vec![Block::paragraph(vec![Inline::Link { url: url.into() }])],
    })
}

fn rows(mut database: Database, entry: Option<String>, around: &Around) -> Part {
    if let Some(entry) = entry {
        database.entries.retain(|it| it.id == entry);
        if database.entries.is_empty() {
            return Part::NoEntry;
        }
    }
    let count = database.entries.len();
    database.entries.truncate(ROWS);
    let shown = View::default().apply(&database, around.now.zone);
    Part::Rows {
        database: Box::new(database),
        shown: Box::new(shown),
        count,
    }
}
