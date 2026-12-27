//! Links to a page that didn't exist go by its title. Once it exists they can go by its id, so that
//! they still work when it gets another title.

use chrono::{DateTime, Utc};

use crate::{
    edits::is_new,
    permalink::{self, SiteLink},
    search::fold,
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Content, Kind, Store,
        editing::Writing,
        links::{InText, change_links, in_text, link_to},
        live::Goes,
    },
};

/// Changes the address of a link to a page by one of these titles to the one with its id. `None`
/// for any other link.
pub fn to_the_page<'a>(
    site: &'a SiteUrl,
    key: &'a str,
    titles: &[String],
    page: &'a Content,
) -> impl Fn(&str) -> Option<String> + use<'a> {
    let titles: Vec<String> = titles.iter().map(|it| fold(it.trim())).collect();
    move |url| match permalink::read(url, site) {
        SiteLink::ByTitle {
            space,
            title,
            posted: None,
            anchor,
            comment: None,
        } if space.eq_ignore_ascii_case(key) && titles.contains(&fold(&title)) => {
            link_to(site, key, page, anchor.as_deref(), None).map(String::from)
        }
        _ => None,
    }
}

impl Store {
    /// The pages and posts of this person, and their drafts, with a link that `finds` something.
    // ponytail: reads the text of everything they own. An index of links is quicker, when someone
    // has thousands of pages.
    pub fn mine_with_link(
        &self,
        me: &str,
        finds: impl Fn(&str) -> bool,
    ) -> Result<Vec<Content>, StoreError> {
        let mut all = self.current()?;
        all.retain(|it| {
            let owner = it.owner.as_ref().or(it.made_by.as_ref());
            matches!(it.kind, Kind::Page | Kind::Blog) && owner.is_some_and(|it| it == me)
        });
        for draft in self.drafts()? {
            if !all.iter().any(|it| it.id == draft.content) {
                all.extend(self.content(draft.content)?);
            }
        }
        let mut found = Vec::new();
        for it in all {
            let text = self.on_top(it.id)?;
            let links = text.map_or(Vec::new(), |it| in_text(&it.doc));
            let is_one = |it: &InText| matches!(it, InText::Address { url, .. } if finds(url));
            if links.iter().any(is_one) && self.can_edit(it.id)?.is_ok() {
                found.push(it);
            }
        }
        Ok(found)
    }

    /// Gives links in a text another address. It is published, unless this person was still
    /// writing on it: then only their draft changes. `false` when that can't happen now, and `None`
    /// when there is no such link.
    pub fn point_links(
        &mut self,
        id: u64,
        to: impl Fn(&str) -> Option<String>,
        now: DateTime<Utc>,
    ) -> Result<Option<bool>, StoreError> {
        let is_draft = is_new(id) || self.draft_of(id)?.is_some();
        let Some((mut writing, opened)) = Writing::open(self, id)? else {
            return Ok(Some(false));
        };
        let mut text = opened.text;
        if !change_links(&mut text.doc, &to) {
            return Ok(None);
        }
        if self.can_edit(id)?.is_err() {
            return Ok(Some(false));
        }
        if is_draft {
            writing.store(self, &text, now)?;
            return Ok(Some(true));
        }
        let is_live = self.content(id)?.is_some_and(|it| it.live);
        let is_done = match is_live {
            true => writing.save_live(self, &text, Some(Goes::Now), now)?.1 == Ok(true),
            false => writing.publish(self, &text, "", now)?.1.is_ok(),
        };
        if !is_done {
            // Nobody asked for a draft.
            self.discard(id)?;
        }
        Ok(Some(is_done))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        fake_wiki::doc,
        wiki::{
            LayerKind,
            edits::tests::{Page, live_doc, page},
            links::by_title,
        },
    };

    fn link(url: &str) -> Value {
        json!({"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "Roof", "marks": [{"type": "link", "attrs": {"href": url}}]}
        ]}]})
    }

    fn urls(doc: &Value) -> Vec<String> {
        let all = in_text(doc).into_iter().filter_map(|it| match it {
            InText::Address { url, .. } => Some(url),
            InText::Shows(_) => None,
        });
        all.collect()
    }

    fn there(page: &mut Page) -> (SiteUrl, String, Content) {
        let space = page.it.space;
        let site = SiteUrl::parse("x.atlassian.net").unwrap();
        let key = page.store().space(space).unwrap().unwrap().key;
        let id = page.id;
        let mut there = page.store().content(id).unwrap().unwrap();
        (there.id, there.title) = (99, "Roof plan".into());
        (site, key, there)
    }

    #[test]
    fn published_page_gets_the_id() {
        let mut page = page(&["old"]);
        let (site, key, there) = there(&mut page);
        let id = page.id;
        let old = by_title(&site, &key, "roof PLAN").unwrap().to_string();
        page.write_doc(link(&old));
        page.publish();
        page.finish();
        let titles = ["Roof plan".to_string()];
        let to = to_the_page(&site, &key, &titles, &there);
        let mine = page.store().content(id).unwrap().unwrap();
        let me = mine.owner.or(mine.made_by).unwrap();
        let found = page
            .store()
            .mine_with_link(&me, |it| to(it).is_some())
            .unwrap();
        assert_eq!(found.iter().map(|it| it.id).collect::<Vec<_>>(), [id]);
        let of_kim = page.store().mine_with_link("kim", |it| to(it).is_some());
        assert_eq!(of_kim.unwrap().len(), 0);

        let now = page.now();
        assert_eq!(page.store().point_links(id, &to, now).unwrap(), Some(true));
        let text = page.store().shown(id).unwrap().unwrap();
        let new = &urls(&text.doc)[0];
        assert!(new.contains("/pages/99/"), "{new}");
        // Nothing is left to change.
        assert_eq!(page.store().point_links(id, &to, now).unwrap(), None);
    }

    #[test]
    fn a_draft_stays_a_draft() {
        let mut page = page(&["old"]);
        let (site, key, there) = there(&mut page);
        let id = page.id;
        let old = by_title(&site, &key, "Roof plan").unwrap().to_string();
        page.write_doc(link(&old));
        let titles = ["Roof plan".to_string()];
        let to = to_the_page(&site, &key, &titles, &there);
        let now = page.now();
        assert_eq!(page.store().point_links(id, &to, now).unwrap(), Some(true));
        let layers = page.store().layers(id).unwrap();
        assert_eq!((layers.len(), layers[0].kind), (1, LayerKind::Draft));
        assert!(urls(&layers[0].text.doc)[0].contains("/pages/99/"));
        assert_eq!(page.states(), []);
        page.write_doc(doc(&["no link"]));
        assert_eq!(page.store().point_links(id, &to, now).unwrap(), None);
    }

    /// It goes as if someone typed it there.
    #[test]
    fn live_doc_gets_the_id() {
        let mut page = live_doc(&["old"]);
        let (site, key, there) = there(&mut page);
        let id = page.id;
        let old = by_title(&site, &key, "Roof plan").unwrap().to_string();
        page.write_doc(link(&old));
        page.publish();
        page.finish();
        let titles = ["Roof plan".to_string()];
        let to = to_the_page(&site, &key, &titles, &there);
        let now = page.now();
        let done = page.store().point_links(id, &to, now).unwrap();
        assert_eq!(done, Some(true));
        assert!(page.store().draft_of(id).unwrap().is_none());
        assert!(page.store().edits().unwrap()[0].is_live());
        page.finish();
        assert!(urls(&page.it.wiki.text(id))[0].contains("/pages/99/"));
    }

    /// What this person published waits for an answer, so nothing goes on top of it.
    #[test]
    fn no_draft_is_left_when_it_cant_go() {
        let mut page = page(&["old"]);
        let (site, key, there) = there(&mut page);
        let id = page.id;
        let old = by_title(&site, &key, "Roof plan").unwrap().to_string();
        page.write_doc(link(&old));
        page.publish();
        page.kim.publish(id, doc(&["Kim's"]));
        page.it.look_open(id);
        let titles = ["Roof plan".to_string()];
        let to = to_the_page(&site, &key, &titles, &there);
        let now = page.now();
        assert_eq!(page.store().point_links(id, &to, now).unwrap(), Some(false));
        let layers = page.store().layers(id).unwrap();
        assert!(layers.iter().all(|it| it.kind != LayerKind::Draft));
    }
}
