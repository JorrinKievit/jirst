//! The screens of a space, which are tabs of its boards too. A business space has no board, so
//! these are all it has.

pub mod calendar;
pub mod docs;
pub mod list;
pub mod summary;
pub mod views;

use jirst_core::site_changes::Features;

use crate::screens::{Screen, Tab};

pub const SUMMARY: Tab = Tab {
    name: "Summary",
    shown: |_, on| {
        let names = ["jsw.classic.summary", "jsw.agility.summary"];
        shows(summary::READY, on, &names)
    },
    screen: |board, space| Screen::Summary {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
    },
};

pub const TIMELINE: Tab = Tab {
    name: "Timeline",
    // Jira doesn't tell whether a team-managed space has it on.
    shown: |_, on| shows(list::READY, on, &["jsw.classic.roadmap"]),
    screen: |board, space| Screen::Timeline {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
    },
};

pub const CALENDAR: Tab = Tab {
    name: "Calendar",
    shown: |_, on| {
        let names = ["jsw.classic.calendar", "jsw.agility.calendar"];
        shows(calendar::READY, on, &names)
    },
    screen: |board, space| Screen::Calendar {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
    },
};

pub const LIST: Tab = Tab {
    name: "List",
    shown: |_, on| {
        let names = ["jsw.classic.list_view", "jsw.agility.list_view"];
        shows(list::READY, on, &names)
    },
    screen: |board, space| Screen::SpaceList {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
        only: None,
    },
};

/// A tab that is built shows, unless Jira says that the space has it off.
fn shows(is_ready: bool, features: &Features, names: &[&str]) -> bool {
    #[cfg(test)]
    let is_ready = is_ready || tests::ALL_READY.get();
    is_ready && !features.off(names)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use gpui_kit::{Context, TestAppContext, Window, px, size, test::TestWindowExt};
    use jirst_core::{model::RefKind, sync::SyncEvent};
    use serde_json::json;

    use super::*;
    use crate::{
        board::tests::{is_on_screen, open_board, press, settings, start, store},
        shell::Shell,
        testing::{TestApp, space},
    };

    thread_local! {
        /// In place of the `READY` of every screen.
        pub static ALL_READY: Cell<bool> = const { Cell::new(false) };
    }

    /// Board 10 is open. The other boards have settings too.
    fn start_ready(cx: &mut TestAppContext) -> TestApp<'_> {
        ALL_READY.set(true);
        let mut app = start(cx, settings("10"), Vec::new());
        store(&mut app, |store| {
            store.save_board(&settings("20"), &[]).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        app
    }

    fn with<R>(
        app: &mut TestApp,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
    ) -> R {
        let shell = app.shell();
        let done = app.window(|window, cx| shell.update(cx, |shell, cx| act(shell, window, cx)));
        app.settle();
        done
    }

    fn tabs(app: &mut TestApp) -> Vec<&'static str> {
        with(app, |shell, _, _| {
            let shown = shell.screens.shown.iter();
            shown.map(|(name, _)| *name).collect()
        })
    }

    fn here(app: &mut TestApp) -> Screen {
        with(app, |shell, _, _| {
            shell.screens.here.clone().unwrap().screen
        })
    }

    fn list(space: &str, board: Option<&str>) -> Screen {
        Screen::SpaceList {
            space: space.into(),
            board: board.map(String::from),
            only: None,
        }
    }

    fn calendar(space: &str, board: Option<&str>) -> Screen {
        Screen::Calendar {
            space: space.into(),
            board: board.map(String::from),
        }
    }

    #[gpui_kit::test]
    fn tabs_of_a_board(cx: &mut TestAppContext) {
        let mut app = start_ready(cx);
        // The others come with the blocks that build them.
        let all = [
            "Summary", "Board", "Timeline", "Calendar", "List", "Reports",
        ];
        assert_eq!(tabs(&mut app), all);

        app.click("tab-list");
        assert_eq!(here(&mut app), list("1", Some("10")));
        assert!(is_on_screen(&mut app, "list") && is_on_screen(&mut app, "tab-row"));
        app.click("tab-calendar");
        press(&mut app, "alt-left");
        assert_eq!(here(&mut app), list("1", Some("10")));
        press(&mut app, "alt-left");
        assert_eq!(here(&mut app), Screen::Board("10".into()));

        // What Jira says is off, and nothing else.
        store(&mut app, |store| {
            let off = ["jsw.classic.list_view", "jsw.classic.roadmap"];
            let names = off.map(|name| format!("-{name}"));
            let names = [&*names[0], &names[1], "jsw.classic.calendar"];
            store.set_features("1", &names).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        assert_eq!(tabs(&mut app), ["Summary", "Board", "Calendar", "Reports"]);

        // Tabs that aren't built yet.
        ALL_READY.set(false);
        app.sync_says(SyncEvent::ReferencesChanged);
        assert_eq!(tabs(&mut app), ["Summary", "Board", "Calendar", "Reports"]);
    }

    #[gpui_kit::test]
    fn the_open_tab_is_in_view(cx: &mut TestAppContext) {
        let mut app = start_ready(cx);
        let to = Screen::Reports {
            board: "10".into(),
            report: None,
            about: None,
        };
        with(&mut app, |shell, window, cx| shell.go(to, window, cx));
        let end = |app: &mut TestApp| {
            app.settle();
            app.window(|window, _| {
                let row = window.find("tab-row").bounds();
                row.right() - window.find("tab-reports").bounds().right()
            })
        };
        assert!(end(&mut app) > px(0.));
        let small = size(px(600.), px(600.));
        app.cx.simulate_window_resize(app.handle, small);
        assert!(end(&mut app) >= px(0.), "{:?}", end(&mut app));
    }

    #[gpui_kit::test]
    fn space_without_a_board(cx: &mut TestAppContext) {
        let mut app = start_ready(cx);
        store(&mut app, |store| {
            let mut spaces = store.references(RefKind::Space).unwrap();
            spaces.push(space("2", "CD", "Beta"));
            store.replace_references(RefKind::Space, &spaces).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        with(&mut app, |shell, window, cx| {
            shell.go(list("2", None), window, cx)
        });
        assert_eq!(tabs(&mut app), ["Summary", "Timeline", "Calendar", "List"]);
        assert!(is_on_screen(&mut app, "tab-row"));
        let title = app.window(|window, _| window.find("board-title").label().map(String::from));
        assert_eq!(title.as_deref(), Some("Beta"));
        app.click("tab-calendar");
        assert_eq!(here(&mut app), calendar("2", None));
        app.restart();
        assert_eq!(here(&mut app), calendar("2", None));

        // When the space is gone, so is its screen.
        store(&mut app, |store| {
            let mut spaces = store.references(RefKind::Space).unwrap();
            spaces.retain(|it| it.id != "2");
            store.replace_references(RefKind::Space, &spaces).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        assert!(with(&mut app, |shell, _, _| shell.screens.here.is_none()));
        assert_eq!(tabs(&mut app), [""; 0]);
    }

    /// It has work items from anywhere, so only the timeline is about the board.
    #[gpui_kit::test]
    fn board_outside_a_space(cx: &mut TestAppContext) {
        let mut app = start_ready(cx);
        store(&mut app, |store| {
            let mut boards = store.references(RefKind::Board).unwrap();
            let board = boards.iter_mut().find(|it| it.id == "10").unwrap();
            board.json = json!({"id": 10});
            store.replace_references(RefKind::Board, &boards).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        assert_eq!(tabs(&mut app), ["Board", "Timeline", "Reports"]);
    }

    #[gpui_kit::test]
    fn opens_where_you_were(cx: &mut TestAppContext) {
        let mut app = start_ready(cx);
        let space_of = |app: &mut TestApp, id: &str| {
            with(app, |shell, _, _| {
                shell.board(id).unwrap().space_id.clone().unwrap()
            })
        };
        // Two boards of one space, and one of another.
        store(&mut app, |store| {
            let mut boards = store.references(RefKind::Board).unwrap();
            let mut other = boards[0].clone();
            other.id = "77".into();
            other.json = json!({"id": 77,
                "location": {"projectId": 2, "projectTypeKey": "software"}});
            boards.push(other);
            store.replace_references(RefKind::Board, &boards).unwrap();
            store.save_board(&settings("77"), &[]).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        assert_eq!(space_of(&mut app, "10"), space_of(&mut app, "20"));

        app.click("tab-calendar");
        open_board(&mut app, "77");
        assert_eq!(here(&mut app), Screen::Board("77".into()));
        app.click("tab-list");
        open_board(&mut app, "20");
        assert_eq!(here(&mut app), calendar("1", Some("20")));
        app.restart();
        assert_eq!(here(&mut app), calendar("1", Some("20")));
        open_board(&mut app, "77");
        assert_eq!(here(&mut app), list("2", Some("77")));
        app.click("tab-board");
        open_board(&mut app, "10");
        assert_eq!(here(&mut app), calendar("1", Some("10")));

        // It was turned off since.
        store(&mut app, |store| {
            store.set_features("1", &["-jsw.agility.calendar"]).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        open_board(&mut app, "20");
        assert_eq!(here(&mut app), Screen::Board("20".into()));
    }
}
