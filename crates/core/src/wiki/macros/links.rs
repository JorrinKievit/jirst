//! Smart links that are a block of their own: a card about what they go to, or that itself.

use serde_json::json;

use super::{
    Around, Out, Person,
    files::web,
    out::{linked, text},
    preview::start_of,
    reuse,
};
use crate::{
    adf::{Block, Inline, Macro, is_safe_link},
    permalink::{self, SiteLink},
    site::SiteUrl,
    store::StoreError,
    wiki::{Content, Kind, Life},
};
use chrono::{DateTime, Utc};

const LINK: &str = "jirst.link";

/// A card as a macro. `None` for an address that nobody can open.
pub fn link_of(url: &str, embed: bool, site: &SiteUrl) -> Option<Macro> {
    let is_item = matches!(permalink::read(url, site), SiteLink::Item(_));
    is_safe_link(url).then(|| {
        Macro::of(&json!({
            "extensionType": LINK,
            "extensionKey": LINK,
            "parameters": {"macroMetadata": {"title": "Link"}, "url": url, "embed": embed,
                "item": is_item},
        }))
    })
}

pub(super) fn is_link(it: &Macro) -> bool {
    it.app == LINK
}

pub(super) fn is_embed(it: &Macro) -> bool {
    is_link(it) && it.params.raw["embed"] == true
}

pub(super) fn is_item(it: &Macro) -> bool {
    is_link(it) && it.params.raw["item"] == true
}

/// What a card says about where it goes.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Linked {
    pub url: String,
    pub to: LinkTo,
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub enum LinkTo {
    Content {
        kind: Kind,
        live: bool,
        status: Life,
        title: String,
        /// The name of its space.
        space: Option<String>,
        by: Option<Person>,
        at: Option<DateTime<Utc>>,
        /// The first words. Empty when it has none, or Jirst doesn't have them.
        start: String,
    },
    Space(String),
    /// The blog of the space with this name.
    Blog(String),
    /// The name of someone.
    Person(String),
    /// The key of a work item, which is in the copy of Jira.
    Item(String),
    /// It isn't in the copy. Whether it exists, nobody can say.
    Missing,
}

impl Linked {
    pub(super) fn plain(&self) -> Vec<Block> {
        let line = match &self.to {
            LinkTo::Content { title, .. } => linked(title, &self.url),
            LinkTo::Space(name) => linked(name, &self.url),
            LinkTo::Blog(name) => linked(&format!("Blog of {name}"), &self.url),
            LinkTo::Person(name) => linked(name, &self.url),
            LinkTo::Item(_) => Inline::Link {
                url: self.url.clone(),
            },
            LinkTo::Missing => text(LinkTo::MISSING),
        };
        vec![Block::paragraph(vec![line])]
    }
}

impl LinkTo {
    pub const MISSING: &str = "Jirst doesn't have what this link goes to, or you can't see it.";
}

pub(super) fn of_card(it: &Macro, around: &Around) -> Result<Out, StoreError> {
    let url = it.params.raw["url"].as_str().unwrap_or_default();
    let link = |to| {
        Out::Link(Linked {
            url: url.into(),
            to,
        })
    };
    let spaces = || around.store.spaces();
    let space_of = |key: &str| {
        let spaces = spaces()?;
        let mut all = spaces.into_iter();
        Ok::<_, StoreError>(all.find(|it| it.key.eq_ignore_ascii_case(key)))
    };
    // An older version isn't in the copy.
    let mut is_old = false;
    let id = match permalink::read(url, around.site) {
        SiteLink::Other => return Ok(web(Some(url), around.site)),
        SiteLink::Item(key) => return Ok(link(LinkTo::Item(key))),
        SiteLink::Person(id) => {
            let name = around.store.person(&id)?;
            return Ok(link(name.map_or(LinkTo::Missing, LinkTo::Person)));
        }
        SiteLink::Content { id, version, .. } => {
            is_old = version.is_some();
            Some(id)
        }
        SiteLink::ByTitle {
            space,
            title,
            posted,
            ..
        } => match space_of(&space)? {
            Some(space) => around.store.find_title(space.id, &title, posted)?,
            None => None,
        },
        SiteLink::WikiSpace { key, .. } => {
            let to = space_of(&key)?.map_or(LinkTo::Missing, |it| LinkTo::Space(it.name));
            return Ok(link(to));
        }
        SiteLink::WikiBlog { key } => {
            let to = space_of(&key)?.map_or(LinkTo::Missing, |it| LinkTo::Blog(it.name));
            return Ok(link(to));
        }
    };
    let content = id.map(|id| around.store.content(id)).transpose()?.flatten();
    let Some(content) = content else {
        return Ok(link(LinkTo::Missing));
    };
    let has_text = matches!(content.kind, Kind::Page | Kind::Blog);
    let is_embed = is_embed(it) && has_text && !is_old;
    // An embed in itself, or in another one, is only a card.
    if is_embed
        && content.status == Life::Current
        && let Some(out) = reuse::embed(&content, url, around)?
    {
        return Ok(out);
    }
    Ok(link(about(content, around)?))
}

fn about(it: Content, around: &Around) -> Result<LinkTo, StoreError> {
    let store = around.store;
    let text = store.text(it.id)?;
    let by = match &it.changed_by {
        Some(id) => Some(Person {
            name: store.person(id)?,
            id: id.clone(),
        }),
        None => None,
    };
    Ok(LinkTo::Content {
        kind: it.kind,
        live: it.live,
        status: it.status,
        space: store.space(it.space)?.map(|it| it.name),
        by,
        at: it.changed(),
        start: text.map(|it| start_of(&it.doc)).unwrap_or_default(),
        title: it.title,
    })
}
