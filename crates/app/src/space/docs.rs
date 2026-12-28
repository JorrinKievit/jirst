//! "Docs" of a space in Jira: the content tree of a Confluence space that someone chose, with the
//! open page next to it.
//!
//! The tree is the one of the sidebar on the side of Confluence, and a page is the same view as
//! there. Only one of the two places shows at a time.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Pixels, Render, Role, SharedString,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    search::fold,
    store::StoreError,
    wiki::{Life, Space, WikiEvent},
};
use serde::{Deserialize, Serialize};

use crate::{
    message::Notification,
    palette::Command,
    screens::{LAST, Screen, Spot, Tab},
    shell::Shell,
    theme::ActiveRoles,
    wiki::{
        copy::WikiCopy,
        links::with_shell,
        pick::{self, Choice, Found, Look, PickList, Source},
        screens::WikiScreen,
        side::{NOT_HERE, Side},
        space::overview,
    },
};

pub const DOCS: Tab = Tab {
    name: "Docs",
    // `shown` in `screens.rs` leaves it out without a Confluence. Jira doesn't say whether a space
    // has it on.
    shown: |_, _| true,
    screen: |board, space| Screen::Docs {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
        content: None,
    },
};

/// With the id of a space in Jira behind it, the setting with what someone [`Chosen`] there.
const CHOSEN: &str = "app.docs.";
const TREE: Pixels = px(280.);
/// With less than this, the tree and the page take turns.
const BOTH: Pixels = px(720.);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Chosen {
    /// The id of the space in Confluence.
    space: u64,
    /// To say which one went.
    name: String,
    /// What was open last.
    content: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    /// The id of the space in Confluence.
    Open(u64),
    /// Someone has to choose one, and why the one they had doesn't show.
    Choose(Option<SharedString>),
    Unread,
}

/// What the main window keeps for this tab.
#[derive(Default)]
pub struct Docs {
    /// `None` on another screen.
    state: Option<State>,
    /// Of the two that take turns.
    shows_tree: Rc<Cell<bool>>,
    width: Rc<Cell<Pixels>>,
}

impl Docs {
    fn is_narrow(&self) -> bool {
        let width = self.width.get();
        width > px(0.) && width < BOTH
    }
}

/// The choices, with those that have the name of the space in Jira on top.
pub(crate) fn spaces(copy: &WikiCopy, name: &str, chosen: Option<u64>, typed: &str) -> Found {
    let read = copy.read(|store| Ok((store.spaces()?, store.is_copied()?)));
    let Ok(read) = read else {
        return Found {
            all: Vec::new(),
            note: Some("Jirst can't read its copy of Confluence".into()),
        };
    };
    let (mut all, is_copied) = read.unwrap_or_default();
    let words = fold(typed);
    all.retain(|it| {
        let name = fold(&format!("{} {}", it.name, it.key));
        words.split_whitespace().all(|word| name.contains(word))
    });
    let same = fold(name);
    all.sort_by_cached_key(|it| {
        let name = fold(&it.name);
        let is_star = it.starred == Some(true);
        (
            it.archived,
            name != same,
            !is_star,
            it.personal,
            name,
            it.key.clone(),
        )
    });
    let choice = |it: Space| Choice {
        id: it.id.to_string(),
        name: it.name.into(),
        hint: Some(match it.archived {
            true => format!("{}, archived", it.key).into(),
            false => it.key.into(),
        }),
        look: Look::Icon(IconName::BookOpen),
        is_on: chosen == Some(it.id),
    };
    Found {
        all: all.into_iter().map(choice).collect(),
        note: (!is_copied).then(|| "Jirst is still copying Confluence, so more can come.".into()),
    }
}

/// What shows without an open page.
pub struct Start {
    shell: WeakEntity<Shell>,
    /// The name of the space in Jira.
    name: SharedString,
    list: PickList,
}

impl Start {
    pub fn new(
        space: &str,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Start> {
        let source = shell.docs_source(space, true, cx);
        let list = pick::list(source, window, cx);
        let (shell, name) = (cx.weak_entity(), shell.docs_name(space));
        cx.new(|cx| {
            cx.observe(&list, |_, _, cx| cx.notify()).detach();
            Start { shell, name, list }
        })
    }
}

impl Focusable for Start {
    fn focus_handle(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.list.focus_handle(cx)
    }
}

impl Render for Start {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.upgrade();
        let state = shell.and_then(|it| it.read(cx).wiki.docs.state.clone());
        let empty = |title: &'static str, text: &'static str| {
            let header = EmptyHeader::new()
                .title(EmptyTitle::new().child(title))
                .description(EmptyDescription::new().child(text));
            Empty::new().header(header)
        };
        let why = match state {
            Some(State::Choose(why)) => why,
            Some(State::Unread) => {
                let again =
                    Button::new("read-docs-again")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, window, cx| {
                            with_shell(&this.shell, Shell::reopen_docs, window, cx);
                        }));
                let text = "Jirst can't read its copy of Confluence.";
                let empty = empty("The docs don't show now", text);
                return empty
                    .content(EmptyContent::new().child(again))
                    .into_any_element();
            }
            _ => {
                return empty("No page open", "Choose one in the tree on the left.")
                    .into_any_element();
            }
        };
        let roles = cx.roles();
        let title = "Choose a Confluence space";
        let text = format!(
            "Its pages show here, next to the work in {}. This is only for you, on this computer.",
            self.name
        );
        let why = why.map(|why| {
            div()
                .id("docs-went")
                .role(Role::Status)
                .aria_label(why.clone())
                .test_support()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(roles.warning_tint)
                .text_sm()
                .child(why)
        });
        let all = v_flex()
            .w_full()
            .max_w(px(440.))
            .gap_3()
            .children(why)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .id("choose-docs")
                            .role(Role::Heading)
                            .aria_label(title)
                            .test_support()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(roles.text_muted)
                            .child(SharedString::from(text)),
                    ),
            )
            .child(pick::draw(&self.list, 8.5, cx));
        div()
            .id("docs-start")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .child(h_flex().w_full().justify_center().child(all))
            .into_any_element()
    }
}

impl Shell {
    fn docs_name(&self, space: &str) -> SharedString {
        let space = self.space(space);
        space.map_or("this space".into(), |it| it.name.clone().into())
    }

    /// `None` when nobody chose one yet.
    fn chosen_docs(&self, space: &str) -> Result<Option<Chosen>, StoreError> {
        let store = self.copy.store.borrow();
        let setting = |it: &jirst_core::store::Store| it.setting(&format!("{CHOSEN}{space}"));
        let json = store.as_ref().map_or(Ok(None), setting)?;
        // What another version of Jirst wrote can be something else. Then someone chooses again.
        Ok(json.and_then(|it| serde_json::from_str(&it).ok()))
    }

    fn save_docs(&mut self, space: &str, chosen: &Chosen, cx: &mut Context<Self>) {
        if let Ok(json) = serde_json::to_string(chosen) {
            self.set(&format!("{CHOSEN}{space}"), &json, cx);
        }
    }

    fn docs_state(&self, space: &str) -> State {
        if self.wiki.copy.is_shut() {
            return State::Unread;
        }
        let chosen = match self.chosen_docs(space) {
            Ok(Some(chosen)) => chosen,
            Ok(None) => return State::Choose(None),
            Err(_) => return State::Unread,
        };
        let copy = &self.wiki.copy;
        let read = copy.read(|it| Ok((it.space(chosen.space)?.is_some(), it.is_copied()?)));
        let (is_there, is_copied) = match read {
            Ok(Some(read)) => read,
            // There is no copy yet.
            Ok(None) => (false, false),
            Err(_) => return State::Unread,
        };
        let name = &chosen.name;
        match (is_there, is_copied) {
            (true, _) => State::Open(chosen.space),
            (false, false) => {
                let why = format!("{name} isn't here yet. Jirst is still copying Confluence.");
                State::Choose(Some(why.into()))
            }
            (false, true) => {
                let why = format!("{name} is gone, or you can't see it any more.");
                State::Choose(Some(why.into()))
            }
        }
    }

    /// The space in Jira whose docs are on the screen, and the Confluence space that they are.
    pub(crate) fn open_docs(&self) -> Option<(&str, u64)> {
        let Screen::Docs { space, .. } = &self.screens.here.as_ref()?.screen else {
            return None;
        };
        match self.wiki.docs.state {
            Some(State::Open(id)) => Some((space, id)),
            _ => None,
        }
    }

    /// Whether the content tree belongs to what is on the screen.
    pub(crate) fn has_tree_here(&self) -> bool {
        self.screens.side() == Side::Confluence || self.open_docs().is_some()
    }

    /// The page to open: the one that someone asks for, or else what was open last, or else the
    /// overview. None when it isn't in the chosen space.
    pub(crate) fn settled_docs(&self, space: &str, content: Option<&str>) -> Option<String> {
        let chosen = self.chosen_docs(space).ok()??;
        let asked = content.and_then(|it| it.parse().ok());
        let found = self.wiki.copy.read(|store| {
            let Some(space) = store.space(chosen.space)? else {
                return Ok(None);
            };
            for id in [asked, chosen.content, space.home].into_iter().flatten() {
                // One that was only here can have another id by now.
                let it = store.content(id)?.filter(|it| it.space == space.id);
                let it = it.filter(|it| match it.status {
                    Life::Current | Life::Draft => true,
                    // It has a row in the tree, but it doesn't open by itself.
                    Life::Archived => asked == Some(id),
                    Life::Trashed => false,
                });
                if let Some(it) = it {
                    return Ok(Some(it.id));
                }
            }
            Ok(None)
        });
        found.ok()?.flatten().map(|id| id.to_string())
    }

    /// The same content next to the tree, when the docs are open and it is in their space.
    pub(crate) fn within_docs(&self, to: &Screen) -> Option<Screen> {
        let (space, chosen) = self.open_docs()?;
        let id = match to {
            Screen::Wiki(WikiScreen::Content {
                id,
                comment: None,
                version: None,
            }) => id.parse().ok()?,
            Screen::Wiki(WikiScreen::Space { space }) if *space == chosen.to_string() => {
                let home = self.wiki.copy.read(|store| store.space(chosen));
                home.ok()???.home?
            }
            _ => return None,
        };
        let content = self.wiki.copy.read(|store| store.content(id)).ok()???;
        (content.space == chosen).then(|| Screen::Docs {
            space: space.into(),
            board: self.current_board().map(String::from),
            content: Some(content.id.to_string()),
        })
    }

    /// Works out what this tab shows. Gives the Confluence space and the open content.
    pub(crate) fn follow_docs(&mut self, cx: &mut Context<Self>) -> Option<(u64, Option<u64>)> {
        let here = self.screens.here.as_ref().map(|it| it.screen.clone());
        let Some(Screen::Docs { space, content, .. }) = here else {
            self.wiki.docs.state = None;
            self.wiki.docs.shows_tree.set(false);
            return None;
        };
        let state = self.docs_state(&space);
        self.wiki.docs.state = Some(state.clone());
        let State::Open(id) = state else { return None };
        let content = content.and_then(|it| it.parse().ok());
        if let (Some(_), Ok(Some(chosen))) = (content, self.chosen_docs(&space))
            && chosen.content != content
        {
            self.save_docs(&space, &Chosen { content, ..chosen }, cx);
        }
        Some((id, content))
    }

    /// The open page is gone, so the next time isn't there either.
    pub(crate) fn forget_docs_page(&mut self, space: &str, cx: &mut Context<Self>) {
        if let Ok(Some(chosen)) = self.chosen_docs(space) {
            let content = None;
            self.save_docs(space, &Chosen { content, ..chosen }, cx);
        }
    }

    /// Shows the tab again, because its space came or went.
    fn reopen_docs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(here) = self.screens.here.clone() else {
            return;
        };
        let Screen::Docs { space, .. } = &here.screen else {
            return;
        };
        if self.page_in_editor(cx).is_some() {
            // Nobody asked for this, so what someone writes in stays.
            self.wiki.docs.state = Some(self.docs_state(space));
            return cx.notify();
        }
        let tree = self.wiki.tree.as_ref();
        let had_keyboard = self.view_focus.contains_focused(window, cx)
            || tree.is_some_and(|it| it.read(cx).has_keyboard(window, cx));
        self.screens.here = Some(self.settled(here));
        self.show_screen(window, cx);
        if had_keyboard {
            let to = self.wiki_focus(cx);
            to.unwrap_or_else(|| self.view_focus.clone())
                .focus(window, cx);
        }
    }

    /// News from the sync of Confluence.
    pub(crate) fn tell_docs(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let is_news = matches!(
            event,
            WikiEvent::Spaces
                | WikiEvent::Tree(_)
                | WikiEvent::Changed(_)
                | WikiEvent::Progress { .. }
                | WikiEvent::Unreadable { .. }
        );
        let here = self.screens.here.clone().filter(|_| is_news);
        let Some(here) = here else { return };
        let Screen::Docs { space, content, .. } = &here.screen else {
            return;
        };
        if let Some(start) = self
            .screens
            .view()
            .and_then(|it| it.downcast::<Start>().ok())
        {
            let list = start.read(cx).list.clone();
            pick::refresh(&list, cx);
        }
        let is_other = self.wiki.docs.state.as_ref() != Some(&self.docs_state(space));
        // Such as an overview that came later than its space.
        let has_page = content.is_none() && self.settled(here.clone()) != here;
        if is_other || has_page {
            self.reopen_docs_soon(cx);
        }
    }

    /// Someone who was writing kept the page when its space went, and is done now.
    pub(crate) fn docs_after_editor(&mut self, cx: &mut Context<Self>) {
        let is_docs = matches!(self.wiki.docs.state, Some(State::Choose(_) | State::Unread));
        if is_docs && self.screens.shown_content().is_some() {
            self.reopen_docs_soon(cx);
        }
    }

    fn reopen_docs_soon(&self, cx: &mut Context<Self>) {
        let (shell, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.reopen_docs(window, cx))
            });
        });
    }

    /// The Confluence went while someone was in the docs of this space.
    pub(crate) fn leave_docs(
        &mut self,
        (space, board): (String, Option<String>),
        cx: &mut Context<Self>,
    ) {
        let screen = match &board {
            Some(board) => Screen::Board(board.clone()),
            None => (super::LIST.screen)(None, &space),
        };
        let to = Spot {
            screen,
            board,
            side: Side::Jira,
        };
        if !self.is_there(&to) {
            return;
        }
        // Without it, only the next start is different.
        if let Ok(spot) = serde_json::to_string(&to) {
            self.set(LAST, &spot, cx);
        }
        self.screens.here = Some(to);
        self.wiki.docs.state = None;
        let text = format!("{NOT_HERE} any more, so the docs of this space are gone.");
        self.notify(Notification::warning(text).autohide(false), cx);
        let (shell, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let tree = shell.wiki.tree.as_ref();
                    let had_keyboard = shell.view_focus.contains_focused(window, cx)
                        || tree.is_some_and(|it| it.read(cx).has_keyboard(window, cx));
                    shell.show_screen(window, cx);
                    if let Some(here) = shell.screens.here.clone().filter(|_| had_keyboard) {
                        shell.focus_of(&here.screen, cx).focus(window, cx);
                    }
                })
            });
        });
    }

    // Choosing.

    fn docs_source(&self, space: &str, stays: bool, cx: &Context<Self>) -> Source {
        let (shell, copy) = (cx.weak_entity(), self.wiki.copy.clone());
        let (name, space) = (self.docs_name(space), space.to_string());
        let chosen = self.chosen_docs(&space).ok().flatten();
        let chosen = chosen.map(|it| it.space);
        Source {
            hint: "Search spaces",
            label: "Confluence spaces".into(),
            known: Rc::new(move |typed, _| spaces(&copy, &name, chosen, typed)),
            ask: None,
            stays,
            choose: Rc::new(move |it, window, cx| {
                let Ok(id) = it.id.parse() else { return };
                let (space, name) = (space.clone(), it.name.to_string());
                let choose =
                    move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                        shell.choose_docs(&space, (id, name), window, cx);
                    };
                with_shell(&shell, choose, window, cx);
            }),
        }
    }

    pub(crate) fn choose_other_docs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Screen::Docs { space, .. }) = self.screens.here.as_ref().map(|it| &it.screen)
        else {
            return;
        };
        let title = format!("Docs of {}", self.docs_name(space));
        let source = self.docs_source(space, false, cx);
        pick::open(title, source, window, cx);
    }

    fn choose_docs(
        &mut self,
        space: &str,
        (id, name): (u64, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The same one again keeps the open page.
        let was = self.chosen_docs(space).ok().flatten();
        let was = was.filter(|it| it.space == id);
        let chosen = Chosen {
            space: id,
            name,
            content: was.and_then(|it| it.content),
        };
        self.save_docs(space, &chosen, cx);
        // Someone can be elsewhere by now.
        let here = self.screens.here.clone();
        let Some(here) =
            here.filter(|it| matches!(&it.screen, Screen::Docs { space: it, .. } if it == space))
        else {
            return;
        };
        let to = self.settled(here);
        self.show(to, window, cx);
        // The list had the keyboard, and it is gone.
        if self.open_docs().is_some() {
            self.show_docs_tree(window, cx);
        }
    }

    // The tree and the page.

    /// Brings the tree on the screen, with the keyboard.
    pub(crate) fn show_docs_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docs = &self.wiki.docs;
        docs.shows_tree.set(docs.is_narrow());
        if let Some(tree) = self.wiki.tree.clone() {
            // A dialog that closes gives the keyboard back first.
            window.defer(cx, move |window, cx| {
                tree.read(cx).focus_handle(cx).focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Someone opened a page in the tree.
    pub(crate) fn show_docs_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wiki.docs.shows_tree.set(false);
        let tree = self.wiki.tree.as_ref();
        let in_tree = tree.is_some_and(|it| it.read(cx).has_keyboard(window, cx));
        if in_tree && self.wiki.docs.is_narrow() {
            let page = self.wiki_focus(cx);
            page.unwrap_or_else(|| self.view_focus.clone())
                .focus(window, cx);
        }
        cx.notify();
    }

    /// The other side of the window, with the same page.
    pub(crate) fn docs_to_confluence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, space)) = self.open_docs() else {
            return;
        };
        let screen = match self.screens.shown_content() {
            Some(id) => Screen::Wiki(WikiScreen::Content {
                id: id.to_string(),
                comment: None,
                version: None,
            }),
            None => overview(space),
        };
        let to = Spot {
            screen,
            board: None,
            side: Side::Confluence,
        };
        self.go_to_spot(to, window, cx);
    }

    /// The tree, and next to it this view of the open page.
    pub(crate) fn beside_docs_tree(&self, view: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let tree = self.open_docs().and_then(|_| self.wiki_sidebar(cx));
        let Some(tree) = tree else { return view };
        let (roles, docs) = (cx.roles(), &self.wiki.docs);
        let has_page = self.screens.shown_content().is_some();
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id).ghost().small().icon(icon).label(label)
        };
        let bar = |button: Button| {
            h_flex()
                .flex_shrink_0()
                .h_10()
                .px_2()
                .border_b_1()
                .border_color(roles.line)
                .child(button)
        };
        let both = match (docs.is_narrow(), docs.shows_tree.get() || !has_page) {
            (false, _) => div()
                .flex()
                .size_full()
                .child(
                    div()
                        .w(TREE)
                        .h_full()
                        .flex_shrink_0()
                        .border_r_1()
                        .border_color(roles.line)
                        .bg(roles.chrome)
                        .child(tree),
                )
                .child(v_flex().flex_1().min_w_0().h_full().child(view)),
            (true, true) => {
                let back = has_page.then(|| {
                    let back = button("docs-page", IconName::ArrowLeft, "Back to the page");
                    bar(back.on_click(cx.listener(|shell, _, window, cx| {
                        shell.show_docs_page(window, cx);
                        if let Some(focus) = shell.wiki_focus(cx) {
                            focus.focus(window, cx);
                        }
                    })))
                });
                let tree = div().flex_1().min_h_0().child(tree);
                v_flex()
                    .size_full()
                    .bg(roles.chrome)
                    .children(back)
                    .child(tree)
            }
            (true, false) => {
                let content = button("docs-content", IconName::ListTree, "Content");
                let content = content.on_click(cx.listener(|shell, _, window, cx| {
                    shell.show_docs_tree(window, cx);
                }));
                v_flex().size_full().child(bar(content)).child(view)
            }
        };
        let (width, shell) = (docs.width.clone(), cx.weak_entity());
        let (shows_tree, list) = (docs.shows_tree.clone(), self.wiki.tree.clone());
        div()
            .id("docs")
            .flex_1()
            .min_h_0()
            .on_prepaint(move |bounds, window, cx| {
                let was = width.replace(bounds.size.width);
                if was == bounds.size.width
                    || (was > px(0.) && was < BOTH) == (bounds.size.width < BOTH)
                {
                    return;
                }
                // Another part shows now, and the keyboard stays where it was. The next frame has to
                // know it, because a tree that isn't drawn loses the keyboard.
                let in_tree = list
                    .as_ref()
                    .is_some_and(|it| it.read(cx).has_keyboard(window, cx));
                shows_tree.set(in_tree);
                let shell = shell.clone();
                window.on_next_frame(move |_, cx| {
                    let _ = shell.update(cx, |_, cx| cx.notify());
                });
            })
            .child(both)
            .into_any_element()
    }
}

pub fn commands(shell: &Shell, _: &App) -> Vec<Command> {
    if shell.open_docs().is_none() {
        return Vec::new();
    }
    vec![
        Command {
            name: "Choose another space for the docs".into(),
            icon: IconName::BookOpen,
            keys: None,
            run: Shell::choose_other_docs,
        },
        Command {
            name: "Open the docs in Confluence".into(),
            icon: IconName::Repeat,
            keys: None,
            run: Shell::docs_to_confluence,
        },
    ]
}
