//! The text of a synced block that has its source on another page.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{
    Around,
    out::paragraph,
    reuse::{CUT, MOST, Taken, take},
};
use crate::{
    adf::{self, Block},
    edits::new_ids,
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Life, Store,
        links::{link_to, make_whole},
    },
};

/// Where the text of a synced block comes from.
pub struct SyncedSource {
    pub page: u64,
    pub title: String,
    /// Empty when it has none.
    pub address: String,
    /// When that page changed last.
    pub at: Option<DateTime<Utc>>,
    /// Whether this person may change it there.
    pub may_edit: bool,
    pub blocks: Vec<Block>,
    /// The same to put in another text: pictures are their names, because they belong to that page.
    pub document: Value,
}

/// The page with the source of this synced block. `None` when the copy has none, also because this
/// person can't see it.
///
/// Its macros are worked out for the page of the source when there is an `around`, or one that
/// includes the page with the copy would draw without an end. Without one, they stay as they are,
/// for a text that doesn't work out macros.
pub fn synced_source(
    id: &str,
    store: &Store,
    site: &SiteUrl,
    around: Option<&Around>,
) -> Result<Option<SyncedSource>, StoreError> {
    let Some((content, nodes)) = store.synced_source(id)? else {
        return Ok(None);
    };
    let space = store.space(content.space)?;
    let url = space.and_then(|it| link_to(site, &it.key, &content, None, None));
    let mut inside = Value::from(nodes.as_slice());
    new_ids(&mut inside, &mut |_, _| None);
    let mut document = json!({"type": "doc", "version": 1, "content": inside});
    if let Some(url) = &url {
        make_whole(&mut document, url, site);
    }
    let address = url.map(String::from).unwrap_or_default();
    let blocks = match around {
        None => adf::read(&document),
        Some(around) => {
            around.left.set(MOST);
            let what = Taken::Synced(content.id, id.into());
            let mut blocks = take(&content, &address, &nodes, what, around)?;
            if around.left.get() == 0 {
                blocks.push(paragraph(CUT));
            }
            blocks
        }
    };
    let may = content.operations.as_ref();
    let may = may.is_none_or(|it| it.iter().any(|it| it == "update"));
    Ok(Some(SyncedSource {
        page: content.id,
        at: content.changed(),
        may_edit: may && content.status == Life::Current,
        title: content.title,
        address,
        blocks,
        document,
    }))
}
