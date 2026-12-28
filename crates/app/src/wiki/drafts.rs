//! Pages that are only on this computer: what happens when someone leaves one, deletes it, or when
//! Confluence has it from then on.

use std::{cell::RefCell, rc::Rc};

use chrono::Utc;
use gpui_kit::{App, Context, Entity, SharedString, Task, Window, assets::IconName};
use jirst_core::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Life, Store, WikiEvent,
        edits::{DraftPlace, Left, Thrown},
    },
};

use super::{
    edit::{EditPage, NOT_NOW, TO_UNDO},
    space,
};
use crate::{edit::comment::confirm, palette::Command, screens::LAST, shell::Shell};

/// For what lost its place, in the editor, on the page and before it is published.
pub const LOST: &str =
    "What this was below isn't in the tree any more, so it goes below the overview.";

/// A title as every list shows it.
pub fn untitled(title: &str) -> SharedString {
    match title.trim() {
        "" => "Untitled".into(),
        title => title.to_string().into(),
    }
}

impl Shell {
    /// Looks which drafts someone left by going to another screen or by closing the side panel. One
    /// that waits on the other side or behind something else isn't left.
    pub(crate) fn leave_drafts(&mut self, cx: &mut Context<Self>) {
        let mut now: Vec<u64> = self.wiki.side.waiting().collect();
        now.extend(self.screens.waiting_content());
        now.extend(self.screens.window.waiting());
        now.extend(self.screens.shown_content());
        let beside = self.wiki.side.pages().into_iter();
        let beside = beside.chain(self.screens.window.side_pages());
        let pages = self.open_page().into_iter().chain(beside);
        now.extend(pages.map(|it| it.read(cx).id));
        now.retain(|id| is_new(*id));
        let before = std::mem::replace(&mut self.wiki.drafts, now);
        for id in before {
            if !self.wiki.drafts.contains(&id) {
                self.leave_draft(id, cx);
            }
        }
    }

    /// For an editor that was closing while someone left it, and that typing on kept open.
    pub(super) fn leave_if_gone(&mut self, id: u64, cx: &mut Context<Self>) {
        if is_new(id) && !self.wiki.drafts.contains(&id) {
            self.leave_draft(id, cx);
        }
    }

    fn leave_draft(&mut self, id: u64, cx: &mut Context<Self>) {
        let leaving = match self.editor_of(id, cx) {
            // It is being published or closed, and that says what becomes of it.
            Some(editor) if editor.read(cx).is_busy() => return,
            Some(editor) => editor.update(cx, |it, cx| it.leave_draft(cx)),
            None => {
                return self.put_away(
                    id,
                    false,
                    move |store| store.leave_draft(id, Utc::now()),
                    cx,
                );
            }
        };
        self.after_leaving(id, false, leaving, cx);
    }

    /// Does this with a draft that has no editor any more, so nobody types in it meanwhile. Someone
    /// who asked for it hears it when that doesn't work.
    pub(super) fn put_away(
        &mut self,
        id: u64,
        says_no: bool,
        act: impl FnOnce(&mut Store) -> Result<Left, StoreError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        // The copy can have less than the editor had. It goes on trying.
        if !self.wiki.copy.store_late(id) {
            if says_no {
                self.say(NOT_NOW.into(), cx);
            }
            return;
        }
        let leaving = self.wiki.copy.write(act, cx);
        self.after_leaving(id, says_no, leaving, cx);
    }

    fn after_leaving(
        &mut self,
        id: u64,
        says_no: bool,
        leaving: Task<Option<Result<Left, StoreError>>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let left = leaving.await;
            let _ = this.update(cx, |shell, cx| match left {
                Some(Ok(left)) => shell.draft_is_left(id, left, cx),
                // It is still a draft.
                _ if says_no => shell.say(NOT_NOW.into(), cx),
                _ => {}
            });
        })
        .detach();
    }

    pub(super) fn draft_is_left(&mut self, id: u64, left: Left, cx: &mut Context<Self>) {
        // The last letters of its title are stored only now.
        if let Ok(Some(Some(row))) = self.wiki.copy.read(|store| store.content(id)) {
            self.on_wiki(WikiEvent::Tree(row.space), cx);
        }
        match left {
            Left::Stays => {}
            Left::Dropped => self.draft_went(id, cx),
            Left::Made => {
                self.end_editors(id, cx);
                self.send_wiki_edits(cx);
                self.read_page_again(id, cx);
            }
            Left::Waits(why) => {
                let end = if why.ends_with('.') { "" } else { "." };
                let text = format!("This live doc is still a draft on this computer. {why}{end}");
                self.say(text, cx);
            }
        }
    }

    pub(super) fn editor_of(&self, id: u64, cx: &Context<Self>) -> Option<Entity<EditPage>> {
        let mut pages = self.wiki_pages().into_iter();
        pages.find_map(|it| {
            let page = it.read(cx);
            page.editor.clone().filter(|_| page.id == id)
        })
    }

    /// The copy has another text than they do, so they may not write there any more.
    fn end_editors(&self, id: u64, cx: &mut Context<Self>) {
        for page in self.wiki_pages() {
            if page.read(cx).id == id {
                page.update(cx, |page, cx| page.end_editor(cx));
            }
        }
    }

    /// The draft isn't in the copy any more, so no screen, list or way back has it.
    fn draft_went(&mut self, id: u64, cx: &mut Context<Self>) {
        self.wiki.drafts.retain(|it| *it != id);
        self.end_editors(id, cx);
        let pages = self.wiki_pages().into_iter();
        let mut pages = pages.filter(|it| it.read(cx).id == id);
        let space = pages.find_map(|it| Some(it.read(cx).about.as_ref()?.content.space));
        let (this, window) = (cx.weak_entity(), self.window);
        // What asked for this can be the page itself.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |shell, cx| shell.close_content(id, space, window, cx))
            });
        });
    }

    pub(super) fn close_content(
        &mut self,
        id: u64,
        space: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = self.screens.shown_content() == Some(id);
        self.screens.forget_way_to(id);
        if is_open {
            let home = space.map(space::overview);
            self.leave_screen(home, window, cx);
        }
        self.screens.forget_view_of(id);
        let is_beside = self.wiki.side.forget(id, cx);
        if is_beside {
            self.close_side(window, cx);
        }
        self.wiki.places.borrow_mut().remove(&id);
        // From a list no page knows its space, and then only the open tree can have it.
        let open = self.wiki.tree.as_ref();
        let open = open.and_then(|it| Some(it.read(cx).open_space()?.id));
        if let Some(space) = space.or(open) {
            self.on_wiki(WikiEvent::Tree(space), cx);
        }
        self.show_drafts(cx);
        cx.notify();
    }

    /// The lists of "For you", when they are on the screen. The others read when they are.
    pub(super) fn show_drafts(&self, cx: &mut Context<Self>) {
        if let Some(page) = self.home_page() {
            page.update(cx, |page, cx| page.read_now(cx));
        }
    }

    /// "Delete draft" of a page that is only here, with ten seconds to take it back.
    pub(super) fn delete_new_draft(&mut self, id: u64, cx: &mut Context<Self>) {
        let editor = self.editor_of(id, cx);
        // "Undo" gives back what an editor couldn't store too, and nothing may come after this.
        if !self.wiki.copy.store_late(id) {
            return self.say(NOT_NOW.into(), cx);
        }
        let deleting = match &editor {
            Some(editor) if editor.read(cx).is_busy() => return self.say(NOT_NOW.into(), cx),
            Some(editor) => editor.update(cx, |it, cx| it.throw_draft(cx)),
            None => {
                let act = move |store: &mut Store| store.throw_draft(id, Utc::now());
                self.wiki.copy.write(act, cx)
            }
        };
        let was_open = self.shown_pages().into_iter().flatten();
        let was_open = was_open.into_iter().any(|it| it.read(cx).id == id);
        cx.spawn(async move |this, cx| {
            let deleted = deleting.await;
            let _ = this.update(cx, |shell, cx| match deleted {
                Some(Ok(Ok(thrown))) => {
                    // What it showed was sent before, and a refused one can have been in the queue.
                    shell.send_wiki_edits(cx);
                    shell.draft_went(id, cx);
                    shell.say_deleted(id, thrown, was_open, cx);
                }
                other => {
                    if let Some(editor) = editor {
                        editor.update(cx, |it, cx| it.goes_on(cx));
                    }
                    let why = match other {
                        Some(Ok(Err(why))) => why.to_string(),
                        _ => NOT_NOW.into(),
                    };
                    shell.say(why, cx);
                }
            });
        })
        .detach();
    }

    /// The same without a way back: for a folder or smart link that Confluence doesn't have, which has
    /// nothing in it, and for a draft that Confluence has.
    pub(super) fn delete_unmade(&mut self, id: u64, cx: &mut Context<Self>) {
        // Nothing that an editor couldn't store may come after it.
        if !self.wiki.copy.store_late(id) {
            return self.say(NOT_NOW.into(), cx);
        }
        let deleting = self
            .wiki
            .copy
            .write(move |store| store.delete_draft(id, Utc::now()), cx);
        cx.spawn(async move |this, cx| {
            let deleted = deleting.await;
            let _ = this.update(cx, |shell, cx| match deleted {
                Some(Ok(Ok(_))) => {
                    shell.send_wiki_edits(cx);
                    shell.draft_went(id, cx);
                }
                Some(Ok(Err(why))) => shell.say(why.to_string(), cx),
                _ => shell.say(NOT_NOW.into(), cx),
            });
        })
        .detach();
    }

    fn say_deleted(&mut self, id: u64, thrown: Thrown, was_open: bool, cx: &mut Context<Self>) {
        let space = thrown.space();
        let said = format!("Deleted the draft {}", untitled(thrown.title()));
        // The button can be pressed once.
        let thrown = Rc::new(RefCell::new(Some(thrown)));
        let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            let Some(thrown) = thrown.borrow_mut().take() else {
                return;
            };
            let act = move |store: &mut Store| store.bring_back(thrown, Utc::now());
            let bringing = shell.wiki.copy.write(act, cx);
            let window = shell.window;
            cx.spawn(async move |this, cx| {
                let is_back = matches!(bringing.await, Some(Ok(())));
                let _ = window.update(cx, |_, window, cx| {
                    this.update(cx, |shell, cx| {
                        if !is_back {
                            return shell.say(NOT_NOW.into(), cx);
                        }
                        shell.on_wiki(WikiEvent::Tree(space), cx);
                        shell.show_drafts(cx);
                        shell.send_wiki_edits(cx);
                        if was_open && shell.has_tree_here() {
                            shell.edit_content(id, window, cx);
                        }
                    })
                });
            })
            .detach();
        };
        self.say_with_undo_for((TO_UNDO, id), "undo-delete-draft", said, undo, cx);
    }

    /// "Delete draft" or "Discard changes" from a list, for a page that doesn't have to be open.
    pub(super) fn delete_any_draft(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_new(id) {
            return self.delete_new_draft(id, cx);
        }
        if let Some(editor) = self.editor_of(id, cx) {
            return editor.update(cx, |it, cx| it.ask_discard(window, cx));
        }
        let content = self.wiki.copy.read(|store| store.content(id));
        let status = content.ok().flatten().flatten().map(|it| it.status);
        if status != Some(Life::Draft) {
            return self.discard_changes(id, cx);
        }
        // It is in Confluence too, and nothing brings it back there.
        let this = cx.weak_entity();
        let act = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |shell, cx| shell.delete_unmade(id, cx));
        };
        let words = ("Delete draft", "Keep it");
        let title = "Delete this draft? It also goes in Confluence, and you can't undo that.";
        confirm(title, words, act, window, cx);
    }

    /// Opens a draft and asks what there is to ask before it is published.
    pub(super) fn publish_content(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_content(id, window, cx);
        if let Some(page) = self.open_page().filter(|it| it.read(cx).id == id) {
            page.update(cx, |page, _| page.publishes_soon = true);
        }
    }

    /// Confluence has something now that was only here, so it has another id. Everything that holds
    /// the old one gets the new one, and an open editor just goes on.
    pub(super) fn content_is_made(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        if self.screens.content_is_made(was, id)
            && let Some(Ok(spot)) = self.screens.here.as_ref().map(serde_json::to_string)
        {
            self.set(LAST, &spot, cx);
        }
        let place = self.wiki.places.borrow_mut().remove(&was);
        if let Some(place) = place {
            self.wiki.places.borrow_mut().insert(id, place);
        }
        self.wiki.drafts.retain(|it| *it != was);
        self.wiki.side.content_is_made(was, id);
        for page in self.wiki_pages() {
            if page.read(cx).id == was {
                page.update(cx, |page, cx| page.is_made(id, cx));
            }
        }
        self.find_links_to(was, id, cx);
    }

    /// The open page, when it is only here.
    fn open_draft(&self, cx: &App) -> Option<(u64, DraftPlace)> {
        let mut pages = self.shown_pages().into_iter().flatten();
        pages.find_map(|it| {
            let page = it.read(cx);
            Some((page.id, page.first?))
        })
    }
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let Some(_) = shell.open_draft(cx) else {
        return Vec::new();
    };
    vec![Command {
        name: "Delete this draft".into(),
        icon: IconName::Trash,
        keys: None,
        run: |shell, _, cx| {
            if let Some((id, _)) = shell.open_draft(cx) {
                shell.delete_new_draft(id, cx);
            }
        },
    }]
}
