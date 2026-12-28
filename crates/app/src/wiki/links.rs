//! Where a link goes: to content or a work item in this window, or to the browser.

use gpui_kit::{
    App, Context, Modifiers, Pixels, Point, SharedString, WeakEntity, Window, actions,
    assets::IconName,
    base::TestSupportExt,
    component::{
        WindowExt,
        button::ButtonVariant,
        dialog::DialogEntrance,
        menu::{PopupMenu, PopupMenuItem},
    },
    div,
    prelude::*,
};
use jirst_core::{
    permalink::{self, SiteLink},
    search::{self, Part, Typed},
    site::SiteUrl,
    store::StoreError,
    wiki::{Kind, Space, Store, databases::entry_in},
};
use url::Url;

use super::{
    keys::Keys,
    page::{Goal, Where},
    side::Side,
    space,
};
use crate::{
    all_work::Search,
    edit::ask,
    panel::rich_text::{Beside, Open, address},
    shell::Shell,
    shortcuts::{Group, Place, Shortcut},
    theme::ActiveRoles,
    window_tabs::{Away, InTab},
};

actions!(jirst, [OpenAtSide, OpenInTab, LinkMenu]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Links in a page",
        shortcuts: &[
            Shortcut {
                name: "Open the link in the side panel",
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["alt-enter"],
                action: || Box::new(OpenAtSide),
            },
            Shortcut {
                name: "Open the link in a tab",
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["secondary-enter"],
                action: || Box::new(OpenInTab),
            },
            Shortcut {
                name: "More actions for the link",
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["shift-f10"],
                action: || Box::new(LinkMenu),
            },
        ],
    },
    // The link that has the keyboard does it.
    act: |root, _| root,
};

/// How someone opens a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// In the place of the page that it is on.
    Here,
    Side,
    /// It waits until what is in the side panel closes.
    Behind,
    /// In a tab of the window.
    Tab(InTab),
}

impl How {
    /// With these keys pressed. The same as for a link in a text.
    pub fn of(keys: Modifiers, cx: &App) -> How {
        match InTab::of(keys, cx) {
            _ if keys.alt => How::Side,
            Some(how) => How::Tab(how),
            None => How::Here,
        }
    }

    /// For a link in a text. `None` for a plain press.
    pub fn beside(self) -> Option<Beside> {
        match self {
            How::Here => None,
            How::Side => Some(Beside::Side),
            How::Behind => Some(Beside::Behind),
            How::Tab(how) => Some(Beside::Tab(how)),
        }
    }
}

/// An address that someone pressed.
#[derive(Clone)]
pub struct Link {
    url: SharedString,
    /// Its words look like the address of somewhere else.
    is_false: bool,
    /// The page that it is on.
    from: Where,
}

impl Link {
    pub fn new(url: SharedString, is_false: bool) -> Link {
        Link {
            url,
            is_false,
            from: Where::Main,
        }
    }

    pub fn address(&self) -> &str {
        &self.url
    }

    pub fn from(self, from: Where) -> Link {
        Link { from, ..self }
    }

    pub fn of(open: &Open, from: Where) -> Option<Link> {
        let link = match open {
            Open::Link(url) => Link::new(url.clone(), false),
            Open::FalseLink(url) => Link::new(url.clone(), true),
            _ => return None,
        };
        Some(Link { from, ..link })
    }
}

/// Has the main window do something after what draws now is done.
pub fn with_shell(
    shell: &WeakEntity<Shell>,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let shell = shell.clone();
    window.defer(cx, move |window, cx| {
        let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
    });
}

/// What an address in the site goes to, as far as Jirst can show that.
enum Goes {
    Content(u64, Option<Goal>),
    Item(String, Option<Part>),
    /// A search in Jira.
    Search(String),
    /// A space without an overview, or a blog.
    Screen(crate::screens::Screen),
}

/// The search behind an address such as `/issues/?jql=project = AB`.
fn search_in(url: &str, site: &SiteUrl) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let is_search = matches!(url.path(), "/issues" | "/issues/");
    if url.host_str() != Some(site.host()) || !is_search {
        return None;
    }
    let mut pairs = url.query_pairs();
    // Without one it is a filter, or the list of whoever opens it.
    let jql = pairs.find(|it| it.0 == "jql")?.1.into_owned();
    (!jql.trim().is_empty()).then_some(jql)
}

impl Shell {
    fn goes(&self, url: &str) -> Option<Goes> {
        let site = &self.session().credentials.site;
        let goal = |anchor: Option<String>, comment: Option<u64>| {
            let comment = comment.map(Goal::Comment);
            comment.or(anchor.map(Goal::Heading))
        };
        let (id, goal) = match permalink::read(url, site) {
            _ if let Some(jql) = search_in(url, site) => return Some(Goes::Search(jql)),
            SiteLink::Item(_) => match search::read(url, site) {
                Typed::Key(key, part) => return Some(Goes::Item(key, part)),
                _ => return None,
            },
            SiteLink::Content {
                id,
                anchor,
                comment,
                version,
                ..
            } => {
                let entry = entry_in(url).map(Goal::Entry);
                let part = version.map(Goal::Version).or(goal(anchor, comment));
                (id, part.or(entry))
            }
            SiteLink::ByTitle {
                space,
                title,
                posted,
                anchor,
                comment,
            } => {
                let id = self.in_space(&space, |store, space| {
                    store.find_title(space.id, &title, posted)
                })?;
                (id, goal(anchor, comment))
            }
            // Its overview is a page.
            SiteLink::WikiSpace {
                key,
                anchor,
                comment,
            } => {
                let found = |_: &_, space: &Space| Ok(Some((space.id, space.home)));
                match self.in_space(&key, found)? {
                    (_, Some(home)) => (home, goal(anchor, comment)),
                    (id, None) => return self.goes_to(space::overview(id)),
                }
            }
            SiteLink::WikiBlog { key } => {
                let id = self.in_space(&key, |_, space| Ok(Some(space.id)))?;
                return self.goes_to(space::blog(id));
            }
            SiteLink::Person(id) => return self.goes_to(super::profile::screen(&id)),
            _ => return None,
        };
        self.has_confluence().then_some(Goes::Content(id, goal))
    }

    fn goes_to(&self, screen: crate::screens::Screen) -> Option<Goes> {
        self.has_confluence().then_some(Goes::Screen(screen))
    }

    /// Looks for something in the space with this key.
    fn in_space<T>(
        &self,
        key: &str,
        find: impl FnOnce(&Store, &Space) -> Result<Option<T>, StoreError>,
    ) -> Option<T> {
        let found = self.wiki.copy.read(|store| {
            let spaces = store.spaces()?;
            let space = spaces.iter().find(|it| it.key.eq_ignore_ascii_case(key));
            space.map_or(Ok(None), |space| find(store, space))
        });
        // Without an answer the browser knows.
        found.ok().flatten().flatten()
    }

    pub(crate) fn follow_link(
        &mut self,
        link: &Link,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wiki.going = None;
        if self.presenting.is_some() {
            // What opens here would be behind the presentation.
            return match self.goes(&link.url) {
                Some(Goes::Content(id, goal)) if self.go_in_presented(id, goal.as_ref(), cx) => {}
                _ => self.browse(link, window, cx),
            };
        }
        match self.goes(&link.url) {
            Some(Goes::Content(id, goal)) => {
                self.open_content(id, goal, how, link.from, window, cx);
            }
            Some(Goes::Item(key, part)) => self.follow_key(key, part, link, how, window, cx),
            // All work has no place at the side, so then this page stays and the browser has it.
            Some(Goes::Search(_)) if matches!(how, How::Side | How::Behind) => {
                self.browse(link, window, cx);
            }
            Some(Goes::Search(jql)) => self.go_how(how, window, cx, |shell, window, cx| {
                shell.search_for(Search { jql, base: None }, window, cx);
            }),
            // Only content goes beside the main screen.
            Some(Goes::Screen(screen)) => self.go_how(how, window, cx, |shell, window, cx| {
                shell.go(screen, window, cx);
            }),
            None if self.offers_missing_page(link, window, cx) => {}
            None => self.browse(link, window, cx),
        }
    }

    /// Opens something that has no place at the side. It can only be in a tab.
    pub(super) fn go_how(
        &mut self,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    ) {
        match how {
            How::Tab(how) => self.in_tab(how, window, cx, open),
            _ => open(self, window, cx),
        }
    }

    /// Opens content on the main screen, in the side panel or in a tab. Whoever follows a link starts at the
    /// top, or at `goal`.
    pub(crate) fn open_content(
        &mut self,
        id: u64,
        goal: Option<Goal>,
        how: How,
        from: Where,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = super::screens::WikiScreen::Content {
            id: id.to_string(),
            comment: None,
            version: None,
        };
        let screen = crate::screens::Screen::Wiki(screen);
        let in_tab = match how {
            How::Tab(how) => Some(how),
            // Such as a row of the tree in Jira, which says nothing about the keys.
            How::Here => self.asks_for_tab(),
            _ => None,
        };
        if let Some(how) = in_tab {
            let to = Away::at(self.spot_of(screen).0).with_goal(goal);
            return self.open_tab(to, how, window, cx);
        }
        let how = if self.has_side() { how } else { How::Here };
        match (how, from) {
            (How::Here | How::Tab(_), Where::Main) => {
                self.go(screen, window, cx);
                if let Some(page) = self.open_page().filter(|it| it.read(cx).id == id) {
                    page.update(cx, |page, cx| page.start_at(goal, cx));
                    // Such as after the palette: the arrow keys scroll.
                    if window.last_input_was_keyboard() {
                        page.read(cx).focus(cx).focus(window, cx);
                    }
                }
            }
            (How::Here | How::Tab(_), Where::Side) => self.go_in_side(id, goal, window, cx),
            (How::Side, _) => self.open_at_side(id, goal, window, cx),
            (How::Behind, _) => self.put_behind(id, goal, window, cx),
        }
    }

    fn follow_key(
        &mut self,
        key: String,
        part: Option<Part>,
        link: &Link,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = {
            let store = self.copy.store.borrow();
            let item = store.as_ref().and_then(|it| it.work_item(&key).ok()?);
            item.map(|it| it.id)
        };
        if let Some(item) = item {
            return self.item_beside(item, part, how, window, cx);
        }
        // It can be the key it had before it moved to another space.
        let Some(questions) = self.editing.questions.clone() else {
            return self.browse(link, window, cx);
        };
        let link = link.clone();
        let asking = ask(Some(questions), move |it| it.find_key(&key), cx);
        self.wiki.going = Some(cx.spawn_in(window, async move |this, cx| {
            let found = asking.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                match found.filter(|id| this.item(*id).is_some()) {
                    Some(item) => this.item_beside(item, part, how, window, cx),
                    None => this.browse(&link, window, cx),
                }
            });
        }));
    }

    /// Opens a link in the browser. When its words say something else, it asks first.
    pub(crate) fn browse(&mut self, link: &Link, window: &mut Window, cx: &mut Context<Self>) {
        let url = link.url.clone();
        if !link.is_false {
            return cx.open_url(&url);
        }
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let url = url.clone();
            let shown = match url.starts_with("http") {
                true => address(&url),
                false => url.clone(),
            };
            let shown = div()
                .id("real-address")
                .p_2()
                .rounded_md()
                .bg(cx.roles().sunken)
                .text_sm()
                .child(shown.clone())
                .role(gpui_kit::Role::Label)
                .aria_label(shown)
                .test_support();
            dialog
                .bg(cx.roles().menu)
                .title("This link goes somewhere else")
                .entrance(DialogEntrance::None)
                .description("Its words look like another address. It really goes to:")
                .child(shown)
                .ok_text("Open in browser")
                .ok_variant(ButtonVariant::Primary)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    cx.open_url(&url);
                    true
                })
        });
    }

    /// Does what someone asked of a link with a key or the right button.
    pub(crate) fn link_beside(
        &mut self,
        link: Link,
        beside: Beside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.presenting.is_some() && matches!(beside, Beside::Menu(_)) {
            // Nobody would see it. A macro that was drawn on the page first still asks for it.
            return;
        }
        match beside {
            Beside::Side => self.follow_link(&link, How::Side, window, cx),
            Beside::Behind => self.follow_link(&link, How::Behind, window, cx),
            Beside::Tab(how) => self.follow_link(&link, How::Tab(how), window, cx),
            Beside::Menu(at) => self.link_menu(link, at, window, cx),
        }
    }

    fn link_menu(
        &mut self,
        link: Link,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        type Act = fn(&mut Shell, &Link, &mut Window, &mut Context<Shell>);
        let here: [(&str, IconName, Act); 4] = [
            ("Open", IconName::ArrowRight, |shell, link, window, cx| {
                shell.follow_link(link, How::Here, window, cx);
            }),
            (
                "Open in a tab",
                IconName::AppWindow,
                |shell, link, window, cx| {
                    shell.follow_link(link, How::Tab(InTab::Behind), window, cx);
                },
            ),
            (
                "Open in side panel",
                IconName::PanelRight,
                |shell, link, window, cx| shell.follow_link(link, How::Side, window, cx),
            ),
            (
                "Open behind side panel",
                IconName::CopyPlus,
                |shell, link, window, cx| shell.follow_link(link, How::Behind, window, cx),
            ),
        ];
        let anywhere: [(&str, IconName, Act); 2] = [
            (
                "Open in browser",
                IconName::ExternalLink,
                |shell, link, window, cx| shell.browse(link, window, cx),
            ),
            ("Copy link", IconName::Link, |shell, link, _, cx| {
                shell.copy_text(link.url.to_string(), "Copied the link".into(), cx);
            }),
        ];
        // A search has no place at the side.
        let count = match self.goes(&link.url) {
            None => 0,
            Some(Goes::Search(_)) => 2,
            Some(Goes::Content(..)) if self.open_docs().is_some() => 2,
            Some(_) => here.len(),
        };
        let all: Vec<_> = here.into_iter().take(count).chain(anywhere).collect();
        let shell = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let menu = menu.accessibility_label("Link");
            all.into_iter().fold(menu, |menu, (name, icon, act)| {
                let (shell, link) = (shell.clone(), link.clone());
                let line = PopupMenuItem::new(name).icon(icon);
                menu.item(line.on_click(move |_, window, cx| {
                    let link = link.clone();
                    // The menu gives the keyboard back first.
                    let act =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            act(shell, &link, window, cx);
                        };
                    with_shell(&shell, act, window, cx);
                }))
            })
        });
        self.open_menu_at(at, menu, window, cx);
    }
}

/// The icon and the name of a kind of content.
pub fn look_of(kind: Kind, is_live: bool) -> (IconName, &'static str) {
    match kind {
        Kind::Page if is_live => (IconName::Zap, "Live doc"),
        Kind::Page => (IconName::FileText, "Page"),
        Kind::Blog => (IconName::Newspaper, "Blog post"),
        Kind::Folder => (IconName::Folder, "Folder"),
        Kind::Whiteboard => (IconName::Shapes, "Whiteboard"),
        Kind::Database => (IconName::Database, "Database"),
        Kind::Link => (IconName::Link, "Smart link"),
        Kind::Slides => (IconName::Presentation, "Slides"),
    }
}
