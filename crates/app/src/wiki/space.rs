//! What can be done with a whole space of Confluence, and the screen of one without an overview. The
//! overview itself is a page, so that opens as one.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, Render, Role, SharedString,
    Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    edits::is_new,
    site::SiteUrl,
    wiki::{Space, Store, WikiEvent},
};

use super::{
    copy::WikiCopy, links::with_shell, page::PageView, screens::WikiScreen,
    space_settings::settings, usual_keys,
};
use crate::{
    palette::Command,
    screens::{Screen, Spot},
    shell::Shell,
    theme::ActiveRoles,
    ui::{self, Hint},
};

/// Where Confluence has a space.
pub fn address(site: &SiteUrl, key: &str) -> Option<String> {
    let mut url = url::Url::parse(&site.to_string()).ok()?;
    url.path_segments_mut()
        .ok()?
        .extend(["wiki", "spaces", key]);
    Some(url.into())
}

pub fn overview(space: u64) -> Screen {
    Screen::Wiki(WikiScreen::Space {
        space: space.to_string(),
    })
}

pub fn blog(space: u64) -> Screen {
    Screen::Wiki(WikiScreen::Blog {
        space: space.to_string(),
    })
}

/// Everything in it, to change several at once.
pub fn manage(space: u64) -> Screen {
    Screen::Wiki(WikiScreen::Manage {
        space: space.to_string(),
    })
}

pub fn trash(space: u64) -> Screen {
    Screen::Wiki(WikiScreen::Trash {
        space: space.to_string(),
    })
}

/// The personal space of this person. Its key is their account id without its signs.
pub fn is_own(space: &Space, account: &str) -> bool {
    let id = account.chars().filter(char::is_ascii_alphanumeric);
    let key = space.key.strip_prefix('~').filter(|it| !it.is_empty());
    space.personal && key.is_some_and(|key| id.eq(key.chars()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Overview,
    Blog,
}

/// What a menu of a space needs to know.
#[derive(Clone)]
pub struct About {
    pub id: u64,
    /// The part that is open, so the menu doesn't offer to open it.
    pub open: Option<Part>,
    /// `None` when Jirst doesn't know it yet.
    pub is_starred: Option<bool>,
    pub url: Option<String>,
}

/// Everything that can be done with a space, wherever its menu is. A feature adds its line here.
pub fn menu(menu: PopupMenu, about: &About, shell: &WeakEntity<Shell>) -> PopupMenu {
    let id = about.id;
    let item = |name: &'static str,
                icon: IconName,
                act: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>)| {
        let shell = shell.clone();
        PopupMenuItem::new(name)
            .icon(icon)
            .on_click(move |_, window, cx| {
                with_shell(
                    &shell,
                    move |shell, window, cx| act(shell, id, window, cx),
                    window,
                    cx,
                );
            })
    };
    let menu = match about.open == Some(Part::Overview) {
        true => menu,
        false => menu.item(item(
            "Open overview",
            IconName::BookOpen,
            |shell, id, window, cx| {
                shell.go(overview(id), window, cx);
            },
        )),
    };
    let menu = match about.open == Some(Part::Blog) {
        true => menu,
        false => menu.item(item(
            "Open blog",
            IconName::Newspaper,
            |shell, id, window, cx| {
                shell.go(blog(id), window, cx);
            },
        )),
    };
    let menu = match about.is_starred {
        None => menu,
        Some(true) => menu.item(item("Remove star", IconName::Star, |shell, id, _, cx| {
            shell.star_wiki_space(id, false, cx);
        })),
        Some(false) => menu.item(item(
            "Star this space",
            IconName::Star,
            |shell, id, _, cx| {
                shell.star_wiki_space(id, true, cx);
            },
        )),
    };
    let menu = menu.item(item("Labels", IconName::Tag, |shell, id, window, cx| {
        let space = Some(id.to_string());
        let labels = WikiScreen::Labels { space, label: None };
        shell.go(Screen::Wiki(labels), window, cx);
    }));
    let menu = menu.item(item(
        "Files",
        IconName::Paperclip,
        |shell, id, window, cx| {
            let space = id.to_string();
            shell.go(Screen::Wiki(WikiScreen::SpaceFiles { space }), window, cx);
        },
    ));
    let menu = menu.item(item(
        "Tasks",
        IconName::SquareCheck,
        |shell, id, window, cx| {
            let space = id.to_string();
            shell.go(Screen::Wiki(WikiScreen::SpaceTasks { space }), window, cx);
        },
    ));
    let menu = menu.item(item(
        "Templates",
        IconName::LayoutGrid,
        |shell, id, window, cx| {
            shell.go(super::templates::screen(Some(id)), window, cx);
        },
    ));
    let menu = menu.item(item(
        "Manage content",
        IconName::ListChecks,
        |shell, id, window, cx| shell.go(manage(id), window, cx),
    ));
    let menu = menu.item(item("Trash", IconName::Trash, |shell, id, window, cx| {
        shell.go(trash(id), window, cx);
    }));
    let menu = menu.item(item(
        "Space settings",
        IconName::Settings,
        |shell, id, window, cx| shell.go(settings(id), window, cx),
    ));
    let Some(url) = about.url.clone() else {
        return menu;
    };
    let (copied, to) = (url.clone(), shell.clone());
    let copy = PopupMenuItem::new("Copy link").icon(IconName::Link);
    let browse = PopupMenuItem::new("Open in browser").icon(IconName::ExternalLink);
    menu.item(copy.on_click(move |_, window, cx| {
        let copied = copied.clone();
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.copy_text(copied, "Copied the link".into(), cx);
        };
        with_shell(&to, act, window, cx);
    }))
    .item(browse.on_click(move |_, _, cx| cx.open_url(&url)))
}

/// The star and the menu, next to the name of a space.
pub fn buttons(
    space: &Space,
    open: Option<Part>,
    site: &SiteUrl,
    shell: &WeakEntity<Shell>,
    cx: &App,
) -> impl IntoElement + use<> {
    let id = space.id;
    let is_starred = star_of(space, shell, cx);
    let to = shell.clone();
    let star = ui::star(
        "star-open-space".into(),
        "space",
        &space.name,
        is_starred == Some(true),
        cx,
    )
    // Until Jirst knows it, a click could do the opposite.
    .disabled(is_starred.is_none())
    .on_click(move |_, window, cx| {
        let on = is_starred != Some(true);
        with_shell(
            &to,
            move |shell, _, cx| shell.star_wiki_space(id, on, cx),
            window,
            cx,
        );
    });
    let (to, about) = (
        shell.clone(),
        About {
            id,
            open,
            is_starred,
            url: address(site, &space.key),
        },
    );
    let more = Button::new("open-space-menu")
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .accessibility_label(format!("More actions for the space {}", space.name))
        .hint("More actions for this space")
        .dropdown_menu(move |it, _, _| menu(it, &about, &to));
    h_flex().flex_shrink_0().child(star).child(more)
}

/// As someone wants it, also when the copy doesn't have that yet.
pub fn star_of(space: &Space, shell: &WeakEntity<Shell>, cx: &App) -> Option<bool> {
    let shell = shell.upgrade()?;
    match &shell.read(cx).wiki.tree {
        Some(tree) => tree.read(cx).star_of(space),
        None => space.starred,
    }
}

/// Next to the name of the space above its overview.
pub fn above_overview(page: &PageView, cx: &App) -> Option<AnyElement> {
    let space = page.about.as_ref()?.space.as_ref()?;
    page.is_overview().then(|| {
        buttons(space, Some(Part::Overview), page.site(), &page.shell, cx).into_any_element()
    })
}

/// Something that takes the whole screen, with what to do about it.
pub fn message(
    id: &'static str,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    acts: Vec<AnyElement>,
) -> AnyElement {
    let (title, text) = (title.into(), text.into());
    let label = format!("{title}. {text}");
    let header = EmptyHeader::new()
        .title(EmptyTitle::new().child(title))
        .description(EmptyDescription::new().child(text));
    let empty = Empty::new().header(header);
    let empty = match acts.is_empty() {
        true => empty,
        false => empty.content(EmptyContent::new().child(h_flex().gap_2().children(acts))),
    };
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(label)
        .test_support()
        .size_full()
        .child(empty)
        .into_any_element()
}

pub const GONE: (&str, &str) = (
    "This space is gone, or you can't see it",
    "It was deleted, or someone limited who can see it.",
);
pub const COPYING: &str = "Jirst is still copying Confluence.";

/// Why there is no page to show for the overview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    Copying,
    Gone,
    NoOverview,
    Hidden,
    /// Confluence made the space a moment ago.
    Fresh,
    Unread,
}

/// A space whose overview can't be shown.
pub struct SpaceView {
    id: u64,
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    site: SiteUrl,
    space: Option<Space>,
    why: Why,
    is_fresh: bool,
    /// Of the button, whichever it is.
    act: FocusHandle,
}

impl SpaceView {
    pub fn new(id: u64, shell: &Shell, cx: &mut Context<Shell>) -> Entity<SpaceView> {
        let this = cx.weak_entity();
        let copy = shell.wiki.copy.clone();
        let site = shell.session().credentials.site.clone();
        let is_fresh = shell.wiki.fresh.contains(&id);
        cx.new(|cx| {
            let mut view = SpaceView {
                id,
                shell: this,
                copy,
                site,
                space: None,
                why: Why::Copying,
                is_fresh,
                act: cx.focus_handle(),
            };
            view.read(cx);
            view
        })
    }

    pub fn read(&mut self, cx: &mut Context<Self>) {
        let id = self.id;
        let read = |store: &Store| Ok((store.space(id)?, store.is_copied()?));
        cx.notify();
        match self.copy.read(read) {
            Ok(Some((space, is_copied))) => {
                let home = space.as_ref().map(|it| it.home);
                self.why = match home {
                    Some(Some(_)) if self.is_fresh => Why::Fresh,
                    Some(None) => Why::NoOverview,
                    _ if !is_copied => Why::Copying,
                    None => Why::Gone,
                    Some(Some(_)) => Why::Hidden,
                };
                self.space = space;
            }
            Ok(None) if self.copy.is_shut() => self.why = Why::Unread,
            Ok(None) => self.why = Why::Copying,
            Err(_) => self.why = Why::Unread,
        }
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Tree(space) if *space != self.id => {}
            WikiEvent::Tree(_)
            | WikiEvent::Spaces
            // Such as a star that Confluence refused.
            | WikiEvent::Edits
            | WikiEvent::Progress { .. }
            | WikiEvent::Unreadable { .. } => self.read(cx),
            _ => {}
        }
    }
}

impl Render for SpaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let (title, text) = match self.why {
            Why::Copying => ("The overview isn't here yet", COPYING),
            Why::Gone => GONE,
            Why::NoOverview => (
                "This space has no overview",
                "What is in it is in the sidebar. An administrator of the space can choose a page \
                 as its overview, in the space settings.",
            ),
            Why::Fresh => (
                "The overview isn't here yet",
                "Confluence just made this space. Its overview comes in a moment.",
            ),
            Why::Hidden => (
                "You can't see the overview of this space",
                "Someone limited who can see that page. The rest of the space is in the sidebar.",
            ),
            Why::Unread => ("Jirst can't read this space", "It is still in Confluence."),
        };
        // One place for the keyboard, so it stays when the other takes its place.
        let act = match self.why {
            Why::NoOverview | Why::Hidden => {
                let shell = self.shell.clone();
                let open = Button::new("space-act").label("Open blog");
                Some(open.on_click(move |_, window, cx| {
                    let go =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.go(blog(id), window, cx);
                        };
                    with_shell(&shell, go, window, cx);
                }))
            }
            Why::Unread => {
                let again = Button::new("space-act").label("Try again");
                Some(again.on_click(cx.listener(|this, _, window, cx| {
                    this.read(cx);
                    let came = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                        shell.overview_came(cx);
                    };
                    with_shell(&this.shell, came, window, cx);
                })))
            }
            _ => None,
        };
        if act.is_none()
            && self.act.is_focused(window)
            && let Some(shell) = self.shell.upgrade()
        {
            let view = shell.read(cx).view_focus.clone();
            window.defer(cx, move |window, cx| view.focus(window, cx));
        }
        let acts = act.map(|it| it.track_focus(&self.act).into_any_element());
        let top = self.space.as_ref().map(|space| {
            top_row(cx).child(named(space, Part::Overview, &self.site, &self.shell, cx))
        });
        v_flex().size_full().children(top).child(message(
            "no-overview",
            title,
            text,
            acts.into_iter().collect(),
        ))
    }
}

/// The name of a space, its star and its menu, in the same place and look as above a page.
pub fn named(
    space: &Space,
    open: Part,
    site: &SiteUrl,
    shell: &WeakEntity<Shell>,
    cx: &App,
) -> gpui_kit::Div {
    let muted = cx.roles().text_muted;
    let name = match open {
        Part::Overview => div()
            .px_1()
            .child(ui::name("space-name", space.name.clone())),
        Part::Blog => {
            let (id, shell) = (space.id, shell.clone());
            let button = Button::new("blog-space").ghost().small().max_w_full();
            let button = button
                .label(space.name.clone())
                .px_1()
                .text_color(muted)
                .tooltip(ui::if_long(&space.name))
                .accessibility_label(format!("{}, open overview", space.name))
                .on_click(move |_, window, cx| {
                    let go =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.go(overview(id), window, cx);
                        };
                    with_shell(&shell, go, window, cx);
                });
            div().child(button.overflow_hidden())
        }
    };
    h_flex()
        .min_w_0()
        .text_sm()
        .text_color(muted)
        .child(name.min_w_0())
        .child(buttons(space, Some(open), site, shell, cx))
}

/// Tab to a list brings the row of the keyboard into view, because someone can have scrolled away
/// from it. The same news comes when the window is left and comes back, and then nothing moves.
pub fn show_cursor_on_focus<V: 'static>(
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<V>,
    show: fn(&mut V, &mut Context<V>),
) -> [Subscription; 2] {
    let left_window = Rc::new(Cell::new(false));
    let left = left_window.clone();
    [
        cx.on_blur(focus, window, move |_, window, _| {
            left.set(!window.is_window_active());
        }),
        cx.on_focus(focus, window, move |this, window, cx| {
            if !left_window.take() && window.last_input_was_keyboard() {
                show(this, cx);
            }
        }),
    ]
}

/// The row above a screen of a space, as a page has it.
pub fn top_row(cx: &App) -> gpui_kit::Div {
    h_flex()
        .flex_shrink_0()
        .h_10()
        .px_3()
        .gap_1()
        .border_b_1()
        .border_color(cx.roles().line)
}

/// The other parts of the space in the sidebar, and the space of this person.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    if !shell.has_tree_here() {
        return Vec::new();
    }
    let mut all = Vec::new();
    let space = shell.wiki.tree.as_ref().and_then(|it| it.read(cx).space());
    if let Some(id) = space {
        let page = shell.open_page();
        let is_here = |to: Screen| {
            shell
                .screens
                .here
                .as_ref()
                .is_some_and(|it| it.screen == to)
        };
        let on_overview = page.is_some_and(|it| it.read(cx).is_overview());
        if !on_overview && !is_here(overview(id)) {
            all.push(Command {
                name: "Open the overview of this space".into(),
                icon: IconName::BookOpen,
                keys: Some(usual_keys::OVERVIEW),
                run: |shell, window, cx| shell.open_part(overview, window, cx),
            });
        }
        if !is_here(manage(id)) {
            all.push(Command {
                name: "Manage the content of this space".into(),
                icon: IconName::ListChecks,
                keys: None,
                run: |shell, window, cx| shell.open_part(manage, window, cx),
            });
        }
        if !is_here(blog(id)) {
            all.push(Command {
                name: "Open the blog of this space".into(),
                icon: IconName::Newspaper,
                keys: None,
                run: |shell, window, cx| shell.open_part(blog, window, cx),
            });
        }
        if !is_here(trash(id)) {
            all.push(Command {
                name: "Open the trash of this space".into(),
                icon: IconName::Trash,
                keys: None,
                run: |shell, window, cx| shell.open_part(trash, window, cx),
            });
        }
        if !is_here(settings(id)) {
            all.push(Command {
                name: "Open the settings of this space".into(),
                icon: IconName::Settings,
                keys: None,
                run: |shell, window, cx| shell.open_part(settings, window, cx),
            });
        }
    }
    if shell.own_space().is_some() {
        all.push(Command {
            name: "Open your personal space".into(),
            icon: IconName::User,
            keys: None,
            run: |shell, window, cx| {
                if let Some(id) = shell.own_space() {
                    shell.go_and_focus(overview(id), window, cx);
                }
            },
        });
    }
    all
}

impl Shell {
    /// For a key.
    pub(super) fn open_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.wiki.tree.as_ref();
        if tree.is_none_or(|it| it.read(cx).space().is_none()) {
            return self.say("Open a space first".into(), cx);
        }
        self.open_part(overview, window, cx);
    }

    /// Of the space in the sidebar.
    fn open_part(&mut self, to: fn(u64) -> Screen, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.wiki.tree.as_ref();
        if let Some(id) = tree.and_then(|it| it.read(cx).space()) {
            self.go_and_focus(to(id), window, cx);
        }
    }

    /// After the palette the arrow keys are for what it opened.
    pub(super) fn go_and_focus(&mut self, to: Screen, window: &mut Window, cx: &mut Context<Self>) {
        self.go(to, window, cx);
        if let Some(focus) = self
            .wiki_focus(cx)
            .filter(|_| window.last_input_was_keyboard())
        {
            focus.focus(window, cx);
        }
    }

    fn own_space(&self) -> Option<u64> {
        let me = &self.session().account.account_id;
        let all = self.wiki.copy.read(Store::spaces).ok()??;
        all.iter().find(|it| is_own(it, me)).map(|it| it.id)
    }

    /// The overview of a space is a page, so it opens as that when the copy has it. Then there is
    /// only one of it, with one editor and one place for "Back".
    pub(crate) fn settled(&self, mut spot: Spot) -> Spot {
        // A work item can be gone by now, or have its real id.
        let item = spot.item.map(|id| self.id_now(id));
        spot.item = item.filter(|id| self.item_in_jira(*id).is_some());
        if let Screen::Docs { space, content, .. } = &mut spot.screen {
            *content = self.settled_docs(space, content.as_deref());
            return spot;
        }
        let to_content = |id: u64| {
            Screen::Wiki(WikiScreen::Content {
                id: id.to_string(),
                comment: None,
                version: None,
            })
        };
        // A page that was only here when someone was on it, such as at the last start.
        if let Screen::Wiki(WikiScreen::Content { id, .. }) = &spot.screen
            && let Some(id) = id.parse().ok().filter(|id| is_new(*id))
        {
            let now = self.wiki.copy.read(|store| store.content(id));
            return match now.ok().flatten().flatten() {
                Some(it) if it.id != id => Spot {
                    screen: to_content(it.id),
                    ..spot
                },
                _ => spot,
            };
        }
        let Screen::Wiki(WikiScreen::Space { space }) = &spot.screen else {
            return spot;
        };
        let home = space.parse().ok().and_then(|id| {
            let home = self.wiki.copy.read(|store| {
                let home = store.space(id)?.and_then(|it| it.home);
                let home = home.map(|it| store.content(it)).transpose()?;
                Ok(home.flatten().map(|it| it.id))
            });
            home.ok().flatten().flatten()
        });
        match home {
            Some(id) => Spot {
                screen: to_content(id),
                ..spot
            },
            None => spot,
        }
    }

    /// The overview of the open space came, so it takes the place of what said that it wasn't there.
    pub(super) fn overview_came(&mut self, cx: &mut Context<Self>) {
        let is_space = |spot: &Spot| matches!(spot.screen, Screen::Wiki(WikiScreen::Space { .. }));
        let Some(here) = self.screens.here.clone().filter(is_space) else {
            return;
        };
        let to = self.settled(here.clone());
        if to == here {
            return;
        }
        let (shell, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    if shell.screens.here.as_ref() == Some(&here) {
                        let had_keyboard = shell.view_focus.contains_focused(window, cx);
                        shell.screens.here = Some(to);
                        shell.show_screen(window, cx);
                        if let Some(page) = shell.wiki_focus(cx).filter(|_| had_keyboard) {
                            page.focus(window, cx);
                        }
                    }
                })
            });
        });
    }

    pub(crate) fn star_wiki_space(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        if let Some(tree) = &self.wiki.tree {
            tree.update(cx, |tree, cx| tree.star(id, on, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_space_by_its_key() {
        let space = |key: &str, personal| Space {
            id: 1,
            key: key.into(),
            name: "Kim".into(),
            personal,
            archived: false,
            description: String::new(),
            home: None,
            categories: None,
            starred: None,
            operations: None,
        };
        let me = "70121:d1076f6b-9d28-4edc";
        assert!(is_own(&space("~70121d1076f6b9d284edc", true), me));
        assert!(!is_own(&space("~70121d1076f6b9d284edc", false), me));
        assert!(!is_own(&space("~70121d1076f6b9d284ed", true), me));
        assert!(!is_own(&space("~", true), ""));
    }
}
