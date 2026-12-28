//! The keys that Confluence has for screens and buttons that have a place elsewhere in Jirst.

use gpui_kit::{Action, Context, Window, actions, assets::IconName, prelude::*};

use super::{
    actions as page_actions, details, keys::Keys, page::PageView, page_files, screens::WikiScreen,
    side::Side,
};
use crate::{
    screens::Screen,
    shell::Shell,
    shortcuts::{Group, Place, Shortcut},
};

actions!(
    wiki_keys,
    [
        GoToNotifications,
        GoToStart,
        GoToRecent,
        GoToStarred,
        GoToOverview,
        StarPage,
        SharePage,
        LabelPage,
        ShowFiles,
        ShowDetails
    ]
);

pub const OVERVIEW: &str = "Overview of the space";
pub const STAR: &str = "Star the page";
pub const SHARE: &str = "Share the page by email";
pub const LABELS: &str = "Labels of the page";
pub const FILES: &str = "Files of the page";
pub const DETAILS: &str = "Show or hide the details";

const fn key(
    name: &'static str,
    keys: &'static [&'static str],
    action: fn() -> Box<dyn Action>,
) -> Shortcut {
    Shortcut {
        name,
        side: Some(Side::Confluence),
        place: Place::Main,
        keys,
        action,
    }
}

/// Does it with the page that someone reads, or says why not.
pub fn on_page(
    shell: &mut Shell,
    (can, why_not): (fn(&PageView) -> bool, &str),
    run: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let Some(page) = shell.read_page(window, cx) else {
        return shell.say("Open a page first".into(), cx);
    };
    let page = page.read(cx);
    let why_not = match &page.about {
        Some(_) if can(page) => return run(shell, window, cx),
        Some(_) => why_not,
        None if page.is_gone => "This is gone, or you can't see it",
        // Nobody knows yet what it is.
        None => "This page isn't here yet",
    };
    shell.say(why_not.into(), cx);
}

/// The action with this icon in the menu of a page. It says itself why not.
pub fn press(icon: IconName, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let run = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
        page_actions::press(icon, shell, window, cx);
    };
    on_page(shell, (|_| true, ""), run, window, cx);
}

pub const SCREENS: Keys = Keys {
    group: Group {
        name: "Go to in Confluence",
        shortcuts: &[
            key("Notifications", &["secondary-alt-o"], || {
                Box::new(GoToNotifications)
            }),
            key("For you", &["secondary-alt-h"], || Box::new(GoToStart)),
            key("Recent", &["secondary-alt-g"], || Box::new(GoToRecent)),
            key("Starred", &["secondary-alt-8"], || Box::new(GoToStarred)),
            key(OVERVIEW, &["secondary-alt-v"], || Box::new(GoToOverview)),
        ],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &GoToNotifications, window, cx| {
            shell.go_and_focus(Screen::Notifications, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &GoToStart, window, cx| {
            shell.go_and_focus(Screen::Wiki(WikiScreen::Home), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &GoToRecent, window, cx| {
            shell.go_and_focus(Screen::Wiki(WikiScreen::Recent), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &GoToStarred, window, cx| {
            shell.go_and_focus(Screen::Wiki(WikiScreen::Starred), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &GoToOverview, window, cx| {
            shell.open_overview(window, cx);
        }))
    },
};

pub const PAGE: Keys = Keys {
    group: Group {
        name: "More for a page",
        shortcuts: &[
            key(STAR, &["ctrl-alt-f"], || Box::new(StarPage)),
            key(SHARE, &["secondary-alt-s"], || Box::new(SharePage)),
            key(LABELS, &["ctrl-alt-a"], || Box::new(LabelPage)),
            // Confluence has Win+Alt+T, and those keys are for Windows.
            key(FILES, &["t"], || Box::new(ShowFiles)),
            key(DETAILS, &["ctrl-shift-i"], || Box::new(ShowDetails)),
        ],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &StarPage, window, cx| {
            press(IconName::Star, shell, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &SharePage, window, cx| {
            press(IconName::Share2, shell, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &LabelPage, window, cx| {
            press(IconName::Tag, shell, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &ShowFiles, window, cx| {
            let why_not = "Only pages and blog posts have files";
            let can = PageView::can_have_files;
            on_page(shell, (can, why_not), page_files::open_files, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &ShowDetails, window, cx| {
            let why_not = "Only a page or blog post that you read has details";
            let can = PageView::can_have_details;
            on_page(shell, (can, why_not), details::turn, window, cx);
        }))
    },
};
