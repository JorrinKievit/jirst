//! Links to a page that didn't exist, once someone made it. They went by its title, and can go by its
//! id from then on.

use std::sync::Arc;

use chrono::Utc;
use gpui_kit::{Context, WeakEntity, component::button::Button};
use jirst_core::wiki::{Content, Kind, WikiEvent, edits::to_the_page};

use crate::{message::Notification, shell::Shell};

/// The page, the key of its space, and the titles that a link can have.
type About = Arc<(Content, String, Vec<String>)>;

fn with_button(
    note: Notification,
    label: &'static str,
    shell: WeakEntity<Shell>,
    about: About,
    pages: Vec<u64>,
) -> Notification {
    note.action(move |_, _, cx| {
        let (shell, about, pages) = (shell.clone(), about.clone(), pages.clone());
        Button::new("point-links")
            .label(label)
            .on_click(cx.listener(move |note, _, window, cx| {
                note.dismiss(window, cx);
                let (about, pages) = (about.clone(), pages.clone());
                let _ = shell.update(cx, |shell, cx| shell.point_links(pages, about, cx));
            }))
    })
}

impl Shell {
    /// Confluence made a page. Asks whether the links to it by its title go to that page.
    pub(super) fn find_links_to(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        let started = self.wiki.started.remove(&was);
        let (site, me) = {
            let session = self.session();
            let me = session.account.account_id.clone();
            (session.credentials.site.clone(), me)
        };
        let looking = self.wiki.copy.read_soon(
            move |store| {
                let Some(page) = store.content(id)?.filter(|it| it.kind == Kind::Page) else {
                    return Ok(None);
                };
                let Some(space) = store.space(page.space)? else {
                    return Ok(None);
                };
                let titles: Vec<String> = started.into_iter().chain([page.title.clone()]).collect();
                let finds = to_the_page(&site, &space.key, &titles, &page);
                let all = store.mine_with_link(&me, |url| finds(url).is_some())?;
                Ok(Some((page.clone(), space.key.clone(), titles, all)))
            },
            cx,
        );
        cx.spawn(async move |shell, cx| {
            let Ok(Some(Some((page, key, titles, all)))) = looking.await else {
                return;
            };
            if all.is_empty() {
                return;
            }
            let _ = shell.update(cx, |shell, cx| {
                let who = match &all[..] {
                    [one] => format!("“{}” links to “{}”", one.title, page.title),
                    all => format!("{} of your pages link to “{}”", all.len(), page.title),
                };
                let said =
                    format!("{who} by its title. A link to the page itself survives a rename.");
                let (this, about) = (cx.weak_entity(), Arc::new((page, key, titles)));
                let all: Vec<u64> = all.iter().map(|it| it.id).collect();
                let note = Notification::info(said);
                let note = with_button(note, "Update links", this, about, all);
                // It waits for an answer.
                shell.notify(note.autohide(false), cx);
            });
        })
        .detach();
    }

    fn point_links(&mut self, pages: Vec<u64>, about: About, cx: &mut Context<Self>) {
        let site = self.session().credentials.site.clone();
        // An open editor is newer than the copy, so its text changes there.
        let mut left = Vec::new();
        let (mut done, mut failed) = (0, Vec::new());
        for id in pages {
            match self.editor_of(id, cx) {
                Some(editor) => {
                    let (page, key, titles) = &*about;
                    let to = to_the_page(&site, key, titles, page);
                    match editor.update(cx, |it, cx| it.change_links(&to, cx)) {
                        Some(true) => done += 1,
                        Some(false) => failed.push(id),
                        None => {}
                    }
                }
                None => left.push(id),
            }
        }
        let (again, all_left) = (about.clone(), left.clone());
        let writing = self.wiki.copy.write(
            move |store| {
                let (page, key, titles) = &*about;
                let (mut changed, mut failed) = (Vec::new(), Vec::new());
                for id in left {
                    let to = to_the_page(&site, key, titles, page);
                    // One that doesn't work stops only itself.
                    match store.point_links(id, to, Utc::now()) {
                        Ok(Some(true)) => changed.push(id),
                        Ok(None) => {}
                        Ok(Some(false)) | Err(_) => failed.push(id),
                    }
                }
                Ok((changed, failed))
            },
            cx,
        );
        cx.spawn(async move |shell, cx| {
            let written = writing.await;
            let _ = shell.update(cx, |shell, cx| {
                let (changed, more) = match written {
                    Some(Ok(it)) => it,
                    _ => (Vec::new(), all_left),
                };
                failed.extend(more);
                shell.send_wiki_edits(cx);
                let total = done + changed.len();
                shell.on_wiki(WikiEvent::Changed(changed), cx);
                let pages = |count| if count == 1 { "page" } else { "pages" };
                let said = format!("Changed the links in {total} {}", pages(total));
                let count = failed.len();
                if count == 0 {
                    return shell.notify(Notification::success(said).autohide(true), cx);
                }
                let left = format!("{count} {} couldn't be changed now", pages(count));
                let note = Notification::error(format!("{said}. {left}."));
                let note = with_button(note, "Try again", cx.weak_entity(), again, failed);
                shell.notify(note.autohide(false), cx);
            });
        })
        .detach();
    }
}
