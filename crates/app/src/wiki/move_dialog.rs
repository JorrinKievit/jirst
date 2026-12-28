//! "Move…" and "Copy…": a place in any space, where it goes among what is there, and for a copy its
//! title and what goes along.

use std::rc::Rc;

use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role, SharedString,
    Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        list::{List, ListState},
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    store::StoreError,
    wiki::{
        Content, Kind, Life, Store,
        edits::{CopyWith, Target as Goal, TreeChange},
    },
};

use super::{
    copy::WikiCopy,
    drafts::untitled,
    edit::NOT_NOW,
    finder::Finder,
    first_publish::{Chose, Places, Spotted, with_below},
    pick,
    tree_menu::{To, Viewers, answers, part},
};
use crate::{
    shell::Shell,
    theme::ActiveRoles,
    ui::{name, problem},
};

/// More than this makes a menu that nobody reads. Dragging reaches the others.
const MOST_BESIDE: usize = 200;

/// The place among what is in the same thing.
#[derive(Clone, Copy, PartialEq)]
enum Among {
    Last,
    First,
    Behind(u64),
}

/// Of a copy.
struct Copying {
    content: Content,
    title: Entity<InputState>,
    /// The titles that the copies get this in front of.
    all: Vec<(Kind, u64, String)>,
    has_below: bool,
    /// The title of one, while what is below it goes along: the words in front of all of them that
    /// came from it, and the title itself.
    one: Option<(String, String)>,
    with: CopyWith,
    _typing: Subscription,
}

pub struct MoveForm {
    shell: WeakEntity<Shell>,
    wiki: WikiCopy,
    finder: Entity<Finder>,
    ids: Vec<u64>,
    copying: Option<Copying>,
    to: Option<Spotted>,
    places: Option<Entity<ListState<Places>>>,
    /// What is in that place already, in order.
    beside: Vec<(u64, SharedString)>,
    /// How many go along, because they are below one of these.
    along: usize,
    among: Among,
    viewers: Entity<Viewers>,
    change: FocusHandle,
    yes: FocusHandle,
    problem: Option<SharedString>,
    _hears: [Subscription; 2],
}

/// What a dialog needs to know of the copy.
struct Start {
    space: u64,
    to: Option<Spotted>,
    all: Vec<(Kind, u64, String)>,
}

fn read(store: &Store, content: &Content) -> Result<Start, StoreError> {
    let parent = match store.place_of(content.id)? {
        Some(place) => place.parent,
        None => None,
    };
    let space = store.space(content.space)?;
    let home = space.as_ref().and_then(|it| it.home);
    let parent = parent.filter(|it| Some(*it) != home);
    let parent = parent.map(|it| store.content(it)).transpose()?.flatten();
    let to = space.map(|space| Spotted::new(space, parent.as_ref()));
    let mut all = Vec::new();
    for id in with_below(store, vec![content.id])? {
        // Confluence can't copy what nobody published.
        if let Some(it) = store.content(id)?.filter(|it| it.status != Life::Draft) {
            all.push((it.kind, it.id, it.title));
        }
    }
    if all.is_empty() {
        // Something in the trash that the copy never had.
        all.push((content.kind, content.id, content.title.clone()));
    }
    Ok(Start {
        space: content.space,
        to,
        all,
    })
}

impl Shell {
    pub(super) fn open_move(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = ids.first().and_then(|id| self.target(*id)) else {
            return self.say(NOT_NOW.into(), cx);
        };
        let title = match ids.len() {
            1 => format!("Move {}", untitled(&target.content.title)),
            count => format!("Move {count} items"),
        };
        self.open_move_form(title, ids, target.content, None, window, cx);
    }

    pub(super) fn open_copy(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target(id) else {
            return self.say(NOT_NOW.into(), cx);
        };
        self.copy_as(target.content, window, cx);
    }

    /// Also of something in the trash, which the copy doesn't have to know.
    pub(super) fn copy_as(
        &mut self,
        content: Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("Copy {}", untitled(&content.title));
        let is_page = content.kind == Kind::Page;
        let first = match is_page {
            true => format!("Copy of {}", content.title),
            false => "Copy of ".into(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(first));
        self.open_move_form(title, vec![content.id], content, Some(input), window, cx);
    }

    fn open_move_form(
        &mut self,
        title: String,
        ids: Vec<u64>,
        content: Content,
        input: Option<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.wiki.copy.read(|store| read(store, &content));
        let Ok(Some(start)) = read else {
            return self.say(NOT_NOW.into(), cx);
        };
        let (shell, wiki, finder) = (
            cx.weak_entity(),
            self.wiki.copy.clone(),
            self.wiki.finder.clone(),
        );
        finder.update(cx, |finder, cx| finder.start(cx));
        let is_copy = input.is_some();
        let first = input.clone();
        let form = cx.new(|cx| {
            let viewers = cx.new(|_| Viewers::new());
            let hears = [
                cx.observe(&viewers, |_, _, cx| cx.notify()),
                cx.observe_in(
                    &finder,
                    window,
                    |this: &mut MoveForm, finder, window, cx| {
                        let finder = finder.read(cx);
                        let now = (finder.known().cloned(), finder.has_failed);
                        if let Some(list) = &this.places {
                            list.update(cx, |list, cx| {
                                let at = list.delegate_mut().read_again(now);
                                list.set_selected_index(at, window, cx);
                                cx.notify();
                            });
                        }
                    },
                ),
            ];
            let copying = input.map(|title| Copying {
                _typing: cx.subscribe_in(
                    &title,
                    window,
                    |this: &mut MoveForm, _, event, window, cx| match event {
                        InputEvent::Change => this.check(cx),
                        InputEvent::PressEnter { .. } => this.go(false, window, cx),
                        _ => {}
                    },
                ),
                title,
                has_below: start.all.len() > 1 && content.status != Life::Trashed,
                one: None,
                all: start.all,
                // As Confluence has them.
                with: CopyWith {
                    children: false,
                    files: true,
                    labels: true,
                    restrictions: true,
                    title: String::new(),
                },
                content,
            });
            let is_copy = copying.is_some();
            MoveForm {
                shell,
                wiki,
                finder,
                ids,
                copying,
                to: start.to.filter(|_| is_copy),
                places: None,
                beside: Vec::new(),
                along: 0,
                among: Among::Last,
                viewers,
                change: cx.focus_handle(),
                yes: cx.focus_handle(),
                problem: None,
                _hears: hears,
            }
        });
        let (list_first, space) = (!is_copy, start.space);
        pick::dialog(title.into(), 480., form.clone(), window, cx);
        // After this, because the form asks the main window.
        window.defer(cx, move |window, cx| {
            form.update(cx, |form, cx| match list_first {
                true => form.choose(space, window, cx),
                false => form.came_to(cx),
            });
            if let Some(input) = first {
                input.update(cx, |input, cx| {
                    input.focus_handle(cx).focus(window, cx);
                    input.select_all(window, cx);
                });
            }
        });
    }
}

impl MoveForm {
    fn goal(&self) -> Option<Goal> {
        let to = self.to.as_ref()?;
        let parent = to.parent.as_ref().map(|it| it.0);
        let parent = parent.or(to.space.home.filter(|_| !to.is_hidden));
        let before = match self.among {
            Among::Last => None,
            Among::First => self.beside.first().map(|it| it.0),
            Among::Behind(id) => {
                let at = self.beside.iter().position(|it| it.0 == id);
                at.and_then(|at| Some(self.beside.get(at + 1)?.0))
            }
        };
        Some(Goal {
            space: to.space.id,
            parent,
            before,
        })
    }

    /// Whether what is below it is copied. What isn't a page always goes with its own request,
    /// which puts words in front of the title.
    fn is_prefix(copying: &Copying) -> bool {
        copying.with.children || copying.content.kind != Kind::Page
    }

    fn change_it(&self) -> Option<TreeChange> {
        let to = self.goal()?;
        Some(match &self.copying {
            Some(it) => TreeChange::Copy {
                id: it.content.id,
                to,
                children: it.with.children,
                restrictions: it.with.restrictions,
            },
            None => TreeChange::Move {
                ids: self.ids.clone(),
                to,
            },
        })
    }

    /// There is another place, or something else goes along.
    fn came_to(&mut self, cx: &mut Context<Self>) {
        self.beside = match &self.to {
            Some(to) if !to.is_hidden => {
                let goal = self.goal();
                let parent = goal.and_then(|it| it.parent);
                let space = to.space.id;
                let read = self.wiki.read(|store| {
                    let tree = store.tree(space)?;
                    let rows = tree.rows.into_iter().chain(tree.other);
                    let rows =
                        rows.filter(|it| it.parent == parent && it.id != parent.unwrap_or(0));
                    // Something that nobody published has no place among the others.
                    let rows = rows.filter(|it| it.status != Life::Draft);
                    Ok(rows.map(|it| (it.id, untitled(&it.title))).collect())
                });
                read.ok().flatten().unwrap_or_default()
            }
            _ => Vec::new(),
        };
        if self.copying.is_none() {
            self.beside.retain(|it| !self.ids.contains(&it.0));
        }
        self.look(cx);
    }

    /// Who could see it there.
    fn look(&mut self, cx: &mut Context<Self>) {
        let (change, viewers, shell) = (self.change_it(), self.viewers.clone(), self.shell.clone());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                viewers.update(cx, |it, cx| it.look(change, shell, cx));
            });
        });
        self.check(cx);
    }

    /// Whether the titles can be there.
    fn check(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        cx.notify();
        let (Some(it), Some(to)) = (&self.copying, &self.to) else {
            return;
        };
        let words = it.title.read(cx).value().to_string();
        let titles: Vec<(Kind, String)> = match Self::is_prefix(it) {
            true => {
                let count = if it.with.children { it.all.len() } else { 1 };
                let all = it.all.iter().take(count);
                all.map(|(kind, _, title)| (*kind, format!("{words}{title}")))
                    .collect()
            }
            false => vec![(it.content.kind, words)],
        };
        let is_one = titles.len() == 1;
        let (space, shell, this) = (to.space.id, self.shell.clone(), cx.weak_entity());
        cx.defer(move |cx| {
            let Some(shell) = shell.upgrade() else { return };
            let why = shell.read(cx).no_titles(space, &titles, 0);
            let why = why.map(|(at, why)| match is_one {
                true => why,
                false => format!("{}: {why}", titles[at].1),
            });
            let _ = this.update(cx, |this, cx| {
                this.problem = why.map(Into::into);
                cx.notify();
            });
        });
    }

    /// Opens the list of places.
    fn choose(&mut self, space: u64, window: &mut Window, cx: &mut Context<Self>) {
        let is_move = self.copying.is_none();
        let takes_all = self.copying.as_ref().is_some_and(|it| it.with.children);
        let read = self.wiki.read(|store| {
            // Nothing goes into itself.
            let except = match is_move || takes_all {
                true => with_below(store, self.ids.clone())?,
                false => Vec::new(),
            };
            Ok((except, store.tree(space)?.rows))
        });
        let Ok(Some((except, tree))) = read else {
            self.problem = Some(NOT_NOW.into());
            return cx.notify();
        };
        let form = cx.weak_entity();
        let chose: Chose = Rc::new(move |to, window: &mut Window, cx: &mut App| {
            let _ = form.update(cx, |form, cx| form.chose(to, window, cx));
        });
        if is_move {
            self.along = except.len().saturating_sub(self.ids.len());
        }
        let mut places = Places::new(Kind::Page, space, except, self.finder.read(cx), chose);
        (places.tree, places.can_hide) = (tree, is_move);
        places.look();
        let list = cx.new(|cx| ListState::new(places, window, cx).searchable(true));
        list.update(cx, |list, cx| list.focus(window, cx));
        self.places = Some(list);
        cx.notify();
    }

    fn chose(&mut self, to: Option<Spotted>, window: &mut Window, cx: &mut Context<Self>) {
        let is_new = to.is_some();
        if to.is_none() && self.to.is_none() {
            return window.close_dialog(cx);
        }
        self.places = None;
        if to.is_some() {
            (self.to, self.among) = (to, Among::Last);
            self.came_to(cx);
        }
        // So Enter is enough after choosing.
        match is_new {
            true => self.yes.focus(window, cx),
            false => self.change.focus(window, cx),
        }
        cx.notify();
    }

    fn turn(&mut self, act: impl FnOnce(&mut CopyWith), cx: &mut Context<Self>) {
        if let Some(it) = &mut self.copying {
            act(&mut it.with);
            self.look(cx);
        }
    }

    /// The same field is for one title, or for words in front of all of them.
    fn with_children(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = &self.copying else { return };
        let (input, title) = (it.title.clone(), it.content.title.clone());
        if it.content.kind == Kind::Page {
            let typed = input.read(cx).value().to_string();
            let (one, now) = match (on, it.one.clone()) {
                (true, _) => {
                    let words = typed.strip_suffix(&*title).map(String::from);
                    let words = words.unwrap_or_else(|| "Copy of ".into());
                    (Some((words.clone(), typed)), words)
                }
                // Nothing that someone typed is gone.
                (false, Some((words, one))) if words == typed => (None, one),
                (false, _) => (None, format!("{typed}{title}")),
            };
            if let Some(it) = &mut self.copying {
                it.one = one;
            }
            input.update(cx, |input, cx| input.set_value(now, window, cx));
        }
        self.turn(|with| with.children = on, cx);
    }

    fn go(&mut self, keeps: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.is_some() || self.problem.is_some() {
            return;
        }
        if !keeps && !self.viewers.read(cx).is_noticed() {
            return;
        }
        let Some(goal) = self.goal() else { return };
        let agreed = self.viewers.read(cx).agreed(keeps);
        let copy = self.copying.as_ref().map(|it| {
            let title = it.title.read(cx).value();
            // The words in front of a title can end with a space.
            let title = match Self::is_prefix(it) {
                true => title.to_string(),
                false => title.trim().to_string(),
            };
            let with = CopyWith {
                title,
                ..it.with.clone()
            };
            (it.content.clone(), with)
        });
        let (shell, ids) = (self.shell.clone(), self.ids.clone());
        window.close_dialog(cx);
        window.defer(cx, move |_, cx| {
            let _ = shell.update(cx, |shell, cx| match copy {
                Some((content, with)) => shell.copy_content(&content, goal, with, agreed, cx),
                None => shell.move_content(ids, To::At(goal), agreed, cx),
            });
        });
    }

    fn place(&self, to: &Spotted, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = to.space.id;
        let change = Button::new("change-place")
            .small()
            .label("Change")
            .accessibility_label("Change where it goes")
            .track_focus(&self.change)
            .on_click(
                cx.listener(move |this, _, window, cx| match this.places.is_some() {
                    true => this.chose(None, window, cx),
                    false => this.choose(open, window, cx),
                }),
            );
        place_line(to, change, cx)
    }

    /// Where it goes among the others.
    fn among(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let to = self.to.as_ref().filter(|it| !it.is_hidden)?;
        // Confluence gives a copy a place itself: next to the original, or at the end.
        if self.beside.is_empty() || self.copying.is_some() {
            return None;
        }
        let words = |among: Among| -> SharedString {
            match among {
                Among::Last => "At the end".into(),
                Among::First => "At the start".into(),
                Among::Behind(id) => {
                    let title = self.beside.iter().find(|it| it.0 == id);
                    format!("After {}", title.map_or("", |it| &it.1)).into()
                }
            }
        };
        let last = self.beside.len() - 1;
        let behind = self.beside[..last].iter().take(MOST_BESIDE);
        let behind = behind.map(|it| Among::Behind(it.0));
        let all = [Among::Last, Among::First].into_iter().chain(behind);
        let all: Vec<_> = all.map(|it| (it, words(it))).collect();
        let (now, this) = (self.among, cx.weak_entity());
        let label = words(now);
        let what = to.title();
        Some(
            Button::new("place-among")
                .w_full()
                .justify_start()
                .dropdown_caret(true)
                .accessibility_label(format!("Place in {what}: {label}"))
                .child(div().flex_1().min_w_0().child(name("among", label)))
                .dropdown_menu(move |menu, window, _| {
                    let room = window.viewport_size().height * 0.5;
                    let menu = menu.max_h(room).max_w(px(420.)).scrollable(true);
                    all.iter().fold(menu, |menu, (among, words)| {
                        let (among, this) = (*among, this.clone());
                        let item = PopupMenuItem::new(words.clone()).checked(among == now);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.among = among;
                                cx.notify();
                            });
                        }))
                    })
                }),
        )
    }

    fn copy_parts(&self, it: &Copying, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.roles().text_muted;
        let small = |text: &'static str| div().text_xs().text_color(muted).child(text);
        let (is_prefix, with_all) = (Self::is_prefix(it), it.with.children);
        let label = match is_prefix {
            true => "Words in front of each title",
            false => "Title",
        };
        let title = Input::new(&it.title).id("copy-title").aria_label(label);
        // In the place of the hint, so nothing below it moves. With words in front, how that reads.
        let hint = match (&self.problem, is_prefix) {
            (Some(why), _) => problem(why.clone(), cx).text_xs().into_any_element(),
            (None, false) => small("A title can be in a space only once.").into_any_element(),
            (None, true) => {
                let first = format!("{}{}", it.title.read(cx).value(), it.content.title);
                let more = if with_all { it.all.len() - 1 } else { 0 };
                let text = match more {
                    0 => format!("Makes {first}"),
                    more => format!("Makes {first}, and {more} more"),
                };
                let line = div().id("first-copy").text_xs().text_color(muted);
                line.child(name("makes", text)).into_any_element()
            }
        };
        let check = |id: &'static str,
                     text: SharedString,
                     on: bool,
                     act: fn(&mut CopyWith, bool),
                     cx: &mut Context<Self>| {
            let turn = move |this: &mut Self, on: &bool, _: &mut Window, cx: &mut Context<Self>| {
                let on = *on;
                this.turn(move |with| act(with, on), cx);
            };
            let check = Checkbox::new(id).label(text).checked(on);
            check.on_click(cx.listener(turn))
        };
        let with = &it.with;
        let children = it.has_below.then(|| {
            let count = it.all.len() - 1;
            let text = match count {
                1 => "The 1 item below it".to_string(),
                count => format!("All {count} items below it"),
            };
            let turn = |this: &mut Self, on: &bool, window: &mut Window, cx: &mut Context<Self>| {
                this.with_children(*on, window, cx);
            };
            let check = Checkbox::new("with-children").label(text);
            check.checked(with.children).on_click(cx.listener(turn))
        });
        let files = check(
            "with-files",
            "Files".into(),
            with.files,
            |it, on| it.files = on,
            cx,
        );
        let labels = check(
            "with-labels",
            "Labels".into(),
            with.labels,
            |it, on| it.labels = on,
            cx,
        );
        let restrictions = check(
            "with-restrictions",
            "Who can see and edit it".into(),
            with.restrictions,
            |it, on| it.restrictions = on,
            cx,
        );
        v_flex()
            .gap_4()
            .child(part(label, v_flex().gap_1().child(title).child(hint)))
            .child(part(
                "Copy along",
                v_flex()
                    .gap_2()
                    .py_1()
                    .children(children)
                    .child(files)
                    .child(labels)
                    .child(restrictions)
                    .child(small("Comments and older versions stay behind.")),
            ))
    }
}

/// Where something goes, with the button to choose another place.
pub(super) fn place_line(to: &Spotted, change: Button, cx: &App) -> impl IntoElement + use<> {
    let (muted, sunken) = (cx.roles().text_muted, cx.roles().sunken);
    let space = SharedString::from(to.space.name.clone());
    let below: SharedString = match (&to.parent, to.is_hidden) {
        (Some((_, title)), _) => format!("In {title}").into(),
        (None, true) => "Under Other content, hidden from the tree".into(),
        (None, false) => "At the top of the space".into(),
    };
    h_flex()
        .id("goes-to")
        .role(Role::Label)
        .aria_label(format!("Goes to {space}, {below}"))
        .test_support()
        .px_3()
        .py_2()
        .gap_2()
        .rounded(cx.theme().radius)
        .bg(sunken)
        .text_sm()
        .child(Icon::new(IconName::BookOpen).small().text_color(muted))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(name("goes-to-space", space))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(name("goes-to-below", below)),
                ),
        )
        .child(change)
}

impl Render for MoveForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let places = self.places.as_ref().map(|list| {
            div()
                .id("places")
                .test_support()
                // The dialog would close too.
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.chose(None, window, cx);
                }))
                .h(px(280.))
                .border_1()
                .border_color(cx.roles().line)
                .rounded(cx.theme().radius)
                .child(
                    List::new(list)
                        .search_placeholder("Search pages and spaces")
                        .p_1(),
                )
        });
        let to = self.to.clone();
        let place = to.as_ref().map(|to| self.place(to, cx));
        let among = self.among(cx).filter(|_| self.places.is_none());
        // The list needs the room of the rest, or the buttons are out of view in a small window.
        let copy = self.copying.as_ref().filter(|_| self.places.is_none());
        let copy = copy.map(|it| self.copy_parts(it, cx));
        let why = self.problem.clone().filter(|_| copy.is_none());
        let is_hidden = to.as_ref().is_some_and(|it| it.is_hidden);
        let yes = match (&self.copying, is_hidden) {
            (Some(_), _) => "Copy",
            (None, true) => "Hide from the tree",
            (None, false) => "Move",
        };
        let is_ready = to.is_some() && self.places.is_none() && self.problem.is_none();
        let yes = Button::new("change-tree")
            .primary()
            .label(yes)
            .track_focus(&self.yes)
            .disabled(!is_ready)
            .on_click(cx.listener(|this, _, window, cx| this.go(false, window, cx)));
        let viewers = self.viewers.clone();
        let keep = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.go(true, window, cx);
        };
        let along = match self.along {
            0 => None,
            1 => Some("The item below goes along.".to_string()),
            count => Some(format!("The {count} items below go along.")),
        };
        let along = along.map(|it| div().text_sm().child(it));
        let shown = to.is_some().then(|| viewers.clone());
        v_flex()
            .gap_4()
            .children(copy)
            .children(along)
            .child(part(
                "Where",
                v_flex().gap_2().children(place).children(places),
            ))
            .children(among.map(|it| part("Place among what is there", it)))
            .children(why.map(|it| problem(it, cx)))
            .children(shown)
            .child(answers(&viewers, yes, keep, cx))
    }
}
