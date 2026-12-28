//! What Confluence doesn't have yet, in the list of pending edits. Those of Jira are above it.

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    store::StoreError,
    wiki::{
        LayerKind, Store,
        edits::{LINK_ITEMS, Why, WikiEdit, WikiState},
    },
};

use super::{
    actions::{self, Refusal, plainly},
    ask::DISCARD,
    drafts::untitled,
    edit::{as_plain, as_words},
    links::How,
    make_item,
    page::Where,
};
use crate::{
    edit::comment::confirm,
    shell::{Shell, Status, ago},
    theme::ActiveRoles,
    ui::{clamped, name},
};

/// More rows than this are only counted. Nobody goes through so many, and each one is drawn.
const MOST: usize = 100;

/// One edit in that list.
#[derive(Clone)]
pub struct Row {
    pub edit: WikiEdit,
    /// Of the page or space that it is about.
    title: SharedString,
    /// A page to open, and not a space or a label.
    is_page: bool,
    /// Another edit has to go before this one.
    is_behind: bool,
    /// Confluence is busy with it: how much of it is done.
    doing: Option<(u64, Option<u64>)>,
}

impl Row {
    pub fn needs_me(&self) -> bool {
        !matches!(self.edit.state, WikiState::Waiting | WikiState::Sending)
    }

    /// The questions about it are asked on its page.
    fn is_asked_there(&self) -> bool {
        self.needs_me() && ["publish", "create", "make"].contains(&&*self.edit.step)
    }
}

pub fn read(store: &Store) -> Result<Vec<Row>, StoreError> {
    let (mut all, tasks) = (store.edits()?, store.long_tasks()?);
    // Of a long list only the first ones show, and these need someone.
    if all.len() > MOST {
        let waits = |it: &WikiEdit| matches!(it.state, WikiState::Waiting | WikiState::Sending);
        all.sort_by_key(waits);
    }
    let mut rows: Vec<Row> = Vec::new();
    for edit in &all {
        let is_new = |it: &WikiEdit| it.content == edit.content && it.step == "create";
        // The text of a new page goes along with it.
        if edit.step == "publish" && all.iter().any(is_new) {
            continue;
        }
        // With some room, because not all of them count.
        let page = match rows.len() < 2 * MOST {
            true => store.content(edit.content)?,
            false => None,
        };
        let title = match &page {
            Some(page) => untitled(&page.title),
            None => match store.space(edit.content)? {
                Some(space) => space.name.into(),
                None if edit.step == "make space" => {
                    let name = edit.data["name"].as_str().unwrap_or("Confluence");
                    name.to_string().into()
                }
                None => "Confluence".into(),
            },
        };
        let before = rows.iter().map(|it| &it.edit);
        // A link that stopped holds up nothing.
        let is_over = |it: &WikiEdit| {
            it.step == LINK_ITEMS && !matches!(it.state, WikiState::Waiting | WikiState::Sending)
        };
        let before = before.filter(|it| it.id < edit.id);
        let mut before =
            before.filter(|it| it.content == edit.content && !it.goes_beside() && !is_over(it));
        rows.push(Row {
            is_behind: edit.content != 0 && !edit.goes_beside() && before.next().is_some(),
            is_page: page.is_some(),
            doing: tasks
                .iter()
                .find(|it| it.edit == edit.id)
                .map(|it| (it.done, it.of)),
            title,
            edit: edit.clone(),
        });
    }
    Ok(rows)
}

/// What the edit does.
fn what(edit: &WikiEdit) -> String {
    let is_on = edit.data["to"] == true;
    let words = match &*edit.step {
        "publish" if edit.is_live() => "What you typed",
        "publish" => "Publish your changes",
        "create" => "Publish this for the first time",
        "make" => "Make this",
        "file" | "page file" | "comment file" => "Add a file",
        "change file" => "Change a file",
        "delete file" => "Delete a file",
        "file label" => "Change the labels of a file",
        "watch label" if is_on => return format!("Watch the label “{}”", edit.about),
        "watch label" => return format!("Stop watching the label “{}”", edit.about),
        "restore version" => "Restore an old version",
        "delete version" => "Delete an old version",
        "throw away" => "Delete a draft",
        "add entries" => "Add entries to a database",
        "change entries" => "Change entries of a database",
        "make space" => "Make this space",
        "space" => "Change the details of this space",
        "category" => "Change the categories of this space",
        "delete space" => "Delete this space",
        "role" => "Change who can use this space",
        "theme" => "Change the look of this space",
        "new level" => "Change the classification of new pages",
        "comment" => "Add a comment",
        "edit comment" => "Change a comment",
        "resolve" if is_on => "Resolve a comment",
        "resolve" => "Reopen a comment",
        "like comment" if is_on => "Like a comment",
        "like comment" => "Take back your like of a comment",
        "delete comment" => "Delete a comment",
        "rename" => "Change the title",
        "move" => "Move this",
        "copy" => "Copy this",
        "trash" => "Delete this",
        "restore" => "Bring this back",
        "purge" => "Delete this for good",
        "archive" => "Archive this",
        "link items" => return format!("Add {}", make_item::named(edit)),
        _ => return actions::what(edit).unwrap_or_else(|| "A change".into()),
    };
    words.into()
}

fn state_text(row: &Row, status: &Status, now: DateTime<Utc>) -> String {
    let edit = &row.edit;
    if let Some((done, of)) = row.doing.filter(|_| !row.needs_me()) {
        return match of.filter(|it| *it > 1) {
            Some(of) => format!("Confluence is busy with it: {done} of {of}"),
            None => "Confluence is busy with it".into(),
        };
    }
    match &edit.state {
        WikiState::Refused(why) => format!("Confluence refused this: {why}"),
        WikiState::Conflict => match edit.data["theirs"].as_str() {
            Some(title) if edit.step == "rename" => {
                format!("In Confluence this is “{title}” by now")
            }
            // It can be this person, on another computer.
            _ => "The same place was changed in Confluence too".into(),
        },
        WikiState::Asks => "This needs an answer from you first".into(),
        WikiState::Unsure => {
            "Confluence didn't say whether it got this. It may be there already".into()
        }
        WikiState::Sending => "Sending…".into(),
        WikiState::Waiting => match status {
            Status::Offline => "Waiting for a connection".into(),
            Status::SignInNeeded => "Waiting until you sign in again".into(),
            _ if edit.is_failing(now) => {
                let at = edit.next_try.unwrap_or(now).with_timezone(&Local);
                format!(
                    "Confluence gives an error on this. Trying again at {}",
                    at.format("%H:%M")
                )
            }
            _ if row.is_behind => "Goes after another change of this page".into(),
            _ => "Waiting".into(),
        },
    }
}

/// What someone wrote for it, to take along. `None` when they wrote nothing.
fn written(store: &Store, edit: &WikiEdit) -> Result<Option<String>, StoreError> {
    if ["publish", "create"].contains(&&*edit.step) {
        let mut layers = store.layers(edit.content)?.into_iter().rev();
        let mine = layers.find(|it| it.kind == LayerKind::Publish);
        return Ok(mine.map(|it| as_words(&it.text)));
    }
    if edit.step == LINK_ITEMS {
        return Ok(Some(edit.item_links().join("\n")));
    }
    Ok(edit.data.get("doc").map(as_plain))
}

/// What to ask before an edit goes with something that someone typed, which is nowhere else. Not
/// when the row shows both titles and they choose between them.
fn asks_first(edit: &WikiEdit) -> Option<&'static str> {
    if edit.state == WikiState::Conflict && edit.data["theirs"].is_string() {
        return None;
    }
    Some(match &*edit.step {
        "comment" | "edit comment" => "Discard what you wrote?",
        "add entries" | "change entries" => "Discard what you filled in?",
        "rename" => "Discard the title you typed?",
        "make space" => "Discard this new space?",
        "space" if edit.about == "name" || edit.about == "description" => "Discard what you typed?",
        "make" => "Delete this? Confluence doesn't have it",
        _ => return None,
    })
}

fn has_words(edit: &WikiEdit) -> bool {
    ["publish", "create", "comment", "edit comment", LINK_ITEMS].contains(&&*edit.step)
}

impl Shell {
    /// Reads them from the copy. When that doesn't work now, the list keeps what it had.
    pub(crate) fn read_wiki_edits(&mut self, cx: &mut Context<Self>) {
        match self.wiki.copy.read(read) {
            Ok(rows) => self.wiki.waiting = rows.unwrap_or_default(),
            Err(_) => return,
        }
        self.refresh_status(cx);
        cx.notify();
    }

    /// Those in the list. What someone types in a live doc goes by itself in a moment, so it only
    /// counts when nothing can go.
    pub(crate) fn wiki_waits(&self) -> impl Iterator<Item = &Row> {
        let (now, is_offline) = (Utc::now(), self.is_offline());
        let all = self.wiki.waiting.iter();
        all.filter(move |it| is_offline || !it.edit.is_held(now))
    }

    /// Changes the copy for one of them. The button that asked for it can go away.
    fn change_waiting(
        &mut self,
        content: u64,
        act: impl FnOnce(&mut Store) -> Result<(), Refusal> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_in_list(window, cx);
        let changing = self.change_around(content, move |store, _| act(store), cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| {
                if let Err(why) = done {
                    shell.say_not_changed(&why, cx);
                    // It can be done by now.
                    shell.read_wiki_edits(cx);
                }
                // What an open editor lies on can be another text now.
                for page in shell.wiki_pages() {
                    page.update(cx, |page, cx| page.tell_editor(cx));
                }
            });
        })
        .detach();
    }

    fn open_waiting(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let (id, asks) = (row.edit.content, row.is_asked_there());
        self.close_floating(window, cx);
        self.open_content(id, None, How::Here, Where::Main, window, cx);
        if let Some(page) = self.open_page().filter(|it| asks && it.read(cx).id == id) {
            page.update(cx, |page, cx| {
                page.asks_soon = true;
                cx.notify();
            });
        }
    }

    fn drop_waiting(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = asks_first(&row.edit) else {
            return self.drop_now(&row.edit, window, cx);
        };
        let (edit, shell) = (row.edit.clone(), cx.weak_entity());
        self.close_floating(window, cx);
        let act = move |window: &mut Window, cx: &mut gpui_kit::App| {
            let _ = shell.update(cx, |shell, cx| shell.drop_now(&edit, window, cx));
        };
        let words = match &*row.edit.step {
            "make" => ("Delete", "Keep it"),
            _ => (DISCARD.0, "Keep it"),
        };
        confirm(question, words, act, window, cx);
    }

    fn drop_now(&mut self, edit: &WikiEdit, window: &mut Window, cx: &mut Context<Self>) {
        let (id, content) = (edit.id, edit.content);
        if edit.step == "make" {
            self.keep_in_list(window, cx);
            return self.delete_unmade(content, cx);
        }
        let is_text = ["publish", "create"].contains(&&*edit.step);
        let comment = (edit.step == "comment").then(|| edit.about.parse().ok());
        let (comment, me) = (comment.flatten(), self.session().account.account_id.clone());
        let dropped = self.wiki.dropped.clone();
        let act = move |store: &mut Store| {
            let was_there = store.edit(id).ok().flatten().is_some();
            plainly(match comment {
                // With what still waits behind it.
                Some(comment) => store.delete_comment(comment, &me, Utc::now()),
                None if is_text => store.back_to_draft(id),
                None => store.drop_edit(id),
            })?;
            // Before any screen looks again. One that arrived just now wasn't taken back.
            if was_there && let Ok(mut dropped) = dropped.lock() {
                dropped.insert(id);
            }
            Ok(())
        };
        self.change_waiting(content, act, window, cx);
    }

    fn copy_waiting(&mut self, edit: &WikiEdit, cx: &mut Context<Self>) {
        let words = self.wiki.copy.read(|store| written(store, edit));
        match words.ok().flatten().flatten() {
            Some(words) => {
                let said = match edit.step == LINK_ITEMS {
                    true => "Copied",
                    false => "Copied your text",
                };
                self.copy_text(words, said.into(), cx);
            }
            None => self.say("Jirst can't read this text now".into(), cx),
        }
    }

    /// The buttons of one row.
    fn waiting_buttons(&self, row: &Row, now: DateTime<Utc>, cx: &Context<Self>) -> Vec<Button> {
        let edit = &row.edit;
        let (id, content) = (edit.id, edit.content);
        let title = row.title.clone();
        let button = |key: &'static str, label: &'static str| {
            Button::new((key, id as u64))
                .small()
                .label(label)
                .accessibility_label(format!("{label}: {title}"))
        };
        type Act = fn(&mut Shell, &Row, &mut Window, &mut Context<Shell>);
        let on = |act: Act| {
            let row = row.clone();
            cx.listener(move |shell: &mut Shell, _, window, cx| act(shell, &row, window, cx))
        };
        let mut all = Vec::new();
        if has_words(edit) && row.needs_me() {
            all.push(
                button(
                    "copy-wiki-edit",
                    match edit.step == LINK_ITEMS {
                        true => "Copy",
                        false => "Copy text",
                    },
                )
                .on_click(on(|shell, row, _, cx| shell.copy_waiting(&row.edit, cx))),
            );
        }
        if row.is_asked_there() {
            all.push(button("see-wiki-edit", "See what to do").on_click(on(Shell::open_waiting)));
            return all;
        }
        if edit.step == "make space" && matches!(edit.state, WikiState::Refused(_)) {
            all.push(button("change-wiki-edit", "Change…").on_click(on(
                |shell, row, window, cx| {
                    shell.close_floating(window, cx);
                    shell.change_new_space(row.edit.id, window, cx);
                },
            )));
        }
        let is_asking = edit.state == WikiState::Asks;
        let is_lockout = edit.state == WikiState::Refused(Why::LocksYouOut);
        let again = match &edit.state {
            WikiState::Conflict => Some("Use mine"),
            WikiState::Asks => Some("Answer…"),
            WikiState::Refused(Why::Unreadable) => None,
            WikiState::Refused(_) if is_lockout => Some("Do it anyway"),
            WikiState::Refused(_) | WikiState::Unsure => Some("Try again"),
            WikiState::Waiting if edit.is_failing(now) && !self.is_offline() => Some("Try now"),
            WikiState::Waiting | WikiState::Sending => None,
        };
        all.extend(again.map(|label| {
            button("retry-wiki-edit", label).on_click(cx.listener(
                move |shell: &mut Shell, _, window, cx| {
                    if is_asking {
                        shell.close_floating(window, cx);
                        return shell.answer_edit(id, window, cx);
                    }
                    let act = move |store: &mut Store| {
                        plainly(match is_lockout {
                            true => store.restrict_anyway(id).map(Ok),
                            false => store.retry(id).map(Ok),
                        })
                    };
                    shell.change_waiting(content, act, window, cx);
                },
            ))
        }));
        let drop = match (&edit.state, &*edit.step) {
            (WikiState::Sending, _) => return all,
            _ if row.doing.is_some() => return all,
            (WikiState::Conflict, _) => "Use theirs",
            (_, "publish") if edit.is_live() => "Don't send",
            (_, "publish" | "create") => "Back to draft",
            _ => "Discard",
        };
        all.push(button("drop-wiki-edit", drop).on_click(on(Shell::drop_waiting)));
        all
    }

    /// Those of Confluence, below as many other rows.
    pub(crate) fn wiki_rows(&self, above: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (roles, now) = (cx.roles(), Utc::now());
        let (line, muted) = (roles.line, roles.text_muted);
        let count = self.wiki_waits().count();
        let rows = self.wiki_waits().take(MOST).enumerate().map(|(at, row)| {
            let id = row.edit.id as u64;
            let (what, state) = (what(&row.edit), state_text(row, &self.status, now));
            let icon = match &row.edit.state {
                WikiState::Refused(_) => {
                    Some(Icon::new(IconName::CircleX).text_color(roles.danger))
                }
                _ if row.needs_me() => {
                    Some(Icon::new(IconName::TriangleAlert).text_color(roles.warning))
                }
                _ => None,
            };
            let title = match row.is_page {
                true => {
                    let row = row.clone();
                    Button::new(("open-wiki-edit", id))
                        .link()
                        .xsmall()
                        .max_w_full()
                        .text_color(muted)
                        .accessibility_label(format!("Open {}", row.title))
                        .child(name("page", row.title.clone()))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.open_waiting(&row, window, cx);
                        }))
                        .into_any_element()
                }
                false => name("page", row.title.clone()),
            };
            let head = h_flex()
                .gap_2()
                .text_xs()
                .text_color(muted)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(div().flex_shrink_0().child(ago(row.edit.made, now)));
            let foot = h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(160.))
                        .items_start()
                        .gap_1p5()
                        .children(icon.map(|it| it.size_3p5().mt_1().flex_shrink_0()))
                        .child(div().min_w_0().child(state.clone())),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .children(self.waiting_buttons(row, now, cx)),
                );
            v_flex()
                .id(("wiki-edit", id))
                .role(Role::ListItem)
                .aria_label(format!("{}, {what}. {state}", row.title))
                .test_support()
                .p_2()
                .gap_1()
                .text_sm()
                .when(above + at > 0, |row| row.border_t_1().border_color(line))
                .child(head)
                .child(clamped("change", what, 3))
                .child(foot)
                .into_any_element()
        });
        let mut rows: Vec<_> = rows.collect();
        if count > MOST {
            let more = format!("And {} more of Confluence", count - MOST);
            rows.push(crate::edit::note(more, cx));
        }
        rows
    }
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod tests;
