//! "Create" on the side of Confluence: a page, live doc or blog post starts at once as a draft, a
//! folder and a smart link ask for a name first, and the rest is for the browser.

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Pixels, Point, Render,
    SharedString, Subscription, WeakEntity, Window, actions,
    assets::IconName,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    permalink::{self, SiteLink},
    wiki::{
        Kind, Space, WikiEvent,
        edits::{MakeAs, NotNow, Spot, Why},
    },
};

use super::{
    drafts::untitled,
    edit::NOT_NOW,
    keys::Keys,
    links::{Link, look_of, with_shell},
    side::Side,
    space::address,
};
use crate::{
    edit::link::{self, NO_ADDRESS, is_address},
    palette::Command,
    shell::Shell,
    shortcuts::{self, Group, Place, Shortcut},
    theme::ActiveRoles,
    ui::{Hint, problem, wrong},
};

actions!(wiki_create, [CreatePage, CreateLiveDoc, CreateBlogPost]);

const KEY: &str = "Create a page";
const LIVE_KEY: &str = "Create a live doc";
const BLOG_KEY: &str = "Create a blog post";

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Create in Confluence",
        shortcuts: &[
            Shortcut {
                name: KEY,
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["c"],
                action: || Box::new(CreatePage),
            },
            Shortcut {
                name: LIVE_KEY,
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["ctrl-shift-d"],
                action: || Box::new(CreateLiveDoc),
            },
            Shortcut {
                name: BLOG_KEY,
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["secondary-alt-shift-b"],
                action: || Box::new(CreateBlogPost),
            },
        ],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &CreatePage, window, cx| {
            shell.create_content(What::Page, None, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &CreateLiveDoc, window, cx| {
            shell.create_content(What::LiveDoc, None, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &CreateBlogPost, window, cx| {
            shell.create_content(What::BlogPost, None, window, cx);
        }))
    },
};

/// Longer than Confluence takes.
const LONGEST: usize = 255;
const IMPORT: &str = "Import files…";

/// Where something new goes.
#[derive(Clone)]
pub struct Below {
    pub space: Space,
    /// Below the overview without one, and that is where the name of a blog post stays too.
    pub parent: Option<(u64, SharedString)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Page,
    LiveDoc,
    BlogPost,
    Folder,
    Link,
    /// Only the browser makes these.
    Whiteboard,
    Database,
    Slides,
}

impl What {
    const ALL: [What; 8] = [
        What::Page,
        What::LiveDoc,
        What::BlogPost,
        What::Folder,
        What::Link,
        What::Whiteboard,
        What::Database,
        What::Slides,
    ];

    fn kind(self) -> Kind {
        match self {
            What::Page | What::LiveDoc => Kind::Page,
            What::BlogPost => Kind::Blog,
            What::Folder => Kind::Folder,
            What::Link => Kind::Link,
            What::Whiteboard => Kind::Whiteboard,
            What::Database => Kind::Database,
            What::Slides => Kind::Slides,
        }
    }

    fn look(self) -> (IconName, &'static str) {
        look_of(self.kind(), self == What::LiveDoc)
    }

    /// `None` for what isn't a draft first.
    fn make(self) -> Option<MakeAs> {
        match self {
            What::Page => Some(MakeAs::Page),
            What::LiveDoc => Some(MakeAs::LiveDoc),
            What::BlogPost => Some(MakeAs::BlogPost),
            _ => None,
        }
    }

    fn in_browser(self) -> bool {
        matches!(self, What::Whiteboard | What::Database | What::Slides)
    }

    fn label(self) -> SharedString {
        let name = self.look().1;
        match self.in_browser() {
            true => format!("{name} in browser").into(),
            false => name.into(),
        }
    }
}

/// The lines of a menu that makes something below this. The menu of a row has no blog post, because
/// that isn't in the tree.
fn menu(menu: PopupMenu, below: &Below, has_all: bool, shell: &WeakEntity<Shell>) -> PopupMenu {
    let place = match &below.parent {
        Some((_, title)) => format!("Below {title}"),
        None => format!("In {}", below.space.name),
    };
    let menu = menu.min_w(px(200.)).max_w(px(320.)).label(place);
    let all = What::ALL.into_iter();
    let all = all.filter(|it| has_all || !it.in_browser() && *it != What::BlogPost);
    let all = all.filter(|it| below.space.may_make(it.kind()));
    let mut had_browser = false;
    let menu = all.fold(menu, |menu, what| {
        let menu = match what.in_browser() && !std::mem::replace(&mut had_browser, true) {
            true => menu.separator(),
            false => menu,
        };
        let (shell, below) = (shell.clone(), below.clone());
        let item = PopupMenuItem::new(what.label()).icon(what.look().0);
        let item = match what == What::Page && has_all {
            true => item.action(Box::new(CreatePage)),
            false => item,
        };
        menu.item(item.on_click(move |_, window, cx| {
            let below = below.clone();
            with_shell(
                &shell,
                move |shell, window, cx| shell.create_content(what, Some(below), window, cx),
                window,
                cx,
            );
        }))
    });
    let menu = match below.space.may_make(Kind::Page) {
        true => {
            let (shell, below) = (shell.clone(), below.clone());
            let item = PopupMenuItem::new(IMPORT).icon(IconName::Upload);
            menu.separator().item(item.on_click(move |_, window, cx| {
                let below = below.clone();
                with_shell(
                    &shell,
                    move |shell, window, cx| shell.choose_import(Some(below), window, cx),
                    window,
                    cx,
                );
            }))
        }
        false => menu,
    };
    if !has_all {
        return menu;
    }
    let shell = shell.clone();
    let space = PopupMenuItem::new("Space…").icon(IconName::LayoutGrid);
    menu.separator().item(space.on_click(move |_, window, cx| {
        with_shell(&shell, Shell::create_space, window, cx);
    }))
}

/// A plus that opens that menu. For the head of the tree.
pub fn plus(id: &'static str, below: Below, shell: WeakEntity<Shell>) -> impl IntoElement {
    Button::new(id)
        .ghost()
        .small()
        .icon(IconName::Plus)
        .accessibility_label(format!("Create in {}", below.space.name))
        .hint("Create")
        .dropdown_menu(move |it, _, _| menu(it, &below, false, &shell))
}

impl Shell {
    /// Where something new goes when nobody said: below the open page, or in the open space.
    pub(super) fn below_here(&self, cx: &App) -> Option<Below> {
        let space = self.wiki.tree.as_ref();
        let space = space.and_then(|it| it.read(cx).open_space().cloned());
        let page = self.open_page();
        let about = page.as_ref().and_then(|it| it.read(cx).about.as_ref());
        let Some(about) = about else {
            return Some(Below {
                space: space?,
                parent: None,
            });
        };
        let space = about.space.clone().or(space)?;
        let content = &about.content;
        let page = page.as_ref().map(|it| it.read(cx));
        let first = page.and_then(|it| it.first);
        let editor = page.and_then(|it| it.editor.as_ref());
        let title = editor.map_or(content.title.trim(), |it| it.read(cx).title_now(cx));
        let parent = match first {
            // Beside a draft without a title. That one would never go away with something below it.
            Some(first) if title.is_empty() => first.spot.parent.and_then(|id| {
                let parent = self.wiki.copy.read(|store| store.content(id));
                parent.ok().flatten().flatten()
            }),
            _ => Some(content.clone()),
        };
        let parent = parent.filter(|it| it.may_make_below() && space.home != Some(it.id));
        Some(Below {
            parent: parent.map(|it| match it.id == content.id {
                true => (it.id, untitled(title)),
                false => (it.id, untitled(&it.title)),
            }),
            space,
        })
    }

    /// The button at the right above every screen, where Jira has its own.
    pub(super) fn create_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let below = self.below_here(cx)?;
        let may = |kind| below.space.may_make(kind);
        if !may(Kind::Page) && !may(Kind::Blog) {
            return None;
        }
        let shell = cx.weak_entity();
        let button = Button::new("create-content")
            .primary()
            .small()
            .icon(IconName::Plus)
            .label("Create")
            .hint("Create a page or something else")
            .dropdown_menu(move |it, _, _| menu(it, &below, true, &shell));
        Some(button.into_any_element())
    }

    pub(super) fn open_create_menu(
        &mut self,
        below: Below,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        let lines = PopupMenu::build(window, cx, move |it, _, _| {
            let it = it.accessibility_label("Create");
            menu(it, &below, false, &shell)
        });
        self.open_menu_at(at, lines, window, cx);
    }

    /// Makes something new, or says why not.
    pub(super) fn create_content(
        &mut self,
        what: What,
        below: Option<Below>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(below) = below.or_else(|| self.below_here(cx)) else {
            let why = "Open a space first. Jirst may still be copying Confluence.";
            return self.say(why.into(), cx);
        };
        let (_, name) = what.look();
        if !below.space.may_make(what.kind()) {
            let space = &below.space.name;
            let why = match below.space.archived {
                true => format!("The space {space} is archived, so nothing can be made in it"),
                false => format!("You can't make a {} in {space}", name.to_lowercase()),
            };
            return self.say(why, cx);
        }
        if what.in_browser() {
            let site = &self.session().credentials.site;
            let Some(url) = address(site, &below.space.key) else {
                return;
            };
            cx.open_url(&url);
            let text = format!("In the browser, choose Create and then {name}");
            return self.say(text, cx);
        }
        match what.make() {
            Some(make) => {
                let spot = Spot {
                    make,
                    space: below.space.id,
                    parent: below.parent.map(|it| it.0),
                };
                self.start_draft(spot, String::new(), None, cx);
            }
            None => NewOther::open(what, below, window, cx),
        }
    }

    /// Opens an editor on something new that is only here. `template`: the id of the one to start
    /// from.
    pub(super) fn start_draft(
        &mut self,
        spot: Spot,
        title: String,
        template: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let link = title.clone();
        let writing = self.wiki.copy.write(
            move |store| store.start_draft(&spot, &title, Utc::now()),
            cx,
        );
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let done = writing.await;
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |shell, cx| match done {
                    Some(Ok(Ok(id))) => {
                        // In the tree before it opens, or that would look for it.
                        // The title of a button isn't that of a red link.
                        if !link.is_empty() && template.is_none() {
                            shell.wiki.started.insert(id, link);
                        }
                        shell.on_wiki(WikiEvent::Tree(spot.space), cx);
                        shell.wiki.templates.starts = template.map(|it| (id, it));
                        shell.edit_content(id, window, cx);
                    }
                    Some(Ok(Err(why))) => shell.say(why.to_string(), cx),
                    _ => shell.say(NOT_NOW.into(), cx),
                })
            });
        })
        .detach();
    }

    /// For a link to a page that doesn't exist, by its title: offers to make it. `false` when the
    /// link is about something else, or nobody can tell.
    pub(super) fn offers_missing_page(
        &mut self,
        link: &Link,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let site = &self.session().credentials.site;
        let SiteLink::ByTitle {
            space: key,
            title,
            posted: None,
            ..
        } = permalink::read(link.address(), site)
        else {
            return false;
        };
        let found = self.wiki.copy.read(|store| {
            let spaces = store.spaces()?;
            let mut spaces = spaces.into_iter();
            let space = spaces.find(|it| it.key.eq_ignore_ascii_case(&key));
            // Until everything is here, the page can still come.
            let is_copied = store.is_copied()?;
            let Some(space) = space.filter(|_| is_copied) else {
                return Ok(None);
            };
            // Someone can have started it before.
            let started = store.started(space.id, &title)?;
            Ok(Some((space, started)))
        });
        let Ok(Some(Some((space, started)))) = found else {
            return false;
        };
        if let Some(id) = started {
            self.edit_content(id, window, cx);
            return true;
        }
        if !space.may_make(Kind::Page) {
            return false;
        }
        let (shell, url) = (cx.weak_entity(), link.address().to_string());
        let text = format!(
            "There is no page with this title in {}: {title}",
            space.name
        );
        let spot = Spot {
            make: MakeAs::Page,
            space: space.id,
            parent: None,
        };
        let focus = cx.focus_handle();
        let has_focus = focus.clone();
        window.defer(cx, move |window, cx| has_focus.focus(window, cx));
        window.open_dialog(cx, move |dialog, _, cx| {
            let (create, title) = (shell.clone(), title.clone());
            let url = url.clone();
            let buttons = h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("missing-in-browser")
                        .label("Open in browser")
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cx.open_url(&url);
                        }),
                )
                .child(
                    Button::new("create-missing")
                        .primary()
                        .label("Create page")
                        // So Enter makes it.
                        .track_focus(&focus)
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let title = title.clone();
                            let act =
                                move |shell: &mut Shell,
                                      _: &mut Window,
                                      cx: &mut Context<Shell>| {
                                    shell.start_draft(spot, title, None, cx);
                                };
                            with_shell(&create, act, window, cx);
                        }),
                );
            dialog
                .bg(cx.roles().menu)
                .title("This page doesn't exist yet")
                .w(px(440.))
                .entrance(DialogEntrance::None)
                .child(
                    v_flex()
                        .gap_4()
                        .child(div().text_sm().child(text.clone()))
                        .child(buttons),
                )
        });
        true
    }
}

/// The dialog for a new folder or smart link.
struct NewOther {
    shell: WeakEntity<Shell>,
    what: What,
    below: Below,
    url: Option<Entity<InputState>>,
    title: Entity<InputState>,
    /// Whether it is about the address, and what is wrong with it.
    problem: Option<(bool, SharedString)>,
    is_busy: bool,
    _typing: Vec<Subscription>,
}

impl NewOther {
    fn open(what: What, below: Below, window: &mut Window, cx: &mut Context<Shell>) {
        let shell = cx.weak_entity();
        let form = cx.new(|cx: &mut Context<NewOther>| {
            let url = (what == What::Link).then(|| {
                cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com"))
            });
            let title = cx.new(|cx| InputState::new(window, cx));
            let fields = [url.as_ref(), Some(&title)].into_iter().flatten();
            let typing = fields.map(|it| {
                cx.subscribe_in(
                    it,
                    window,
                    |this: &mut Self, _, event, window, cx| match event {
                        InputEvent::Change if this.problem.take().is_some() => cx.notify(),
                        InputEvent::PressEnter { .. } => this.make(window, cx),
                        _ => {}
                    },
                )
            });
            let typing = typing.collect();
            NewOther {
                shell,
                what,
                below,
                url,
                title,
                problem: None,
                is_busy: false,
                _typing: typing,
            }
        });
        let first = {
            let form = form.read(cx);
            form.url.clone().unwrap_or(form.title.clone())
        };
        let title = match what {
            What::Link => "Create smart link",
            _ => "Create folder",
        };
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title(title)
                .entrance(DialogEntrance::None)
                // A click next to it would throw away what someone typed.
                .overlay_closable(false)
                .on_ok(|_, _, _| false)
                .w(px(440.))
                .child(form.clone())
        });
        window.defer(cx, move |window, cx| {
            first.focus_handle(cx).focus(window, cx)
        });
    }

    fn fail(
        &mut self,
        in_address: bool,
        why: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.problem = Some((in_address, why.into()));
        let field = self.url.as_ref().filter(|_| in_address);
        let field = field.unwrap_or(&self.title);
        field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let title = self.title.read(cx).value().trim().to_string();
        let url = self
            .url
            .as_ref()
            .map(|it| link::address(&it.read(cx).value()));
        if url.as_ref().is_some_and(|it| !is_address(it)) {
            return self.fail(true, NO_ADDRESS, window, cx);
        }
        if title.is_empty() {
            return self.fail(false, "Give it a name first", window, cx);
        }
        if title.chars().count() > LONGEST {
            return self.fail(false, "A name has at most 255 characters", window, cx);
        }
        self.is_busy = true;
        let (space, kind) = (self.below.space.id, self.what.kind());
        let parent = self.below.parent.as_ref().map(|it| it.0);
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let copy = shell.read(cx).wiki.copy.clone();
        let making = copy.write(
            move |store| {
                let is_taken = store.title_taken((kind, space), &title, 0)?.is_some();
                if kind == Kind::Folder && is_taken {
                    return Ok(Err((false, Why::FolderTaken.to_string())));
                }
                let now = Utc::now();
                let made = match url {
                    Some(url) => store.make_link(space, parent, &title, &url, now)?,
                    None => store.make_folder(space, parent, &title, now)?,
                };
                Ok(made.map_err(|why| (why == NotNow::NotALink, why.to_string())))
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let done = making.await;
            // Also when someone closed the dialog by then.
            if let Some(Ok(Ok(id))) = &done {
                let id = *id;
                shell.update(cx, |shell, cx| shell.is_started(id, space, cx));
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match done {
                    Some(Ok(Ok(_))) => window.close_dialog(cx),
                    Some(Ok(Err((in_address, why)))) => this.fail(in_address, why, window, cx),
                    _ => this.fail(false, NOT_NOW, window, cx),
                }
            });
        })
        .detach();
    }
}

impl Render for NewOther {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let field = |name: &'static str, id: &'static str, input: &Entity<InputState>, at| {
            let why = self.problem.as_ref().filter(|it| it.0 == at);
            let why = why.map(|it| it.1.clone());
            let said = match &why {
                Some(why) => format!("{name}, {why}"),
                None => name.into(),
            };
            let is_focused = input.focus_handle(cx).is_focused(window);
            let input = Input::new(input).id(id).aria_label(said);
            let input = match why.is_some() {
                true => wrong(input, is_focused, cx).into_any_element(),
                false => input.into_any_element(),
            };
            let label = div().text_sm().font_weight(FontWeight::SEMIBOLD);
            v_flex()
                .gap_1()
                .child(label.child(name))
                .child(input)
                // Room for it, so nothing moves.
                .child(div().min_h_5().children(why.map(|it| problem(it, cx))))
        };
        let url = self.url.as_ref();
        let url = url.map(|it| field("Address", "new-address", it, true));
        let title = field("Name", "new-name", &self.title, false);
        let place = match &self.below.parent {
            Some((_, title)) => format!("It goes below {title}, in {}.", self.below.space.name),
            None => format!("It goes below the overview of {}.", self.below.space.name),
        };
        let cancel = Button::new("cancel-new").ghost().label("Cancel");
        let make = Button::new("make-new").primary().label("Create");
        v_flex()
            .gap_2()
            .children(url)
            .child(title)
            .child(div().text_sm().text_color(muted).child(place))
            .child(
                h_flex()
                    .pt_2()
                    .justify_end()
                    .gap_2()
                    .child(cancel.on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(make.on_click(cx.listener(|this, _, window, cx| this.make(window, cx)))),
            )
    }
}

impl Shell {
    /// A new folder or smart link is in the copy.
    fn is_started(&mut self, id: u64, space: u64, cx: &mut Context<Self>) {
        self.on_wiki(WikiEvent::Tree(space), cx);
        self.send_wiki_edits(cx);
        if let Some(tree) = &self.wiki.tree {
            tree.update(cx, |tree, cx| tree.show_soon(id, cx));
        }
    }
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    if !shell.has_tree_here() {
        return Vec::new();
    }
    let space = Command {
        name: "Create space".into(),
        icon: IconName::LayoutGrid,
        keys: None,
        run: Shell::create_space,
    };
    let Some(below) = shell.below_here(cx) else {
        return vec![space];
    };
    type Run = fn(&mut Shell, &mut Window, &mut Context<Shell>);
    let run = |what: What| -> Run {
        match what {
            What::Page => |shell, window, cx| shell.create_content(What::Page, None, window, cx),
            What::LiveDoc => {
                |shell, window, cx| shell.create_content(What::LiveDoc, None, window, cx)
            }
            What::BlogPost => {
                |shell, window, cx| shell.create_content(What::BlogPost, None, window, cx)
            }
            What::Folder => {
                |shell, window, cx| shell.create_content(What::Folder, None, window, cx)
            }
            What::Link => |shell, window, cx| shell.create_content(What::Link, None, window, cx),
            What::Whiteboard => {
                |shell, window, cx| shell.create_content(What::Whiteboard, None, window, cx)
            }
            What::Database => {
                |shell, window, cx| shell.create_content(What::Database, None, window, cx)
            }
            What::Slides => {
                |shell, window, cx| shell.create_content(What::Slides, None, window, cx)
            }
        }
    };
    let all = What::ALL.into_iter();
    let all = all.filter(|it| below.space.may_make(it.kind()));
    let all = all.map(|what| Command {
        name: format!("Create {}", what.label().to_lowercase()).into(),
        icon: what.look().0,
        keys: match what {
            What::Page => shortcuts::keys_named(KEY, true),
            What::LiveDoc => shortcuts::keys_named(LIVE_KEY, true),
            What::BlogPost => shortcuts::keys_named(BLOG_KEY, true),
            _ => None,
        },
        run: run(what),
    });
    let import = below.space.may_make(Kind::Page).then(|| Command {
        name: IMPORT.trim_end_matches('…').into(),
        icon: IconName::Upload,
        keys: None,
        run: |shell, window, cx| shell.choose_import(None, window, cx),
    });
    all.chain([space]).chain(import).collect()
}
