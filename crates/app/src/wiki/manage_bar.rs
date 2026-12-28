//! What can be done with the chosen ones of [`ManageView`], how far that is, and a file of the list.

use std::{env, path::PathBuf, rc::Rc, time::Duration};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, IntoElement, Role, SharedString, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    files::{downloads, safe_name, write_whole},
    store::StoreError,
    wiki::{
        Batch, Kind, PageStatus, Store, Undo, WikiEvent,
        edits::NotNow,
        find,
        manage::{self, Column, Line, MOST},
    },
};

use super::{
    actions::{PUBLISH_FIRST, Refusal, Target, ask, plainly},
    edit::NOT_NOW,
    links::{look_of, with_shell},
    manage::{ManageView, items},
    owner,
    page::has_text,
    page_labels,
    pick::{self, Choice, Found, Look, Source},
    status, tree_menu,
};
use crate::{
    all_work::export::{LONGEST_NAME, exported, why_not_written, with_one_of},
    message::Notification,
    shell::{Shell, thousands},
    theme::ActiveRoles,
    ui::name,
};

/// Someone needs a moment to see what happened to so many.
const TO_UNDO: Duration = Duration::from_secs(20);
/// More labels than this aren't offered. Typing finds the others.
const LABELS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Move,
    Archive,
    Delete,
    AddLabel,
    RemoveLabel,
    Status,
    Owner,
    Star(bool),
    Watch(bool),
    Export,
}

impl Act {
    /// Behind "More", from top to bottom.
    const CHANGES: [Act; 9] = [
        Act::AddLabel,
        Act::RemoveLabel,
        Act::Status,
        Act::Owner,
        Act::Star(true),
        Act::Star(false),
        Act::Watch(true),
        Act::Watch(false),
        Act::Export,
    ];

    fn icon(self) -> IconName {
        match self {
            Act::Move => IconName::ArrowRight,
            Act::Archive => IconName::Archive,
            Act::Delete => IconName::Trash,
            Act::AddLabel | Act::RemoveLabel => IconName::Tag,
            Act::Status => IconName::Flag,
            Act::Owner => IconName::User,
            Act::Star(_) => IconName::Star,
            Act::Watch(_) => IconName::Eye,
            Act::Export => IconName::Download,
        }
    }

    /// In a menu.
    fn name(self, count: usize) -> String {
        let all = items(count);
        match self {
            Act::Move => format!("Move {all}…"),
            Act::Archive => format!("Archive {all}…"),
            Act::Delete => format!("Delete {all}…"),
            Act::AddLabel => format!("Add a label to {all}…"),
            Act::RemoveLabel => format!("Remove a label from {all}…"),
            Act::Status => format!("Change the status of {all}…"),
            Act::Owner => format!("Change the owner of {all}…"),
            Act::Star(true) => format!("Star {all}"),
            Act::Star(false) => format!("Remove the star of {all}"),
            Act::Watch(true) => format!("Watch {all}"),
            Act::Watch(false) => format!("Stop watching {all}"),
            Act::Export => format!("Export {all}…"),
        }
    }

    fn why_not(self, it: &Target) -> Option<&'static str> {
        let words = || match has_text(it.content.kind) {
            true => it.no_change(),
            false => Some("Only pages and blog posts have this"),
        };
        match self {
            Act::Move => match it.content.kind {
                Kind::Blog => Some("A blog post isn't in the tree"),
                _ => tree_menu::no_move(it),
            },
            Act::Archive => tree_menu::no_archive_of(it),
            Act::Delete => tree_menu::no_trash_of(it),
            Act::AddLabel | Act::RemoveLabel | Act::Status => words(),
            Act::Owner => match has_text(it.content.kind) {
                true => owner::no_new_owner(it),
                false => Some("Only pages can get another owner"),
            },
            Act::Star(_) | Act::Watch(_) => it.is_unpublished().then_some(PUBLISH_FIRST),
            // The dialog counts what can't be in it.
            Act::Export => None,
        }
    }
}

/// What a line of the progress calls a batch, while it goes.
fn doing(what: &str) -> &'static str {
    match what {
        "move" => "Moving",
        "archive" => "Archiving",
        "trash" => "Deleting",
        "restore" => "Bringing back",
        "label" => "Changing labels",
        "status" => "Changing the status",
        "owner" => "Changing the owner",
        "star" => "Changing stars",
        "watch" => "Changing what you watch",
        "undo" => "Undoing",
        _ => "Changing",
    }
}

fn progress_text(it: &Batch) -> String {
    let number = |count: usize| thousands(count as u64);
    let done = it.count.saturating_sub(it.left + it.stopped);
    let (what, all) = (doing(&it.what), number(it.count));
    let mut text = match it.left {
        0 => format!("{what}: {} of {all} done", number(done)),
        _ => format!("{what}: {} of {all}", number(done)),
    };
    match it.stopped {
        0 => {}
        1 => text += ". 1 needs you",
        count => text += &format!(". {} need you", number(count)),
    }
    text
}

fn first_words(why: &[(usize, &'static str)]) -> String {
    match why {
        [(_, why)] => why.to_string(),
        all => {
            let all = all.iter().map(|(count, why)| format!("{why} ({count})"));
            all.collect::<Vec<_>>().join(". ")
        }
    }
}

const ANSWER_FIRST: &str = "Another change of this page needs an answer first";

/// Those that can do this, and how many can't by why.
type Sorted = (Vec<u64>, Vec<(usize, &'static str)>);

fn sorted(store: &Store, act: Act, ids: Vec<u64>) -> Result<Sorted, StoreError> {
    let (mut can, mut cannot) = (Vec::new(), Vec::<(usize, &'static str)>::new());
    for id in ids {
        let why = match Target::read(store, id)? {
            Some(target) => match act.why_not(&target) {
                None if act == Act::Delete && store.needs_answer(id)? => Some(ANSWER_FIRST),
                why => why,
            },
            None => Some("This isn't in Jirst any more"),
        };
        let Some(why) = why else {
            can.push(id);
            continue;
        };
        match cannot.iter_mut().find(|it| it.1 == why) {
            Some(it) => it.0 += 1,
            None => cannot.push((1, why)),
        }
    }
    Ok((can, cannot))
}

impl ManageView {
    // The chosen ones.

    pub(super) fn menu_of_all(
        menu: PopupMenu,
        count: usize,
        this: &WeakEntity<ManageView>,
    ) -> PopupMenu {
        let main = [Act::Move, Act::Archive, Act::Delete];
        let menu = Self::add_acts(menu, &main, count, this);
        Self::add_acts(menu.separator(), &Act::CHANGES, count, this)
    }

    fn add_acts(
        menu: PopupMenu,
        acts: &[Act],
        count: usize,
        this: &WeakEntity<ManageView>,
    ) -> PopupMenu {
        acts.iter().fold(menu, |menu, act| {
            let (this, act) = (this.clone(), *act);
            let item = PopupMenuItem::new(act.name(count)).icon(Icon::new(act.icon()));
            menu.item(item.on_click(move |_, window, cx| {
                let this = this.clone();
                // After the menu gave the keyboard back.
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |it, cx| it.start(act, window, cx));
                });
            }))
        })
    }

    /// Looks which of the chosen ones can do this, and asks what is needed for it.
    pub(super) fn start(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.chosen_ids();
        if ids.is_empty() {
            return;
        }
        if ids.len() > MOST {
            let said = format!("Choose at most {MOST} at once. These are {}", ids.len());
            return self.in_shell(window, cx, |shell, _, cx| shell.say(said, cx));
        }
        let sorting = self
            .copy
            .read_soon(move |store| sorted(store, act, ids), cx);
        let shell = self.shell.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = sorting.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (mut ids, cannot) = match done {
                    Ok(Some(done)) => done,
                    _ => {
                        let not_now =
                            |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                                shell.say(NOT_NOW.into(), cx);
                            };
                        return with_shell(&shell, not_now, window, cx);
                    }
                };
                if act == Act::Move {
                    // What is below a chosen one goes along with it.
                    ids = this.tops(&ids);
                }
                let stay: usize = cannot.iter().map(|it| it.0).sum();
                let of = this.chosen.len();
                let labels = match act {
                    Act::RemoveLabel => this.labels_of(&ids),
                    _ => Vec::new(),
                };
                let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    if stay > 0 {
                        let why = first_words(&cannot);
                        shell.say(format!("{stay} of {of} stay as they are: {why}"), cx);
                    }
                    if !ids.is_empty() {
                        shell.change_chosen(act, ids, labels, window, cx);
                    }
                };
                with_shell(&shell, go, window, cx);
            });
        })
        .detach();
    }

    fn in_shell(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        with_shell(&self.shell, act, window, cx);
    }

    /// Without those that have one of the others above them.
    fn tops(&self, ids: &[u64]) -> Vec<u64> {
        let (lines, ..) = self.table();
        lines.tops(ids)
    }

    /// What there is to take off, with how many have it.
    fn labels_of(&self, ids: &[u64]) -> Vec<(String, usize)> {
        let (lines, ..) = self.table();
        let mut counts = std::collections::BTreeMap::<&str, usize>::new();
        for it in lines.all.iter().filter(|it| ids.contains(&it.id)) {
            it.labels
                .iter()
                .for_each(|it| *counts.entry(it).or_default() += 1);
        }
        let counts = counts.into_iter();
        counts.map(|(it, count)| (it.to_string(), count)).collect()
    }

    // How it looks.

    pub(super) fn selection(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.chosen.len();
        let is_too_many = count > MOST;
        let button = |id: &'static str, label: &'static str, act: Act, cx: &mut Context<Self>| {
            Button::new(id)
                .small()
                .icon(act.icon())
                .label(label)
                .accessibility_label(act.name(count))
                .disabled(is_too_many)
                .on_click(cx.listener(move |this, _, window, cx| this.start(act, window, cx)))
        };
        let this = cx.weak_entity();
        let change = Button::new("change-chosen")
            .small()
            .label("More")
            .dropdown_caret(true)
            .accessibility_label(format!("More for {}", items(count)))
            .disabled(is_too_many)
            .dropdown_menu(move |menu, _, _| Self::add_acts(menu, &Act::CHANGES, count, &this));
        let text = match is_too_many {
            true => format!(
                "{} selected. At most {MOST} can change at once",
                thousands(count as u64)
            ),
            false => format!("{} selected", thousands(count as u64)),
        };
        h_flex()
            .id("manage-selection")
            .role(Role::Toolbar)
            .aria_label(text.clone())
            .test_support()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(div().min_w_0().child(name("selected", text)))
            .child(div().flex_1())
            .child(button("move-chosen", "Move…", Act::Move, cx))
            .child(button("archive-chosen", "Archive…", Act::Archive, cx))
            .child(button("delete-chosen", "Delete…", Act::Delete, cx))
            .child(change)
            .child(
                Button::new("choose-none")
                    .ghost()
                    .small()
                    .label("Clear selection")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_none(window, cx))),
            )
    }

    /// For a screen reader. It says the number of batches that go, and not every step.
    pub(super) fn heard(&self) -> AnyElement {
        let mut said = match self.chosen.len() {
            0 => String::new(),
            count => format!("{} selected", items(count)),
        };
        for it in &self.batches {
            let text = match it.left {
                0 => progress_text(it),
                _ => doing(&it.what).to_string(),
            };
            said += &format!(". {text}");
        }
        let heard = LiveRegion::new("manage-heard", SharedString::from(said));
        div()
            .absolute()
            .size_0()
            .overflow_hidden()
            .child(heard)
            .into_any_element()
    }

    /// A line for each batch that isn't done.
    pub(super) fn progress(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.batches.is_empty() {
            return None;
        }
        let lines: Vec<_> = self
            .batches
            .iter()
            .enumerate()
            .map(|(at, it)| {
                let (made, text) = (it.made, progress_text(it));
                let stop = (it.left > 0).then(|| {
                    Button::new(("stop-batch", at))
                        .ghost()
                        .small()
                        .label("Stop")
                        .accessibility_label(format!("Stop: {text}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.in_shell(window, cx, move |shell, _, cx| {
                                shell.stop_batch(made, cx);
                            });
                        }))
                });
                let look = (it.stopped > 0).then(|| {
                    Button::new(("look-at-batch", at))
                        .ghost()
                        .small()
                        .label("Show them")
                        .accessibility_label(format!("Show them: {text}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.in_shell(window, cx, |shell, window, cx| {
                                shell.show_pending(window, cx);
                            });
                        }))
                });
                h_flex()
                    .id(("batch", at))
                    .role(Role::Group)
                    .aria_label(text.clone())
                    .test_support()
                    .h_8()
                    .gap_2()
                    .child(div().min_w_0().child(name("batch-text", text)))
                    .children(look)
                    .children(stop)
            })
            .collect();
        let all = v_flex()
            .flex_shrink_0()
            .px_3()
            .text_sm()
            .bg(cx.roles().raised)
            .border_b_1()
            .border_color(cx.roles().line)
            .children(lines);
        Some(all.into_any_element())
    }

    pub(super) fn export_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Button::new("export-list")
            .ghost()
            .small()
            .icon(IconName::Download)
            .tooltip("Export this list as CSV")
            .accessibility_label("Export this list as CSV")
            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx)))
    }

    /// Asks where, and writes what shows there.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (lines, rows, columns, views) = self.table();
        let zone = self.zone(cx);
        let title = format!("Content of {}", self.title());
        let title = title[..title.floor_char_boundary(LONGEST_NAME)].trim_end();
        let today = Utc::now().with_timezone(&zone).date_naive();
        let file = safe_name(&format!("{title} {today}.csv"));
        let folder = downloads().or_else(env::home_dir);
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        let asking = cx.prompt_for_new_path(&folder, Some(&file));
        let shell = self.shell.clone();
        // Someone has to know that a column isn't whole.
        let unseen = match columns.contains(&Column::Views) {
            true => rows
                .iter()
                .filter(|it| !views.contains_key(&lines.all[**it].id))
                .count(),
            false => 0,
        };
        // Someone who goes elsewhere still gets the file.
        window
            .spawn(cx, async move |cx| {
                let path = match asking.await {
                    Ok(Ok(Some(path))) => with_one_of(path, &["csv", "txt"]),
                    // Someone cancelled it.
                    Ok(Ok(None)) | Err(_) => return,
                    Ok(Err(error)) => Err(error.to_string()),
                };
                let count = rows.len();
                let written = match path {
                    Ok(path) => {
                        let writing = cx.background_spawn(async move {
                            let all: Vec<&Line> = rows.iter().map(|it| &lines.all[*it]).collect();
                            let kind = |it: &Line| look_of(it.kind, it.live).1;
                            let written = write_whole(&path, |out| {
                                manage::csv(out, &all, &columns, &views, zone, kind)
                            });
                            written.map(|()| path).map_err(|it| why_not_written(&it))
                        });
                        writing.await
                    }
                    Err(why) => Err(why),
                };
                let said = match written {
                    Ok(path) => {
                        let mut name = path.file_name().unwrap_or_default().display().to_string();
                        if unseen > 0 {
                            let unseen = items(unseen);
                            name += &format!(
                                ". Without the views of {unseen} that weren't on the screen"
                            );
                        }
                        exported(items(count), name, Some(path)).autohide(unseen == 0)
                    }
                    // Someone can be doing something else, and has to know that there is nothing.
                    Err(why) => Notification::error(why)
                        .title("The file isn't saved")
                        .stays(),
                };
                let _ = shell.update(cx, |shell, cx| shell.notify(said, cx));
            })
            .detach();
    }
}

impl Shell {
    fn change_chosen(
        &mut self,
        act: Act,
        ids: Vec<u64>,
        labels: Vec<(String, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = items(ids.len());
        match act {
            Act::Move => self.open_move(ids, window, cx),
            Act::Archive => self.ask_archive(ids, window, cx),
            Act::Delete => self.ask_trash(ids, window, cx),
            Act::Export => self.open_export(ids, window, cx),
            Act::AddLabel => self.add_label_to(ids, window, cx),
            Act::RemoveLabel => self.take_label_from(ids, labels, window, cx),
            Act::Status => self.choose_page_status_of(ids, window, cx),
            Act::Owner => self.choose_owner_of(ids, window, cx),
            Act::Star(on) => {
                let said = match on {
                    true => format!("Starred {all}"),
                    false => format!("Removed the star of {all}"),
                };
                self.change_all(
                    "star",
                    ids,
                    said,
                    move |store, ids, now| store.star_all(ids, on, now),
                    cx,
                );
            }
            Act::Watch(on) => {
                let said = match on {
                    true => format!("You watch {all} now"),
                    false => format!("You don't watch {all} any more"),
                };
                let act = move |store: &mut Store, ids: &[u64], now: DateTime<Utc>| {
                    Ok(store.watch_all(ids, on, now)?.map(|()| Undo::nothing()))
                };
                self.change_all("watch", ids, said, act, cx);
            }
        }
    }

    /// Makes one batch of these. Each is an edit of its own, and "Undo" takes back all of them.
    fn change_all(
        &mut self,
        what: &'static str,
        ids: Vec<u64>,
        said: String,
        act: impl FnOnce(&mut Store, &[u64], DateTime<Utc>) -> Result<Result<Undo, NotNow>, StoreError>
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = ids.first().copied() else {
            return;
        };
        let all = ids.clone();
        let act = move |store: &mut Store, now: DateTime<Utc>| -> Result<Undo, Refusal> {
            if ids.len() > 1 {
                plainly(store.start_batch(what, ids.len(), now).map(Ok))?;
            }
            plainly(act(store, &ids, now))
        };
        let changing = self.change_around(first, act, cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| match done {
                Ok(undo) => {
                    all.iter().for_each(|id| shell.wiki.details.forget(*id));
                    shell.on_wiki(WikiEvent::Changed(all), cx);
                    shell.say_changed_for(TO_UNDO, first, said, undo, cx);
                }
                Err(why) => shell.say_not_changed(&why, cx),
            });
        })
        .detach();
    }

    fn stop_batch(&mut self, made: DateTime<Utc>, cx: &mut Context<Self>) {
        // It is about no page in particular.
        let changing = self.change_around(
            0,
            move |store, _| plainly(store.stop_batch(made).map(Ok)),
            cx,
        );
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| match done {
                Ok(0) => shell.say("Everything went out already".into(), cx),
                Ok(count) => {
                    shell.on_wiki(WikiEvent::Edits, cx);
                    // The places in the tree are what they were.
                    if let Some(space) = shell.wiki.tree.as_ref().and_then(|it| it.read(cx).space())
                    {
                        shell.on_wiki(WikiEvent::Tree(space), cx);
                    }
                    let stay = match count {
                        1 => "1 item stays as it was".to_string(),
                        count => format!("{} stay as they were", items(count)),
                    };
                    shell.say(format!("Stopped. {stay}"), cx);
                }
                Err(why) => shell.say_not_changed(&why, cx),
            });
        })
        .detach();
    }

    fn add_label_to(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Add a label to {}", items(ids.len()));
        let finder = self.wiki.finder.read(cx);
        // Counting goes through all content, so not for every letter.
        let used: Vec<String> = finder.known().map_or(Vec::new(), |known| {
            let all = find::related(known, None, &[]);
            all.into_iter().map(|it| it.0).collect()
        });
        let weak = cx.weak_entity();
        let source = Source {
            hint: "Search, or type a new label",
            label: "Labels".into(),
            known: Rc::new(move |typed, _| {
                page_labels::found(typed, Some(Vec::new()), &used, &page_labels::OF_PAGE)
            }),
            ask: None,
            stays: false,
            choose: Rc::new(move |it, _, cx| {
                let (ids, name) = (ids.clone(), it.id);
                let said = format!("Added “{name}” to {}", items(ids.len()));
                let act = move |store: &mut Store, ids: &[u64], now: DateTime<Utc>| {
                    store.set_labels_of(ids, &[&name], &[], now)
                };
                let _ = weak.update(cx, |shell, cx| {
                    shell.change_all("label", ids, said, act, cx)
                });
            }),
        };
        pick::open(title, source, window, cx);
    }

    fn take_label_from(
        &mut self,
        ids: Vec<u64>,
        labels: Vec<(String, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if labels.is_empty() {
            return self.say(
                "None of these have a label, as far as Jirst knows".into(),
                cx,
            );
        }
        let title = format!("Remove a label from {}", items(ids.len()));
        let weak = cx.weak_entity();
        let source = Source {
            hint: "Search labels",
            label: "Labels".into(),
            known: Rc::new(move |typed, _| {
                let typed = typed.to_lowercase();
                let fits = labels.iter().filter(|it| it.0.contains(&typed));
                let all = fits.take(LABELS).map(|(label, count)| Choice {
                    id: label.clone(),
                    name: label.clone().into(),
                    hint: Some(format!("On {}", items(*count)).into()),
                    look: Look::Icon(IconName::Tag),
                    is_on: false,
                });
                Found {
                    all: all.collect(),
                    note: None,
                }
            }),
            ask: None,
            stays: false,
            choose: Rc::new(move |it, _, cx| {
                let (ids, name) = (ids.clone(), it.id);
                let said = format!("Removed “{name}”");
                let act = move |store: &mut Store, ids: &[u64], now: DateTime<Utc>| {
                    store.set_labels_of(ids, &[], &[&name], now)
                };
                let _ = weak.update(cx, |shell, cx| {
                    shell.change_all("label", ids, said, act, cx)
                });
            }),
        };
        pick::open(title, source, window, cx);
    }

    fn choose_page_status_of(
        &mut self,
        ids: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("Page status of {}", items(ids.len()));
        let (weak, at) = (cx.weak_entity(), ids.first().copied());
        let choose = move |status: Option<PageStatus>, cx: &mut App| {
            let ids = ids.clone();
            let all = items(ids.len());
            let said = match &status {
                Some(status) => format!("The status of {all} is “{}” now", status.name),
                None => format!("Removed the status of {all}"),
            };
            let act = move |store: &mut Store, ids: &[u64], now: DateTime<Utc>| {
                store.set_status_of(ids, status.as_ref(), now)
            };
            let _ = weak.update(cx, |shell, cx| {
                shell.change_all("status", ids, said, act, cx)
            });
        };
        status::choose(self, title, status::Now::Several, at, choose, window, cx);
    }

    fn choose_owner_of(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Change the owner of {}", items(ids.len()));
        let weak = cx.weak_entity();
        let choose = move |it: Choice, window: &mut Window, cx: &mut App| {
            let (weak, ids, person, name) = (weak.clone(), ids.clone(), it.id, it.name);
            let all = items(ids.len());
            let title = format!("Make {name} the owner of {all}?");
            let act = move |_: &mut Window, cx: &mut App| {
                let (ids, person) = (ids.clone(), person.clone());
                let said = format!("{name} owns {all} now");
                let act = move |store: &mut Store, ids: &[u64], now: DateTime<Utc>| {
                    Ok(store
                        .set_owner_of(ids, &person, now)?
                        .map(|()| Undo::nothing()))
                };
                let _ = weak.update(cx, |shell, cx| {
                    shell.change_all("owner", ids, said, act, cx)
                });
            };
            ask(title, owner::NO_WAY_BACK, "Change owner", act, window, cx);
        };
        let source = owner::people(self, "New owner", false, false, choose);
        pick::open(title, source, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_in_words() {
        let text = |count, left, stopped| {
            progress_text(&Batch {
                made: Utc::now(),
                what: "label".into(),
                count,
                left,
                stopped,
            })
        };
        assert_eq!(text(1200, 1080, 0), "Changing labels: 120 of 1,200");
        assert_eq!(text(3, 0, 1), "Changing labels: 2 of 3 done. 1 needs you");
        assert_eq!(text(4, 1, 2), "Changing labels: 1 of 4. 2 need you");
    }
}
