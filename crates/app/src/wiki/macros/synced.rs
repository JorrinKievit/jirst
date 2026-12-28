//! Where the text of a copy of a synced block comes from: another page, or a work item.

use std::rc::Rc;

use gpui_kit::{App, AppContext, Context, SharedString};
use jirst_core::{
    adf::Block,
    store::{Store, StoreError},
    wiki::macros::{self, SyncedSource},
};

use super::{Job, PageMacros, Works, jira};
use crate::panel::{
    ItemSource, date_text,
    rich_text::{Source, Synced},
};

/// What another thread found.
enum Found {
    Page(SyncedSource),
    Item(ItemSource),
}

impl Source {
    /// Of a page. Its text is in `blocks`.
    pub fn of_page(it: SyncedSource) -> Source {
        let title = match it.title.trim() {
            "" => "Untitled".to_string(),
            title => title.into(),
        };
        let blocks: Vec<Block> = it.blocks;
        Source {
            key: title.into(),
            url: Some(it.address.into()).filter(|it: &SharedString| !it.is_empty()),
            changed: it.at.map(|at| format!("Changed {}", date_text(at)).into()),
            may_edit: it.may_edit,
            document: it.document,
            blocks: blocks.into(),
        }
    }
}

fn find(id: &str, job: &Job, jira: &jira::Copy) -> Result<Option<Found>, StoreError> {
    // In the order of the panel of a work item.
    let item = jira.read(|store: &Store| ItemSource::read(id, store, &job.site))?;
    if let Some(item) = item.flatten() {
        return Ok(Some(Found::Item(item)));
    }
    let page = job.copy.read(|store| {
        let doc = job.doc.as_deref();
        let around = macros::Around::new(job.page, doc, store, &job.now, &job.site);
        macros::synced_source(id, store, &job.site, Some(&around))
    })?;
    Ok(page.flatten().map(Found::Page))
}

impl Works {
    /// Everything can be different, but what shows stays until then.
    pub(super) fn renew_synced(&mut self) {
        self.synced.values_mut().for_each(|it| it.1 = true);
    }

    fn look_up(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.lookups.insert(id.into()) {
            // Whoever draws it asks again when that one is done.
            return;
        }
        let was = self.synced.get(id).map(|it| it.0.clone());
        let was = was.unwrap_or(Synced::Waits);
        self.synced.insert(id.into(), (was, false));
        let (job, jira, round, id) = (self.job(), self.work.clone(), self.round, id.to_string());
        cx.spawn(async move |this, cx| {
            let sought = id.clone();
            let work = cx.background_spawn(async move { find(&sought, &job, &jira) });
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.lookups.remove(&id);
                let is_new = round == this.round;
                let Some(known) = this.synced.get_mut(&id) else {
                    // It was forgotten, and whoever draws it asks again.
                    return cx.notify();
                };
                match found {
                    // It can have what this person lost in the meantime.
                    _ if !is_new => known.1 = true,
                    Ok(Some(Found::Page(it))) => {
                        known.0 = Synced::There(Rc::new(Source::of_page(it)));
                    }
                    Ok(Some(Found::Item(it))) => {
                        known.0 = Synced::There(Rc::new(Source::of_item(it)));
                    }
                    Ok(None) => known.0 = Synced::Missing,
                    // What is there stays.
                    Err(_) if matches!(known.0, Synced::There(_)) => {}
                    Err(_) => known.0 = Synced::Missing,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl PageMacros {
    /// The source behind the id of a copy. Called for every frame.
    pub fn synced(&self, id: &str, cx: &mut App) -> Synced {
        let known = self.works.read(cx).synced.get(id).cloned();
        match known {
            Some((found, false)) => found,
            known => {
                self.works.update(cx, |works, cx| works.look_up(id, cx));
                known.map_or(Synced::Waits, |it| it.0)
            }
        }
    }
}
