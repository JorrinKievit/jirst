//! The trash of a space: what is in it, bringing that back and deleting it for good. The copy doesn't
//! have it, so this asks Confluence and puts what waits to be sent on top.

use std::{collections::HashSet, ops::Range, rc::Rc};

use chrono::Utc;
use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent, Render, Role,
    ScrollStrategy, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::wiki::{
    Asked, Content, Kind, Store, WikiEvent,
    edits::{Agreed, Why, WikiEdit, WikiState},
};

use super::{
    actions::{Refusal, is_same_trouble, plainly, refused, words_of},
    copy::WikiCopy,
    drafts::untitled,
    links::{look_of, with_shell},
    space,
};
use crate::{
    edit::comment::confirm,
    releases::row_after,
    screens::Screen,
    shell::{Shell, ago, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{Note, name, notes_below, stay_in_view},
};

const ROW: gpui_kit::Pixels = px(44.);
const KEEP: &str = "Keep it";

pub struct TrashView {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    space: u64,
    name: SharedString,
    /// The last answer of Confluence. `None` before the first one.
    listed: Option<Vec<Content>>,
    /// Why there is no newer answer.
    trouble: Option<Asked>,
    asking: Option<Task<()>>,
    asks_again: bool,
    /// What waits to go in, come back or go for good.
    waits: Vec<i64>,
    /// These came back or went for good. Confluence can still list them for a moment.
    gone: HashSet<u64>,
    shown: Vec<Content>,
    /// What Confluence didn't take, with the title.
    refused: Vec<(WikiEdit, SharedString)>,
    cursor: usize,
    focus: FocusHandle,
    scroll: VirtualListScrollHandle,
}

impl TrashView {
    pub fn new(space: u64, shell: &Shell, cx: &mut Context<Shell>) -> Entity<TrashView> {
        let (this, copy) = (cx.weak_entity(), shell.wiki.copy.clone());
        let name = copy
            .read(|store| store.space(space))
            .ok()
            .flatten()
            .flatten();
        let ask = shell.ask_around();
        cx.new(|cx| {
            let mut view = TrashView {
                shell: this,
                copy,
                space,
                name: name.map_or("this space".into(), |it| it.name.into()),
                listed: None,
                trouble: None,
                asking: None,
                asks_again: false,
                waits: Vec::new(),
                gone: HashSet::new(),
                shown: Vec::new(),
                refused: Vec::new(),
                cursor: 0,
                focus: cx.focus_handle(),
                scroll: VirtualListScrollHandle::new(),
            };
            view.ask_with(ask, cx);
            view.look(cx);
            view
        })
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            self.asks_again = true;
            return;
        }
        if self.listed.is_none() {
            self.trouble = None;
        }
        let shell = self.shell.clone();
        let this = cx.weak_entity();
        // The main window can be busy with this now.
        cx.defer(move |cx| {
            let Some(shell) = shell.upgrade() else { return };
            let ask = shell.read(cx).ask_around();
            let _ = this.update(cx, |this, cx| this.ask_with(ask, cx));
        });
    }

    fn ask_with(
        &mut self,
        ask: Option<std::sync::Arc<dyn super::actions::AskAround>>,
        cx: &mut Context<Self>,
    ) {
        let space = self.space;
        let asking = cx
            .background_spawn(async move { ask.map_or(Err(Asked::Offline), |it| it.trash(space)) });
        self.asking = Some(cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                match answer {
                    Ok(all) => {
                        // It is out of the trash now. When it is there again, someone put it there.
                        this.gone.retain(|id| all.iter().any(|it| it.id == *id));
                        (this.listed, this.trouble) = (Some(all), None);
                    }
                    Err(why) => this.trouble = Some(why),
                }
                this.look(cx);
                if std::mem::take(&mut this.asks_again) {
                    this.ask(cx);
                }
            });
        }));
        cx.notify();
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let is_news = match event {
            WikiEvent::Tree(space) => *space == self.space,
            WikiEvent::Edits => true,
            _ => false,
        };
        if is_news {
            self.look(cx);
        }
        // Someone else can have deleted or restored something.
        if matches!(event, WikiEvent::Tree(_)) && is_news {
            self.ask(cx);
        }
    }

    /// The title of something in it, and where to see it.
    pub fn has(&self, id: u64) -> Option<(String, Screen)> {
        let it = self.listed.iter().flatten().find(|it| it.id == id)?;
        Some((it.title.clone(), space::trash(self.space)))
    }

    /// Whether a line here says that Confluence refused this edit.
    pub fn says(&mut self, edit: i64, cx: &mut Context<Self>) -> bool {
        self.look(cx);
        self.refused.iter().any(|it| it.0.id == edit)
    }

    /// Reads what waits. When something of that arrived, the last answer is old, and what is on the
    /// screen stays until there is a new one.
    fn look(&mut self, cx: &mut Context<Self>) {
        let (space, listed) = (self.space, self.listed.clone().unwrap_or_default());
        let read = self.copy.read(|store| {
            let edits = store.edits()?;
            let shown = store.in_trash(space, listed.clone())?;
            let mut refusals = Vec::new();
            // Something in the trash can have left the copy.
            let titles = listed.iter().map(|it| (it.id, untitled(&it.title)));
            let titles: std::collections::HashMap<_, _> = titles.collect();
            for id in edits.iter().map(|it| it.content).collect::<HashSet<_>>() {
                let own = refused(&edits, id, space);
                for edit in own.into_iter().filter(is_of_trash) {
                    let title = match titles.get(&id) {
                        Some(title) => Some(title.clone()),
                        None => store
                            .content(id)?
                            .filter(|it| it.space == space)
                            .map(|it| untitled(&it.title)),
                    };
                    refusals.extend(title.map(|it| (edit, it)));
                }
            }
            refusals.sort_by_key(|it| it.0.id);
            Ok((edits, shown, refusals))
        });
        let Ok(Some((edits, shown, refusals))) = read else {
            return;
        };
        self.refused = refusals;
        let waits: Vec<&WikiEdit> = edits.iter().filter(|it| is_of_trash(it)).collect();
        for edit in &waits {
            let is_going = matches!(edit.state, WikiState::Waiting | WikiState::Sending);
            match edit.step != "trash" && is_going {
                true => self.gone.insert(edit.content),
                false => self.gone.remove(&edit.content),
            };
        }
        let now: Vec<i64> = waits.iter().map(|it| it.id).collect();
        let arrived = self.waits.iter().any(|id| !now.contains(id));
        self.waits = now;
        if arrived {
            self.ask(cx);
        } else {
            self.shown = shown;
            self.shown.retain(|it| !self.gone.contains(&it.id));
        }
        self.cursor = self.cursor.min(self.shown.len().saturating_sub(1));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = row_after(self.cursor, self.shown.len(), event) {
            self.cursor = to;
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
            self.focus.focus(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    // What someone does.

    fn in_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        with_shell(&self.shell, act, window, cx);
    }

    fn restore(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.shown.get(at) else { return };
        let (id, space, said) = (it.id, self.space, untitled(&it.title));
        (self.cursor, _) = (at, self.focus.focus(window, cx));
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.restore_content(vec![id], space, Agreed::NotAsked, cx);
            shell.say(format!("Restoring {said}"), cx);
        };
        self.in_shell(act, window, cx);
    }

    fn purge(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.shown.get(at) else { return };
        let title = format!(
            "Delete {} for good? Nobody can bring it back.",
            untitled(&it.title)
        );
        let (ids, said) = (vec![it.id], untitled(&it.title));
        (self.cursor, _) = (at, self.focus.focus(window, cx));
        self.ask_purge(title, ids, said, window, cx);
    }

    fn purge_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.shown.iter().map(|it| it.id).collect();
        let title = match ids.len() {
            0 => return,
            1 => "Delete the 1 item in this trash for good? Nobody can bring it back.".into(),
            count => {
                let count = thousands(count as u64);
                format!(
                    "Delete all {count} items in this trash for good? Nobody can bring them back."
                )
            }
        };
        let said = match ids.len() {
            1 => "1 item".to_string(),
            count => format!("{} items", thousands(count as u64)),
        };
        self.focus.focus(window, cx);
        self.ask_purge(title, ids, said.into(), window, cx);
    }

    fn ask_purge(
        &self,
        title: String,
        ids: Vec<u64>,
        said: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (shell, space) = (self.shell.clone(), self.space);
        let act = move |_: &mut Window, cx: &mut gpui_kit::App| {
            let (ids, said) = (ids.clone(), said.clone());
            let _ = shell.update(cx, |shell, cx| {
                let Some(first) = ids.first().copied() else {
                    return;
                };
                let act = move |store: &mut Store| {
                    plainly(store.delete_for_good(&ids, Utc::now()).map(Ok)).map(drop)
                };
                let then =
                    move |shell: &mut Shell, (): (), _: &mut Window, cx: &mut Context<Shell>| {
                        shell.say(format!("Deleting {said} for good"), cx);
                    };
                shell.change_tree((first, vec![space]), act, then, cx);
            });
        };
        confirm(title, ("Delete for good", KEEP), act, window, cx);
    }

    /// Does something with a change that Confluence didn't take.
    fn settle(
        &mut self,
        (ids, content): (Vec<i64>, u64),
        act: fn(&mut Store, i64) -> Result<(), Refusal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let space = self.space;
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            let act = move |store: &mut Store| ids.iter().try_for_each(|id| act(store, *id));
            shell.change_tree((content, vec![space]), act, |_, (), _, _| {}, cx);
        };
        self.in_shell(act, window, cx);
    }

    // How it looks.

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let it = self.shown.get(at)?;
        let title = untitled(&it.title);
        let (icon, kind) = look_of(it.kind, it.live);
        let has_cursor = at == self.cursor;
        let changed = it
            .changed()
            .map(|it| format!("changed {}", ago(it, Utc::now())));
        let about = [Some(kind.to_string()), changed].into_iter().flatten();
        let about = about.collect::<Vec<_>>().join(", ");
        let muted = cx.roles().text_muted;
        let restore = Button::new(("restore", at))
            .small()
            .label("Restore")
            .accessibility_label(format!("Restore {title}"))
            .tab_stop(has_cursor)
            .when(has_cursor, |button| button.track_focus(&self.focus))
            .on_click(cx.listener(move |this, _, window, cx| this.restore(at, window, cx)));
        let purge = Button::new(("purge", at))
            .ghost()
            .small()
            .label("Delete for good")
            .accessibility_label(format!("Delete {title} for good"))
            .tab_stop(has_cursor)
            .on_click(cx.listener(move |this, _, window, cx| this.purge(at, window, cx)));
        let line = h_flex()
            .size_full()
            .px_2()
            .gap_2()
            .rounded(cx.theme().radius)
            .text_sm()
            .hover(|line| line.bg(cx.roles().hover))
            .child(Icon::new(icon).small().text_color(muted))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(name("trashed", title.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(about.clone()),
                    ),
            )
            .child(h_flex().flex_shrink_0().gap_1().child(purge).child(restore));
        let row = div()
            .id(("trash-row", at))
            .role(Role::ListItem)
            .aria_label(format!("{title}, {about}"))
            .aria_position_in_set(at)
            .test_support()
            .w_full()
            .h(ROW)
            .py_0p5()
            .child(line);
        Some(row.into_any_element())
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let sizes = Rc::new(vec![size(px(0.), ROW); self.shown.len()]);
        let rows = v_virtual_list(
            cx.entity(),
            "trash-rows",
            sizes,
            |this, range: Range<usize>, _, cx| {
                stay_in_view(&mut this.cursor, &range, this.shown.len());
                range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
            },
        );
        let rows = rows.size_full().px_2().pb_4().track_scroll(&self.scroll);
        div()
            .id("trash-list")
            .role(Role::List)
            .aria_label(format!("Trash of {}", self.name))
            .aria_size_of_set(self.shown.len())
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_key))
            .test_support()
            .size_full()
            .child(rows)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }

    /// Why Confluence gave no list.
    fn why(why: &Asked) -> &'static str {
        match why {
            Asked::Offline => "The trash is only in Confluence, and there is no connection now.",
            Asked::NotAllowed => "Confluence doesn't let you see the trash of this space.",
            _ => "Confluence didn't give the trash.",
        }
    }

    fn again(&self, cx: &mut Context<Self>) -> Button {
        Button::new("ask-trash-again")
            .small()
            .label("Try again")
            .on_click(cx.listener(|this, _, window, cx| {
                // The button goes when there is a list.
                this.focus.focus(window, cx);
                this.ask(cx);
            }))
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, text): (&str, &str) = match (&self.trouble, &self.listed) {
            (Some(why), None) => ("Jirst can't show the trash", Self::why(why)),
            (_, None) => ("Looking in the trash…", ""),
            _ => (
                "The trash is empty",
                "What someone deletes in this space comes here, and stays until it is deleted for good.",
            ),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let has_failed = self.trouble.is_some() && self.listed.is_none();
        let empty = Empty::new().header(header);
        let empty = match has_failed {
            true => empty.content(EmptyContent::new().child(self.again(cx))),
            false => empty,
        };
        div()
            .id("nothing")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            // What had the keyboard can be gone.
            .track_focus(&self.focus)
            .size_full()
            .child(empty)
            .test_support()
            .into_any_element()
    }

    /// A line for what Confluence didn't take, with what to do.
    fn stopped(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Many that went wrong the same way are one line.
        let mut groups: Vec<(&(WikiEdit, SharedString), Vec<i64>)> = Vec::new();
        for it in &self.refused {
            let same = groups.iter_mut();
            match same
                .into_iter()
                .find(|(first, _)| is_same_trouble(&first.0, &it.0))
            {
                Some((_, ids)) => ids.push(it.0.id),
                None => groups.push((it, vec![it.0.id])),
            }
        }
        let lines = groups.into_iter().map(|((edit, title), ids)| {
            let (id, content) = (edit.id, edit.content);
            let title: SharedString = match ids.len() {
                1 => title.clone(),
                count => format!("{} items", thousands(count as u64)).into(),
            };
            let all = ids.clone();
            let is_taken = edit.step == "restore"
                && matches!(edit.state, WikiState::Refused(Why::TitleTaken(_)));
            let text = SharedString::from(format!("{title}: {}", words_of(edit)));
            let known = self.listed.iter().flatten().find(|it| it.id == content);
            let known = known.filter(|it| it.kind == Kind::Page).cloned();
            let act = Button::new(("trash-again", id as u64)).small();
            let act = match (&edit.state, known.filter(|_| is_taken)) {
                (_, Some(page)) => {
                    act.label("Make a copy with another title…")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let page = page.clone();
                            let act =
                                move |shell: &mut Shell,
                                      window: &mut Window,
                                      cx: &mut Context<Shell>| {
                                    shell.copy_as(page, window, cx);
                                };
                            this.in_shell(act, window, cx);
                        }))
                }
                (WikiState::Asks, _) => {
                    act.label("Answer…")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let act =
                                move |shell: &mut Shell,
                                      window: &mut Window,
                                      cx: &mut Context<Shell>| {
                                    shell.answer_edit(id, window, cx);
                                };
                            this.in_shell(act, window, cx);
                        }))
                }
                _ => act
                    .label("Try again")
                    .accessibility_label(format!("Try again: {title}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let retry = |store: &mut Store, id| plainly(store.retry(id).map(Ok));
                        this.settle((all.clone(), content), retry, window, cx);
                    })),
            };
            let drop = Button::new(("trash-back", id as u64))
                .ghost()
                .small()
                .label(if ids.len() == 1 {
                    "Leave it"
                } else {
                    "Leave them"
                })
                .accessibility_label(match ids.len() {
                    1 => format!("Leave {title} as it is"),
                    _ => format!("Leave {title} as they are"),
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    let drop = |store: &mut Store, id| plainly(store.drop_edit(id));
                    this.settle((ids.clone(), content), drop, window, cx);
                }));
            h_flex()
                .id(("trash-refused", id as u64))
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .px_3()
                .py_1p5()
                .gap_2()
                .flex_wrap()
                .rounded(cx.theme().radius)
                .bg(cx.roles().warning_tint)
                .text_sm()
                .child(div().flex_1().min_w(px(200.)).child(text))
                .child(h_flex().gap_2().child(drop).child(act))
                .into_any_element()
        });
        lines.collect()
    }
}

pub(super) fn is_of_trash(edit: &WikiEdit) -> bool {
    matches!(&*edit.step, "trash" | "restore" | "purge")
}

impl Render for TrashView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let count = match (self.shown.len(), &self.listed) {
            (_, None) => "".into(),
            (1, _) => "1 item".to_string(),
            (count, _) => format!("{} items", thousands(count as u64)),
        };
        let head = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_2()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("trash-of", self.name.clone())),
            )
            .child(div().text_sm().text_color(muted).child(count))
            .child(div().flex_1())
            .when(!self.shown.is_empty() && self.listed.is_some(), |head| {
                head.child(
                    Button::new("empty-trash")
                        .small()
                        .icon(IconName::Trash)
                        .label("Empty trash…")
                        .on_click(cx.listener(|this, _, window, cx| this.purge_all(window, cx))),
                )
            });
        let body = match self.shown.is_empty() {
            true => self.nothing(cx),
            false => self.list(cx),
        };
        let stopped = self.stopped(cx);
        let mut notes = Vec::new();
        if let (Some(why), false) = (&self.trouble, self.shown.is_empty()) {
            notes.push(Note {
                text: "This can be out of date.".into(),
                detail: Self::why(why).into(),
                is_problem: true,
                button: Some(self.again(cx)),
            });
        }
        notes.push(Note {
            text: "Folders, whiteboards and databases are in the trash of Confluence itself."
                .into(),
            detail: "Confluence only lists pages and blog posts for Jirst.".into(),
            is_problem: false,
            button: None,
        });
        v_flex()
            .id("wiki-trash")
            .aria_label("Trash")
            .test_support()
            .size_full()
            .child(head)
            .children((!stopped.is_empty()).then(|| {
                // The rows keep room, however many there are.
                v_flex()
                    .id("trash-stopped")
                    .test_support()
                    .flex_shrink_0()
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .px_4()
                    .pb_2()
                    .gap_2()
                    .children(stopped)
            }))
            .child(div().flex_1().min_h_0().child(body))
            .children(notes_below(notes, cx))
    }
}
