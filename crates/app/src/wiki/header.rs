//! What is around the text of a page: where it is, its title, who changed it, its labels, and why
//! there is nothing to read.

use chrono::Utc;
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        skeleton::Skeleton,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    wiki::{Asked, Kind, Life, PageStatus, WikiCommand},
};

use super::{
    actions::run_on_page,
    links::{How, Link, LinkMenu, OpenAtSide, OpenInTab, look_of},
    page::{PageView, Trouble, Where, has_text},
    profile::{Tab, named},
    rows::{EDGE, row},
    screens::WikiScreen,
    space,
    tree::letters,
};
use crate::{
    panel::{date_text, rich_text::Beside, time_text, when},
    screens::Screen,
    shell::{Shell, ShellEvent, thousands},
    theme::{ActiveRoles, chosen_line},
    ui::{self, LONG_NAME, person},
    window_tabs::InTab,
};

/// More of what is below a folder isn't listed here. The content tree has all of it.
pub const MOST_BELOW: usize = 200;

/// A small one with words.
pub fn button(id: impl Into<ElementId>, label: &'static str, _: &Context<PageView>) -> Button {
    Button::new(id).small().label(label)
}

/// The space and the parents. In a narrow place the ones in the middle are in a menu.
pub fn crumbs(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> AnyElement {
    let Some(about) = &page.about else {
        return div().into_any_element();
    };
    let muted = cx.roles().text_muted;
    let home = about.space.as_ref().map(|space| {
        let to = match space.home {
            Some(home) if home != page.id => Some(home),
            _ => None,
        };
        (to, SharedString::from(space.name.clone()))
    });
    let above = about
        .above
        .iter()
        .map(|(id, title)| (Some(*id), title.clone()));
    let all: Vec<_> = home.into_iter().chain(above).collect();
    // The space and the nearest parent stay.
    let most = if page.is_narrow() { 2 } else { 4 };
    let hidden = match all.len() > most {
        true => 1..all.len() + 1 - most,
        false => 0..0,
    };
    let mut row = h_flex()
        .id("breadcrumbs")
        .role(Role::Navigation)
        .aria_label("Where this is")
        .test_support()
        .min_w_0()
        .text_sm()
        .text_color(muted);
    if about.has_hidden_parent {
        let text = "This is in something that you can't see";
        row = row.child(
            h_flex()
                .id("hidden-parent")
                .role(Role::Image)
                .aria_label(text)
                .test_support()
                .flex_shrink_0()
                .px_1()
                .tooltip(move |window, cx| Tooltip::new(text).build(window, cx))
                .child(Icon::new(IconName::Lock).size_3p5()),
        );
    }
    let middle = all[hidden.clone()].to_vec();
    for (at, (to, name)) in all.into_iter().enumerate() {
        if hidden.contains(&at) && at != hidden.start {
            continue;
        }
        if at > 0 {
            row = row.child(
                Icon::new(IconName::ChevronRight)
                    .size_3()
                    .flex_shrink_0()
                    .text_color(muted),
            );
        }
        if hidden.contains(&at) {
            row = row.child(more_crumbs(middle.clone(), page.place, cx));
            continue;
        }
        // A long one gives way before a short one is cut.
        let gives = if name.len() >= LONG_NAME { 1000. } else { 1. };
        let shrinks = div().min_w(px(24.)).flex_shrink(gives);
        row = row.child(match to {
            Some(id) => {
                let button = Button::new(("crumb", id))
                    .ghost()
                    .xsmall()
                    .max_w_full()
                    .label(name.clone())
                    .text_color(muted)
                    .tooltip(name);
                shrinks.child(to_content(button, id, page, cx).overflow_hidden())
            }
            None => shrinks.px_1().child(ui::name("crumb-space", name)),
        });
    }
    row.children(space::above_overview(page, cx))
        .into_any_element()
}

/// A button to content that can do what a link in a text does: with Alt or Ctrl, also from the
/// keyboard, and with a menu.
pub(super) fn to_content(
    button: Button,
    id: u64,
    page: &PageView,
    cx: &Context<PageView>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    to_link(button, ("to", id).into(), page.link_to(id), cx)
}

/// The same to any address.
pub(super) fn to_link(
    button: Button,
    id: ElementId,
    link: Link,
    cx: &Context<PageView>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let beside = |how: Beside| {
        let link = link.clone();
        move |page: &mut PageView, window: &mut Window, cx: &mut Context<PageView>| {
            cx.stop_propagation();
            let link = link.clone();
            page.with_shell(
                move |shell, window, cx| shell.link_beside(link, how, window, cx),
                window,
                cx,
            );
        }
    };
    let (side, tab) = (beside(Beside::Side), beside(Beside::Tab(InTab::Behind)));
    let (menu_link, pointer_link, link) = (link.clone(), link.clone(), link.clone());
    let menu = move |link: Link,
                     at,
                     page: &mut PageView,
                     window: &mut Window,
                     cx: &mut Context<PageView>| {
        cx.stop_propagation();
        page.with_shell(
            move |shell, window, cx| shell.link_beside(link, Beside::Menu(at), window, cx),
            window,
            cx,
        );
    };
    let place = std::rc::Rc::new(std::cell::Cell::new(gpui_kit::Point::default()));
    let below = place.clone();
    let button = button.on_click(cx.listener(
        move |page, event: &gpui_kit::ClickEvent, window, cx| {
            let (how, link) = (How::of(event.modifiers(), cx), link.clone());
            page.with_shell(
                move |shell, window, cx| shell.follow_link(&link, how, window, cx),
                window,
                cx,
            );
        },
    ));
    div()
        .id(id)
        .on_action(cx.listener(move |page, _: &OpenAtSide, window, cx| side(page, window, cx)))
        .on_action(cx.listener(move |page, _: &OpenInTab, window, cx| tab(page, window, cx)))
        .on_action(cx.listener(move |page, _: &LinkMenu, window, cx| {
            menu(menu_link.clone(), below.get(), page, window, cx);
        }))
        .on_mouse_down(
            gpui_kit::MouseButton::Right,
            cx.listener(move |page, event: &gpui_kit::MouseDownEvent, window, cx| {
                menu(pointer_link.clone(), event.position, page, window, cx);
            }),
        )
        .on_prepaint(move |bounds, _, _| place.set(bounds.bottom_left()))
        .child(button)
}

fn more_crumbs(
    middle: Vec<(Option<u64>, SharedString)>,
    from: Where,
    cx: &Context<PageView>,
) -> AnyElement {
    let this = cx.weak_entity();
    let menu = Button::new("more-crumbs")
        .ghost()
        .xsmall()
        .icon(IconName::Ellipsis)
        .tooltip("Show the pages in between")
        .accessibility_label("Show the pages in between")
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            let menu = menu.max_w(px(360.)).scrollable(true);
            middle.iter().fold(menu, |menu, (id, name)| {
                let (this, id) = (this.clone(), *id);
                let line = PopupMenuItem::new(name.clone());
                menu.item(line.on_click(move |_, window, cx| {
                    let (Some(id), Some(page)) = (id, this.upgrade()) else {
                        return;
                    };
                    let shell = page.read(cx).shell();
                    if let Some(shell) = shell {
                        super::links::with_shell(
                            &shell.downgrade(),
                            move |shell, window, cx| {
                                shell.open_content(id, None, How::Here, from, window, cx);
                            },
                            window,
                            cx,
                        );
                    }
                }))
            })
        });
    div().flex_shrink_0().child(menu).into_any_element()
}

/// That it is a draft, archived or in the trash.
pub fn life(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let content = &page.about.as_ref()?.content;
    let what = page.kind().to_lowercase();
    let (icon, text) = match content.status {
        Life::Current => return None,
        // The note about the draft says it, with what someone can do.
        Life::Draft if is_new(content.id) => return None,
        Life::Draft => (
            IconName::Pencil,
            format!("This {what} is a draft. It isn't published yet."),
        ),
        Life::Archived => (
            IconName::Archive,
            format!("This {what} is archived. You can still read it, and it isn't in the tree."),
        ),
        Life::Trashed => (
            IconName::Trash,
            format!("This {what} is in the trash. You can restore it from the trash of the space."),
        ),
    };
    let is_trashed = content.status == Life::Trashed;
    let trash = is_trashed.then(|| super::space::trash(content.space));
    let roles = cx.roles();
    let row = h_flex()
        .id("life")
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .mt_4()
        .px_3()
        .py_2()
        .gap_2()
        .items_start()
        .rounded(cx.theme().radius)
        .bg(roles.warning_tint)
        .text_sm()
        .child(
            Icon::new(icon)
                .size_4()
                .mt_0p5()
                .flex_shrink_0()
                .text_color(roles.warning),
        )
        .child(div().flex_1().min_w_0().child(text))
        .children(trash.map(|trash| {
            Button::new("open-trash")
                .small()
                .label("Open trash")
                .on_click(cx.listener(move |page, _, window, cx| {
                    let trash = trash.clone();
                    page.with_shell(
                        move |shell, window, cx| shell.go(trash, window, cx),
                        window,
                        cx,
                    );
                }))
        }));
    Some(row.into_any_element())
}

pub fn title(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let content = &page.about.as_ref()?.content;
    let title = page.shown_title()?;
    let emoji = content.extras.as_ref().and_then(|it| it.emoji.as_deref());
    let emoji = emoji.and_then(letters);
    // A page has no icon of its own, and what isn't one says so.
    let icon = (!has_text(content.kind) && emoji.is_none()).then(|| {
        Icon::new(look_of(content.kind, content.live).0)
            .size_5()
            .mt_1p5()
            .flex_shrink_0()
            .text_color(cx.roles().text_muted)
    });
    let row = h_flex()
        .items_start()
        .gap_2()
        .pt_6()
        .children(icon)
        .children(emoji.map(|it| div().flex_shrink_0().text_xl().child(it)))
        .child(
            div()
                .id("page-title")
                .role(Role::Heading)
                .aria_level(1)
                .aria_label(title.clone())
                .test_support()
                .min_w_0()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        );
    Some(row.into_any_element())
}

/// The status of the page, who has it and who changed it last.
pub fn byline(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let about = page.about.as_ref()?;
    let (content, now) = (&about.content, Utc::now());
    let roles = cx.roles();
    let status = content.extras.as_ref().and_then(|it| it.status.as_ref());
    let is_blog = content.kind == Kind::Blog;
    let (who, account) = match is_blog {
        true => (&about.made_by, &content.made_by),
        false => (&about.owner, &content.owner),
    };
    // What stands before and after the name.
    let first = match (who, is_blog, content.made) {
        (Some(_), true, Some(at)) => Some(("", format!("posted this on {}", date_text(at)))),
        (None, true, Some(at)) => Some(("", format!("Posted on {}", date_text(at)))),
        (Some(_), false, _) => Some(("Owned by", String::new())),
        _ => None,
    };
    let changed = content.version.map(|version| {
        let by = about.changed_by.as_ref();
        let ago = when(version.at, now);
        let text = match by {
            Some(_) => format!("changed this {ago}"),
            None => format!("Changed {ago}"),
        };
        (by.cloned(), SharedString::from(text), time_text(version.at))
    });
    // What was posted and never changed says so once.
    let changed = changed
        .filter(|_| !is_blog || content.version.is_some_and(|it| it.number > 1) || first.is_none());
    let row = h_flex()
        .id("byline")
        .test_support()
        .pt_2()
        .pb_4()
        .flex_wrap()
        .gap_x_3()
        .gap_y_1()
        .text_sm()
        .text_color(roles.text_muted)
        .children(status.map(|it| status_button(page, it, cx)))
        .children(first.map(|(before, after)| {
            let picture = person(who.clone(), cx).tiny().of(account.clone());
            let name = who.as_ref().map(|name| {
                let account = account.as_deref();
                named("byline-owner", account, name, Tab::Stop, name.clone(), cx)
            });
            let words = h_flex()
                .min_w_0()
                .flex_wrap()
                .gap_x_1()
                .children((!before.is_empty()).then_some(before))
                .children(name)
                .children((!after.is_empty()).then_some(after));
            h_flex().min_w_0().gap_1p5().child(picture).child(words)
        }))
        .children(changed.map(|(by, text, at)| {
            let text = div()
                .id("changed")
                .child(text)
                .tooltip(move |window, cx| Tooltip::new(at.clone()).build(window, cx));
            let by = by.map(|name| {
                let who = content.changed_by.as_deref();
                named("byline-changed", who, &name, Tab::Stop, name.clone(), cx)
            });
            h_flex()
                .min_w_0()
                .flex_wrap()
                .gap_x_1()
                .children(by)
                .child(text)
        }))
        .children(page.minutes().map(super::details::read_time))
        .children(page.views.filter(|it| *it > 0).map(|views| match views {
            1 => "1 view".to_string(),
            _ => format!("{} views", thousands(views)),
        }))
        .when(content.live, |row| {
            let icon = Icon::new(IconName::Zap).size_3p5();
            row.child(h_flex().gap_1().child(icon).child("Live doc"))
        });
    Some(row.into_any_element())
}

/// The same, to press.
pub(super) fn status_button(
    page: &PageView,
    status: &PageStatus,
    cx: &Context<PageView>,
) -> AnyElement {
    let mark = status_mark(status, cx);
    let target = page.about.as_ref().map(|it| &it.target);
    if target.is_none_or(|it| it.no_change().is_some()) {
        return mark;
    }
    Button::new("change-status")
        .ghost()
        .xsmall()
        .px_0()
        .tooltip("Change page status")
        .accessibility_label(format!("Change page status, now {}", status.name))
        .on_click(run_on_page(super::status::open, cx))
        .child(mark)
        .into_any_element()
}

/// Its colour is one that people chose, so it is a square beside the name.
pub(super) fn status_mark(status: &PageStatus, cx: &Context<PageView>) -> AnyElement {
    let roles = cx.roles();
    let colour = chosen_line(&status.colour, cx).unwrap_or(roles.line_input);
    h_flex()
        .id("page-status")
        .role(Role::Label)
        .aria_label(format!("Status {}", status.name))
        .test_support()
        .h_5()
        .px_1p5()
        .gap_1p5()
        .rounded(cx.theme().radius_tokens().sm)
        .bg(roles.sunken)
        .text_xs()
        .text_color(roles.text)
        .child(div().size_2().flex_shrink_0().rounded(px(2.)).bg(colour))
        .child(status.name.clone())
        .into_any_element()
}

/// In the place of the text when there is none.
pub fn nothing_yet(
    page: &PageView,
    _: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let kind = page.about.as_ref().map(|it| it.content.kind);
    if page.has_words(cx) || kind.is_some_and(|it| !has_text(it)) {
        return None;
    }
    if page.is_gone {
        let text = "It was deleted or moved somewhere that you may not see, or someone limited \
                    who can see it.";
        return Some(message("This is gone, or you can't see it", text, None, cx));
    }
    if page.has_loaded() {
        let line = div().text_sm().text_color(cx.roles().text_muted);
        return Some(line.child("This page has no text.").into_any_element());
    }
    let (title, text, act) = match &page.trouble {
        None => return Some(lines()),
        Some(Trouble::Unread) => (
            "Jirst can't read its copy of this page",
            "The page is still in Confluence.",
            None,
        ),
        Some(Trouble::Asked(Asked::SignIn)) => (
            "Sign in again to read this page",
            "Atlassian didn't accept this email and token.",
            Some(sign_in(cx)),
        ),
        Some(Trouble::Asked(Asked::Offline)) => (
            "This page isn't on this computer yet",
            "Jirst gets it as soon as there is a connection.",
            Some(try_again(cx)),
        ),
        Some(Trouble::Asked(Asked::NotAllowed)) => (
            "Confluence doesn't let you read this",
            "Ask its owner for access.",
            None,
        ),
        Some(Trouble::Asked(_)) => (
            "Confluence didn't give this page",
            "Jirst tries again by itself.",
            Some(try_again(cx)),
        ),
    };
    Some(message(title, text, act, cx))
}

fn message(
    title: &'static str,
    text: &'static str,
    act: Option<Button>,
    cx: &Context<PageView>,
) -> AnyElement {
    v_flex()
        .id("no-text")
        .role(Role::Status)
        .aria_label(format!("{title}. {text}"))
        .test_support()
        .py_8()
        .gap_2()
        .items_start()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(
            div()
                .text_sm()
                .text_color(cx.roles().text_muted)
                .child(text),
        )
        .children(act)
        .into_any_element()
}

/// Lines that stand for the text while it comes.
fn lines() -> AnyElement {
    let widths = [0.9, 1., 0.75, 0.95, 0.5];
    let line = |width: f32| {
        let width = gpui_kit::relative(width);
        Skeleton::new().h(px(12.)).w(width)
    };
    v_flex()
        .id("loading-text")
        .role(Role::Status)
        .aria_label("Getting the text")
        .test_support()
        .w_full()
        .py_4()
        .gap_3()
        .children(widths.map(line))
        .into_any_element()
}

fn try_again(cx: &Context<PageView>) -> Button {
    button("try-again", "Try again", cx).on_click(cx.listener(|page, _, window, cx| {
        page.ask_again(cx);
        // This button is gone now.
        page.focus(cx).focus(window, cx);
    }))
}

fn sign_in(cx: &Context<PageView>) -> Button {
    button("page-sign-in", "Sign in", cx).on_click(cx.listener(|page, _, window, cx| {
        page.with_shell(|_, _, cx| cx.emit(ShellEvent::SignInAgain), window, cx);
    }))
}

impl PageView {
    /// The arrows go through what is below a folder, which is one stop for Tab.
    fn press_in_rows(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.rows.iter().position(|it| it.1.is_focused(window));
        let (Some(now), false) = (now, event.keystroke.modifiers.modified()) else {
            return;
        };
        let last = self.rows.len() - 1;
        self.row = match event.keystroke.key.as_str() {
            "down" => (now + 1).min(last),
            "up" => now.saturating_sub(1),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        self.rows[self.row].1.focus(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// A link to other content, from here.
    fn link_to(&self, id: u64) -> Link {
        let known = self
            .about
            .as_ref()
            .and_then(|it| it.links.get(&id))
            .cloned();
        let url = known
            .or_else(|| self.address_of(id))
            .map(|it| it.to_string().into());
        Link::new(url.unwrap_or_default(), false).from(self.place)
    }

    fn ask_again(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell() else { return };
        if let Some(sync) = shell.read(cx).sync.as_ref().and_then(|it| it.wiki()) {
            sync.look(WikiCommand::Open(self.id));
            self.trouble = None;
            cx.notify();
        }
    }
}

/// Why what shows may be old. It stands in the row that is always there, so nothing moves.
pub fn trouble(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    if !page.has_loaded()
        && page
            .about
            .as_ref()
            .is_none_or(|it| has_text(it.content.kind))
    {
        // The page itself says it.
        return None;
    }
    let of = match (page.checked, page.version_at()) {
        (Some(at), _) => format!("Last checked {}.", time_text(at)),
        (None, Some(at)) => format!("This is the version of {}.", time_text(at)),
        (None, None) => String::new(),
    };
    let (short, text, act) = match &page.trouble {
        None if page.is_behind() => (
            "Updating",
            "Someone changed this page. Jirst is getting the new text.".into(),
            None,
        ),
        None => return None,
        Some(Trouble::Unread) => (
            "Not updated",
            "Jirst can't read its copy, so this can be old.".into(),
            None,
        ),
        Some(Trouble::Asked(Asked::SignIn)) => (
            "Not updated",
            format!("Sign in again to get what is new. {of}"),
            Some(sign_in(cx).xsmall()),
        ),
        Some(Trouble::Asked(Asked::Offline)) => ("Offline", format!("{of} You can read on."), None),
        Some(Trouble::Asked(why)) => ("Not updated", format!("{why}. {of}"), None),
    };
    let text = SharedString::from(text);
    let row = h_flex()
        .id("page-trouble")
        .role(Role::Status)
        .aria_label(format!("{short}. {text}"))
        .test_support()
        .flex_shrink_0()
        .px_1()
        .gap_1()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        .child(match page.trouble {
            Some(_) => Icon::new(IconName::TriangleAlert)
                .size_3p5()
                .text_color(cx.roles().warning),
            None => Icon::new(IconName::RefreshCw).size_3p5(),
        })
        // The tooltip has the rest.
        .when(!page.is_tight(), |row| row.child(short));
    let act = act.filter(|_| !page.is_tight());
    Some(h_flex().child(row).children(act).into_any_element())
}

pub fn copy_link(
    page: &PageView,
    _: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    // Then it is in "More actions".
    let url = page.url().filter(|_| !page.is_tight())?;
    let button = Button::new("copy-page-link")
        .ghost()
        .small()
        .icon(IconName::Link)
        .tooltip("Copy link")
        .accessibility_label("Copy link")
        .on_click(cx.listener(move |page, _, window, cx| {
            let url = url.to_string();
            page.with_shell(
                move |shell, _, cx| shell.copy_text(url, "Copied the link".into(), cx),
                window,
                cx,
            );
        }));
    Some(button.into_any_element())
}

pub fn in_browser(
    page: &PageView,
    _: &mut Window,
    _: &mut Context<PageView>,
) -> Option<AnyElement> {
    let url = page.url().filter(|_| !page.is_tight())?;
    let button = Button::new("page-in-browser")
        .ghost()
        .small()
        .icon(IconName::ExternalLink)
        .tooltip("Open in browser")
        .accessibility_label("Open in browser")
        .on_click(move |_, _, cx| cx.open_url(url.as_str()));
    Some(button.into_any_element())
}

/// For content without a text: where it goes, and the way there.
pub fn opens(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let content = &page.about.as_ref()?.content;
    let roles = cx.roles();
    let (text, label) = match content.kind {
        Kind::Page | Kind::Blog => return None,
        // What is in it shows below.
        Kind::Folder | Kind::Database => return None,
        Kind::Whiteboard => (
            "Only the browser can show what is on it.",
            "Open whiteboard",
        ),
        Kind::Slides => ("Only the browser can show them.", "Open slides"),
        Kind::Link => ("", "Open link"),
    };
    let address = page.address.clone().flatten();
    let text = match (content.kind, &address) {
        (Kind::Link, Some(address)) => address.clone(),
        (Kind::Link, None) if page.address.is_some() => {
            "This smart link has no address yet.".into()
        }
        (Kind::Link, None) => "Its address shows once Confluence gives it.".into(),
        _ => text.into(),
    };
    let url = page.url().map(|it| SharedString::from(it.to_string()));
    // Without the address, Confluence's own page of the link goes there.
    let to = address
        .filter(|it| jirst_core::adf::is_safe_link(it))
        .or(url);
    let open = to.map(|to| {
        // The title of a smart link can look like another address.
        let is_false =
            content.kind == Kind::Link && !jirst_core::wiki::links::is_honest(&content.title, &to);
        let link = Link::new(to, is_false);
        button("open-content", label, cx)
            .icon(IconName::ExternalLink)
            .on_click(cx.listener(move |page, _, window, cx| {
                let link = link.clone();
                page.with_shell(
                    move |shell, window, cx| shell.follow_link(&link, How::Here, window, cx),
                    window,
                    cx,
                );
            }))
    });
    let row = v_flex()
        .gap_2()
        .pb_4()
        .items_start()
        .child(
            div()
                .id("content-says")
                .test_support()
                .role(Role::Label)
                .aria_label(text.clone())
                .max_w_full()
                .text_sm()
                .text_color(roles.text_muted)
                .child(text),
        )
        .children(open);
    Some(row.into_any_element())
}

/// What is directly below content without a text.
pub fn children(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let about = page.about.as_ref()?;
    let count = about.below.len();
    if count == 0 {
        let is_folder = about.content.kind == Kind::Folder;
        let text = match about.is_copied {
            true => "This folder is empty.",
            false => "Jirst is still getting what is in this folder.",
        };
        let line = div().text_sm().text_color(cx.roles().text_muted);
        return is_folder.then(|| line.child(text).into_any_element());
    }
    let here = page.row.min(count.min(MOST_BELOW) - 1);
    let lines = about.below.iter().zip(&page.rows).enumerate();
    let lines = lines.map(|(at, (it, (_, focus)))| {
        let (id, (icon, kind)) = (it.id, look_of(it.kind, it.live));
        let title = SharedString::from(it.title.clone());
        let button = row(
            Button::new(("below", id)),
            icon,
            title,
            &kind.to_lowercase(),
        )
        .track_focus(focus)
        .tab_stop(at == here);
        to_content(button, id, page, cx).w_full()
    });
    let more = (count > MOST_BELOW).then(|| {
        let text = format!(
            "These are the first {MOST_BELOW} of {}.",
            thousands(count as u64)
        );
        div()
            .pt_2()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(text)
    });
    let all = v_flex()
        .id("below-list")
        .role(Role::List)
        .aria_label("In here")
        .key_context(crate::shortcuts::LIST)
        .on_key_down(cx.listener(PageView::press_in_rows))
        .pb_4()
        .child(ui::section("In here", cx));
    let lines = v_flex().mx(-EDGE).children(lines);
    Some(all.child(lines).children(more).into_any_element())
}

/// Each label as a button to what has it too. `None` without any.
pub(super) fn label_chips(page: &PageView, cx: &mut Context<PageView>) -> Option<Vec<AnyElement>> {
    let content = &page.about.as_ref()?.content;
    let labels = &content.extras.as_ref()?.labels;
    let space = content.space.to_string();
    let chips = labels.iter().enumerate().map(|(at, label)| {
        let screen = Screen::Wiki(WikiScreen::Labels {
            space: Some(space.clone()),
            label: Some(label.clone()),
        });
        let button = Button::new(("label", at))
            .xsmall()
            .max_w_full()
            .label(label.clone())
            .accessibility_label(format!("Label {label}"))
            .when(label.len() >= LONG_NAME, |it| it.tooltip(label.clone()))
            .on_click(cx.listener(move |page, _, window, cx| {
                let screen = screen.clone();
                page.with_shell(
                    move |shell: &mut Shell, window, cx| shell.go(screen, window, cx),
                    window,
                    cx,
                );
            }));
        let chip = div().max_w_full().overflow_hidden().child(button);
        chip.into_any_element()
    });
    Some(chips.collect()).filter(|it: &Vec<_>| !it.is_empty())
}

pub fn labels(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    page.about.as_ref()?.content.extras.as_ref()?;
    let Some(chips) = label_chips(page, cx) else {
        // Room below the last line.
        return Some(div().h_12().into_any_element());
    };
    let row = h_flex()
        .id("labels")
        .role(Role::Group)
        .aria_label("Labels")
        .test_support()
        .pt_8()
        .pb_12()
        .gap_1p5()
        .flex_wrap()
        .child(
            Icon::new(IconName::Tag)
                .size_3p5()
                .text_color(cx.roles().text_muted),
        )
        .children(chips);
    Some(row.into_any_element())
}
