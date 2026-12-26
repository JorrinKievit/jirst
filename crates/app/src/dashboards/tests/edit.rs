//! Making and changing dashboards.

use gpui_kit::{SharedString, component::WindowExt, test::TestEventExt};
use jirst_core::{
    dashboards::{SetupFrom, SetupState},
    forms::May,
    site_changes::{ChangeError, DashboardForm, Share, SiteChange},
};

use super::*;
use crate::{
    board::tests::click_label,
    dashboards::{edit::At, page::PREVIEW},
};

const LINKS: &str = "quicklinks-gadget";
const RESULTS: &str = "filter-results-gadget";

/// "Mine" (2) is open with these gadgets, and Jira answers.
fn mine(cx: &mut TestAppContext, gadgets: Vec<RawGadget>) -> (TestApp<'_>, Arc<Fake>) {
    let mut app = start(cx, Vec::new());
    app.cx.update(|cx| cx.set_reduce_motion(true));
    store(&mut app, |store| {
        let writable = json!({"owner": who(ME, "Sam"), "isWritable": true, "sharePermissions": []});
        let public = json!({"owner": who(ME, "Sam"), "isWritable": true,
            "sharePermissions": [{"type": "global"}]});
        let all = [
            dashboard(
                "1",
                "Team",
                json!({"systemDashboard": true, "isWritable": true, "owner": null}),
            ),
            dashboard("2", "Mine", writable),
            dashboard("3", "Of Lee", json!({"owner": who("lee", "Lee")})),
            dashboard("4", "Open", public),
        ];
        store.replace_references(RefKind::Dashboard, &all).unwrap();
        store.save_gadgets("2", &gadgets).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    let fake = connect(&mut app, Fake::default());
    go(&mut app, Screen::Dashboard("2".into()));
    (app, fake)
}

fn edit(app: &mut TestApp) {
    app.click("edit-dashboard");
    frames(app);
}

/// Three below each other on the left, and one on the right.
fn four() -> Vec<RawGadget> {
    let links = |id, name, at| titled(gadget(id, LINKS, at, None), name);
    vec![
        links(11, "One", (0, 0)),
        links(12, "Two", (1, 0)),
        links(13, "Three", (2, 0)),
        links(14, "Four", (0, 1)),
    ]
}

fn answers(fake: &Fake, answer: Result<Option<&str>, ChangeError>) {
    let answer = answer.map(|it| it.map(String::from));
    fake.changing.lock().unwrap().push_back(answer);
}

fn sent(fake: &Fake) -> Vec<SiteChange> {
    std::mem::take(&mut *fake.changes.lock().unwrap())
}

fn moves(fake: &Fake) -> Vec<(u64, At)> {
    let moved = sent(fake).into_iter().map(|it| match it {
        SiteChange::MoveGadget { gadget, to, .. } => (gadget, to),
        _ => panic!("not a move"),
    });
    moved.collect()
}

fn refused(reason: &str) -> ChangeError {
    ChangeError::Refused {
        reason: reason.into(),
        fields: Vec::new(),
    }
}

/// Puts these in the store, as Jira has them now.
fn jira_has(app: &mut TestApp, gadgets: &[RawGadget]) {
    store(app, |store| store.save_gadgets("2", gadgets).unwrap());
}

fn news_about(app: &mut TestApp) {
    app.sync_says(SyncEvent::DashboardChanged {
        id: Some("2".into()),
    });
    frames(app);
}

/// Which gadgets are where on the screen: per column, from top to bottom.
fn shown(app: &mut TestApp) -> Vec<Vec<u64>> {
    let page = page(app);
    let ids: Vec<u64> = app.cx.read(|cx| {
        let frames = page.read(cx).frames().into_iter();
        frames.map(|it| it.read(cx).gadget.id).collect()
    });
    let mut all: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let at = place(app, id);
            (f32::from(at.left()) as i32, f32::from(at.top()) as i32, id)
        })
        .collect();
    all.sort();
    let mut columns: Vec<(i32, Vec<u64>)> = Vec::new();
    for (left, _, id) in all {
        match columns.last_mut() {
            Some((it, ids)) if *it == left => ids.push(id),
            _ => columns.push((left, vec![id])),
        }
    }
    columns.into_iter().map(|(_, ids)| ids).collect()
}

fn menu(app: &mut TestApp, id: u64, act: &str) {
    let page = page(app);
    page.update(app.cx, |page, cx| page.reveal(id, cx));
    frames(app);
    app.window(|window, cx| window.click(("more-gadget", id), cx));
    app.settle();
    click_label(app, act);
    frames(app);
}

fn drag(app: &mut TestApp, from: u64, to: u64) {
    app.window(|window, cx| window.drag_to(("gadget-head", from), ("gadget", to), cx));
    frames(app);
}

#[gpui_kit::test]
fn create(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, Vec::new());
    go(&mut app, Screen::Dashboards);
    app.click("create-dashboard");
    for (is_there, id) in [(true, "add-viewer"), (true, "add-editor")] {
        assert_eq!(is_on_screen(&mut app, id), is_there, "{id}");
    }
    // Private, also when this person shares new filters with everyone.
    assert!(!is_on_screen(&mut app, "consequence"));
    // Without a name nothing goes.
    app.click("send");
    assert!(sent(&fake).is_empty());
    app.click("name");
    type_text(&mut app, "Roofs");
    let new = dashboard(
        "9",
        "Roofs",
        json!({"owner": who(ME, "Sam"), "isWritable": true}),
    );
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Dashboard).unwrap();
        all.push(new);
        store.replace_references(RefKind::Dashboard, &all).unwrap();
        store.save_gadgets("9", &[]).unwrap();
    });
    answers(&fake, Ok(Some("9")));
    app.click("send");
    frames(&mut app);
    let form = DashboardForm {
        name: "Roofs".into(),
        ..DashboardForm::of(&Value::Null)
    };
    assert!(sent(&fake) == [SiteChange::CreateDashboard(form)]);
    assert_eq!(here(&mut app), Screen::Dashboard("9".into()));
    assert!(is_on_screen(&mut app, "done-editing") && is_on_screen(&mut app, "gadget-list"));
}

#[gpui_kit::test]
fn edit_mode(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    assert!(!is_on_screen(&mut app, "gadget-list"));
    edit(&mut app);
    assert!(is_on_screen(&mut app, "gadget-list"));
    // The places stay as they are beside the list.
    assert_eq!(shown(&mut app), [vec![11, 12, 13], vec![14]]);
    // It says when a change isn't saved, and shows what Jira has.
    answers(&fake, Err(refused("Nope")));
    menu(&mut app, 11, "Move down");
    assert_eq!(notes(&mut app), 1);
    assert_eq!(shown(&mut app), [vec![11, 12, 13], vec![14]]);
    // It is over the buttons.
    app.window(|window, cx| window.clear_notifications(cx));
    frames(&mut app);

    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    assert!(is_on_screen(&mut app, "edit-offline"));
    sent(&fake);
    drag(&mut app, 11, 12);
    app.click(format!("add-{LINKS}"));
    assert!(sent(&fake).is_empty());
    app.click("done-editing");
    assert!(!is_on_screen(&mut app, "gadget-list"));
    app.click("edit-dashboard");
    assert!(!is_on_screen(&mut app, "gadget-list"));

    // Of someone else, and the one of the whole site.
    for id in ["3", "1"] {
        go(&mut app, Screen::Dashboard(id.into()));
        assert!(!is_on_screen(&mut app, "edit-dashboard"), "{id}");
    }
}

fn notes(app: &mut TestApp) -> usize {
    app.window(|window, cx| window.notifications(cx).len())
}

fn has_text(app: &mut TestApp, text: &str) -> bool {
    app.window(|window, _| {
        let mut all = window.elements().into_iter();
        all.any(|it| it.label().is_some_and(|label| label.contains(text)))
    })
}

#[gpui_kit::test]
fn add_a_gadget(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    assert_eq!(labels(&mut app, "kind-").len(), KINDS.len());
    app.click("search-gadgets");
    type_text(&mut app, "filter finds");
    assert_eq!(labels(&mut app, "kind-").len(), 1);
    // At the top left, and its setup opens.
    let mut now = four();
    for it in &mut now[..3] {
        it.json["position"]["row"] = json!(it.json["position"]["row"].as_u64().unwrap() + 1);
    }
    now.push(gadget(20, RESULTS, (0, 0), None));
    jira_has(&mut app, &now);
    answers(&fake, Ok(Some("20")));
    app.click(format!("add-{RESULTS}"));
    frames(&mut app);
    let add = |at| SiteChange::AddGadget {
        dashboard: "2".into(),
        kind: RESULTS.into(),
        at,
    };
    assert!(sent(&fake) == [add((0, 0))]);
    assert_eq!(shown(&mut app)[0], [20, 11, 12, 13]);
    assert!(is_on_screen(&mut app, "setup-form"));
    app.click("cancel");
    frames(&mut app);

    // Until it is there, nothing else gets a place: Jira doesn't have these rows yet.
    let page = page(&mut app);
    answers(&fake, Ok(Some("21")));
    app.window(|window, cx| {
        page.update(cx, |page, cx| {
            page.add(&KINDS[0], (0, 0), window, cx);
            page.move_to(12, (0, 0), window, cx);
            page.add(&KINDS[0], (0, 0), window, cx);
            assert!(page.can_change(cx) && !page.can_place(cx) && !page.can_drag(cx));
        });
    });
    frames(&mut app);
    assert_eq!(sent(&fake).len(), 1);
    app.window(|window, cx| window.close_all_dialogs(cx));
    frames(&mut app);

    // Dragged to a place, which shows while it is in the hand. Jira refuses this one.
    answers(&fake, Err(refused("Nope")));
    let from = SharedString::from(format!("kind-{RESULTS}"));
    app.window(|window, cx| window.drag_to(from, ("gadget", 14u64), cx));
    frames(&mut app);
    let to = sent(&fake);
    assert!(to == [add((0, 1))] || to == [add((1, 1))]);
    assert!(!is_on_screen(&mut app, "gap"));
}

#[gpui_kit::test]
fn move_by_dragging(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    answers(&fake, Err(refused("The column is gone")));
    app.window(|window, cx| window.drag_to(("gadget-head", 11u64), ("gadget", 12u64), cx));
    frames(&mut app);
    assert_eq!(moves(&fake), [(11, (1, 0))]);
    assert_eq!(shown(&mut app), [vec![11, 12, 13], vec![14]]);
    assert_eq!(notes(&mut app), 1);

    // On itself.
    drag(&mut app, 12, 12);
    assert!(moves(&fake).is_empty());

    // Two quick ones go in order, and the second starts from the first.
    answers(&fake, Ok(None));
    answers(&fake, Ok(None));
    let page = page(&mut app);
    app.window(|window, cx| {
        page.update(cx, |page, cx| {
            page.move_to(11, (1, 0), window, cx);
            page.move_to(11, (2, 0), window, cx);
        });
    });
    frames(&mut app);
    assert_eq!(moves(&fake), [(11, (1, 0)), (11, (2, 0))]);
}

#[gpui_kit::test]
fn a_refused_move_takes_the_next_ones_along(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    answers(&fake, Err(refused("Nope")));
    let page = page(&mut app);
    app.window(|window, cx| {
        page.update(cx, |page, cx| {
            page.move_to(11, (1, 0), window, cx);
            page.move_to(11, (2, 0), window, cx);
            // Before Jira answers.
            let place = |id| page.gadget(id, cx).map(|it| (it.row, it.column));
            assert_eq!([11, 12, 13].map(place), [(2, 0), (0, 0), (1, 0)].map(Some));
        });
    });
    frames(&mut app);
    assert_eq!(moves(&fake), [(11, (1, 0))]);
    assert_eq!(shown(&mut app)[0], [11, 12, 13]);

    // After another refused change too.
    answers(&fake, Err(refused("Nope")));
    app.window(|window, cx| {
        page.update(cx, |page, cx| {
            page.remove(11, window, cx);
            page.move_to(12, (1, 0), window, cx);
        });
    });
    frames(&mut app);
    assert_eq!(sent(&fake).len(), 1);
    assert_eq!(shown(&mut app)[0], [11, 12, 13]);
}

#[gpui_kit::test]
fn a_typed_title_is_not_lost(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    let typed = |app: &mut TestApp| {
        app.window(|window, cx| window.click(("gadget-title", 11u64), cx));
        frames(app);
        press(app, "secondary-a");
        type_text(app, "New");
    };
    let is_typing = |app: &mut TestApp| {
        let page = page(app);
        app.cx.read(|cx| {
            let frame = page.read(cx).frame(11, cx).unwrap();
            frame.read(cx).typed_title(cx).is_some()
        })
    };
    edit(&mut app);
    typed(&mut app);
    // Without a connection it waits there.
    app.sync_says(SyncEvent::Offline);
    press(&mut app, "enter");
    frames(&mut app);
    app.click("done-editing");
    frames(&mut app);
    assert!(is_typing(&mut app) && is_on_screen(&mut app, "done-editing"));
    assert!(sent(&fake).is_empty());
    assert_eq!(notes(&mut app), 1);
    app.window(|window, cx| window.clear_notifications(cx));
    frames(&mut app);

    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    frames(&mut app);
    answers(&fake, Ok(None));
    let page = page(&mut app);
    app.window(|window, cx| page.update(cx, |page, cx| page.done(window, cx)));
    frames(&mut app);
    let look = SiteChange::EditGadget {
        dashboard: "2".into(),
        gadget: 11,
        title: "New".into(),
        colour: None,
    };
    assert!(sent(&fake) == [look]);
    assert!(is_on_screen(&mut app, "edit-dashboard"));

    // One that someone left goes when there is a connection again.
    edit(&mut app);
    typed(&mut app);
    type_text(&mut app, "er");
    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    let button = app.cx.read(|cx| page.read(cx).add_button.clone());
    app.window(|window, cx| button.focus(window, cx));
    frames(&mut app);
    assert!(is_typing(&mut app) && sent(&fake).is_empty());
    answers(&fake, Ok(None));
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    frames(&mut app);
    let titles = sent(&fake).into_iter().map(|it| match it {
        SiteChange::EditGadget { title, .. } => title,
        _ => panic!("not a title"),
    });
    assert_eq!(titles.collect::<Vec<_>>(), ["Newer"]);
    app.click("done-editing");
    frames(&mut app);

    // Nobody starts one that can't be saved.
    edit(&mut app);
    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    typed(&mut app);
    assert!(!is_typing(&mut app));
}

#[gpui_kit::test]
fn the_keyboard_stays_on_the_page(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    let page = page(&mut app);
    edit(&mut app);
    type_text(&mut app, "filter finds");
    assert_eq!(labels(&mut app, "kind-").len(), 1);
    let frame = |app: &mut TestApp, id| {
        app.cx.read(|cx| {
            let frame = page.read(cx).frame(id, cx).unwrap();
            frame.read(cx).focus.clone()
        })
    };
    // In reading order to the one after it, and from the last one to the one before it.
    for (id, next) in [(11, 14), (13, 12)] {
        answers(&fake, Ok(None));
        menu(&mut app, id, "Remove");
        let next = frame(&mut app, next);
        assert!(app.window(|window, _| next.is_focused(window)), "{id}");
    }
    app.click("done-editing");
    frames(&mut app);
    let button = app.cx.read(|cx| page.read(cx).edit_button.clone());
    assert!(app.window(|window, _| button.is_focused(window)));
}

#[gpui_kit::test]
fn move_by_keyboard(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    let mut try_one = |id, act, to| {
        answers(&fake, Ok(None));
        menu(&mut app, id, act);
        assert_eq!(moves(&fake), [(id, to)], "{act}");
        news_about(&mut app);
    };
    try_one(12, "Move up", (0, 0));
    try_one(12, "Move down", (2, 0));
    try_one(14, "Move left", (0, 0));
    // To the end of a shorter column.
    try_one(13, "Move right", (1, 1));
    // There is nothing above it.
    menu(&mut app, 11, "Move up");
    assert!(moves(&fake).is_empty());
}

#[gpui_kit::test]
fn rename_colour_copy_remove(cx: &mut TestAppContext) {
    let mut all = four();
    let mut results = gadget(15, RESULTS, (1, 1), Some(from("status = Done")));
    results.json["color"] = json!("red");
    all.push(titled(results, "Done ones"));
    let (mut app, fake) = mine(cx, all);
    edit(&mut app);
    let look = |id, title: &str, colour| SiteChange::EditGadget {
        dashboard: "2".into(),
        gadget: id,
        title: title.into(),
        colour,
    };
    for (key, wanted) in [("escape", None), ("enter", Some("New"))] {
        answers(&fake, Ok(None));
        app.window(|window, cx| window.click(("gadget-title", 11u64), cx));
        frames(&mut app);
        press(&mut app, "secondary-a");
        type_text(&mut app, "New");
        press(&mut app, key);
        frames(&mut app);
        let wanted = wanted.map(|title| look(11, title, None));
        assert!(
            sent(&fake) == wanted.into_iter().collect::<Vec<_>>(),
            "{key}"
        );
    }
    fake.changing.lock().unwrap().clear();
    // Without a title it keeps the one it had.
    app.window(|window, cx| window.click(("gadget-title", 12u64), cx));
    frames(&mut app);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(sent(&fake).is_empty());

    let page = page(&mut app);
    answers(&fake, Ok(None));
    app.window(|window, cx| {
        page.update(cx, |page, cx| {
            page.change_look(12, None, Some(GadgetColour::Green), window, cx);
        });
    });
    frames(&mut app);
    assert!(sent(&fake) == [look(12, "", Some(GadgetColour::Green))]);

    // The copy gets the same setup, title and colour.
    for answer in [Some("30"), None, None] {
        answers(&fake, Ok(answer));
    }
    menu(&mut app, 15, "Duplicate");
    let add = SiteChange::AddGadget {
        dashboard: "2".into(),
        kind: RESULTS.into(),
        at: (0, 0),
    };
    let set_up = SiteChange::SetUpGadget {
        dashboard: "2".into(),
        gadget: 30,
        setup: from("status = Done"),
    };
    assert!(sent(&fake) == [add, set_up, look(30, "Done ones", Some(GadgetColour::Red))]);

    // Only one with a setup asks first.
    let remove = |id| SiteChange::RemoveGadget {
        dashboard: "2".into(),
        gadget: id,
    };
    answers(&fake, Ok(None));
    menu(&mut app, 14, "Remove");
    assert!(sent(&fake) == [remove(14)]);
    answers(&fake, Ok(None));
    menu(&mut app, 15, "Remove…");
    assert!(sent(&fake).is_empty() && is_on_screen(&mut app, "about"));
    app.click("send");
    assert!(sent(&fake) == [remove(15)]);
}

#[gpui_kit::test]
fn a_setup_that_jirst_cannot_read(cx: &mut TestAppContext) {
    // It can have one in Jira, so removing it asks first.
    let (mut app, fake) = mine(cx, vec![gadget(11, RESULTS, (0, 0), None)]);
    edit(&mut app);
    menu(&mut app, 11, "Remove…");
    assert!(sent(&fake).is_empty() && is_on_screen(&mut app, "about"));
}

#[gpui_kit::test]
fn a_copy_tells_nobody_what_only_you_see(cx: &mut TestAppContext) {
    let table = gadget(12, RESULTS, (0, 0), Some(from("status = Done")));
    let (mut app, fake) = mine(cx, vec![table]);
    let page = page(&mut app);
    app.window(|window, cx| {
        let mine = from("reporter = currentUser()");
        page.update(cx, |page, cx| page.keep_mine(12, Some(&mine), window, cx));
    });
    frames(&mut app);
    assert!(setup_of(&mut app, 12).1 == Some(SetupFrom::Mine));
    edit(&mut app);
    for answer in [Some("30"), None] {
        answers(&fake, Ok(answer));
    }
    menu(&mut app, 12, "Duplicate");
    let changes = sent(&fake);
    let is_setup = |it: &SiteChange| matches!(it, SiteChange::SetUpGadget { .. });
    assert!(changes.len() == 2 && !changes.iter().any(is_setup));
}

#[gpui_kit::test]
fn someone_else_changed_it(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    let (from, to) = (place(&mut app, 11), place(&mut app, 14));
    let start = from.origin + gpui_kit::point(px(120.), px(20.));
    app.window(|window, cx| {
        window.pointer_down(start, gpui_kit::MouseButton::Left, cx);
        window.pointer_move(
            start + gpui_kit::point(px(20.), px(20.)),
            Some(gpui_kit::MouseButton::Left),
            cx,
        );
        window.pointer_move(to.center(), Some(gpui_kit::MouseButton::Left), cx);
    });
    let is_held = |app: &mut TestApp| {
        let page = page(app);
        app.cx.read(|cx| page.read(cx).hand().is_some())
    };
    assert!(is_held(&mut app));
    let mut all = four();
    all.remove(1);
    all[1].json["position"]["row"] = json!(1);
    jira_has(&mut app, &all);
    news_about(&mut app);
    assert!(!is_held(&mut app));
    assert_eq!(shown(&mut app), [vec![11, 13], vec![14]]);
    app.window(|window, cx| window.pointer_up(to.center(), gpui_kit::MouseButton::Left, cx));
    frames(&mut app);
    assert!(sent(&fake).is_empty());
}

fn setup_of(app: &mut TestApp, id: u64) -> (Setup, Option<SetupFrom>) {
    let page = page(app);
    app.cx.read(|cx| {
        let gadget = page.read(cx).gadget(id, cx).unwrap();
        match gadget.setup {
            SetupState::Ready { setup, from } => (setup, Some(from)),
            SetupState::Asks { known } => (known, None),
        }
    })
}

#[gpui_kit::test]
fn set_up(cx: &mut TestAppContext) {
    let stats = gadget(11, "stats-gadget", (0, 0), None);
    let table = gadget(12, RESULTS, (1, 0), Some(from("status = Done")));
    let (mut app, fake) = mine(cx, vec![stats, table]);
    app.window(|window, cx| window.click(("choose-setup", 11u64), cx));
    frames(&mut app);
    // What it can't do without is said at the field, and nothing goes.
    app.click("send");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "wrong-source") && sent(&fake).is_empty());
    app.click("cancel");
    frames(&mut app);

    // The example follows, and says what it finds.
    menu(&mut app, 12, "Set up…");
    let is_filled = |app: &mut TestApp| {
        let page = page(app);
        app.cx.read(|cx| {
            let frame = page.read(cx).frame(PREVIEW, cx).unwrap();
            matches!(frame.read(cx).filled(), Some(Filled::Table { rows, .. }) if *rows == 3)
        })
    };
    assert!(!is_filled(&mut app));
    // Its own query can be read by everyone.
    assert!(is_on_screen(&mut app, "query-is-shared"));
    assert!(has_text(&mut app, "Colleagues see this in Jirst"));
    app.click("edit-setup-number");
    press(&mut app, "secondary-a");
    type_text(&mut app, "3");
    frames(&mut app);
    assert!(is_filled(&mut app));

    // Without a connection what someone chose stays.
    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    assert!(has_label(&mut app, "Needs a connection"));
    app.click("send");
    assert!(sent(&fake).is_empty() && is_on_screen(&mut app, "setup-form"));
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    frames(&mut app);
    answers(&fake, Ok(None));
    app.click("send");
    frames(&mut app);
    let changes = sent(&fake);
    let [SiteChange::SetUpGadget { gadget, setup, .. }] = &changes[..] else {
        panic!("{} changes", changes.len());
    };
    assert_eq!((*gadget, setup.number), (12, Some(3)));
    assert!(setup.source == Some(Source::Jql("status = Done".into())));
    assert!(!is_on_screen(&mut app, "setup-form"));

    // One that just asked what to show gets room for it at once.
    let height = |app: &mut TestApp, setup| {
        jira_has(app, &[super::gadget(13, RESULTS, (0, 0), setup)]);
        news_about(app);
        place(app, 13).size.height
    };
    let asking = height(&mut app, None);
    assert!(height(&mut app, Some(from("status = Done"))) > asking);
}

#[gpui_kit::test]
fn every_kind_can_be_set_up(cx: &mut TestAppContext) {
    let all = KINDS.iter().enumerate().map(|(at, kind)| {
        let at = at as u64;
        gadget(100 + at, kind.id, (at / 2, at % 2), None)
    });
    let (mut app, _) = mine(cx, all.collect());
    let page = page(&mut app);
    for (at, kind) in KINDS.iter().enumerate() {
        app.window(|window, cx| {
            page.update(cx, |page, cx| page.set_up(100 + at as u64, window, cx));
        });
        frames(&mut app);
        assert!(is_on_screen(&mut app, "setup-form"), "{}", kind.id);
        app.click("cancel");
        frames(&mut app);
        // Nothing was changed, so it doesn't ask.
        assert!(!is_on_screen(&mut app, "setup-form"), "{}", kind.id);
    }
}

#[gpui_kit::test]
fn choose_for_yourself(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, Vec::new());
    let table = gadget(12, RESULTS, (0, 0), Some(from("status = Done")));
    store(&mut app, |store| store.save_gadgets("3", &[table]).unwrap());
    go(&mut app, Screen::Dashboard("3".into()));
    menu(&mut app, 12, "Choose for yourself…");
    assert!(!is_on_screen(&mut app, "query-is-shared"));
    app.click("edit-setup-number");
    press(&mut app, "secondary-a");
    type_text(&mut app, "4");
    // It needs no connection.
    app.sync_says(SyncEvent::Offline);
    app.click("send");
    frames(&mut app);
    assert!(sent(&fake).is_empty() && !is_on_screen(&mut app, "setup-form"));
    let (setup, from) = setup_of(&mut app, 12);
    assert_eq!((setup.number, from), (Some(4), Some(SetupFrom::Mine)));
    assert!(has_text(&mut app, "Only you see this"));
    menu(&mut app, 12, "Use the setup of this dashboard");
    let (setup, from) = setup_of(&mut app, 12);
    assert_eq!((setup.number, from), (None, Some(SetupFrom::Jirst)));
}

#[gpui_kit::test]
fn share(cx: &mut TestAppContext) {
    let private = Setup {
        source: Some(Source::Filter("101".into())),
        ..Setup::default()
    };
    let (mut app, fake) = mine(cx, vec![gadget(11, RESULTS, (0, 0), Some(private))]);
    app.click("more-dashboard");
    click_label(&mut app, "Rename or share…");
    frames(&mut app);
    // Everyone can't be an editor, and Jira takes no roles here.
    app.click("add-editor");
    assert!(!has_label(&mut app, "Everyone on example.atlassian.net"));
    assert!(!has_label(&mut app, "A role in a space…"));
    press(&mut app, "escape");
    app.click("add-viewer");
    click_label(&mut app, "Everyone on example.atlassian.net");
    frames(&mut app);
    assert!(has_text(&mut app, "will see this dashboard"));
    // They can't all see the filter in it.
    assert!(has_text(
        &mut app,
        "Not everyone here can see the filter Not starred"
    ));
    answers(&fake, Ok(None));
    app.click("send");
    let changes = sent(&fake);
    let [SiteChange::EditDashboard { from, to, .. }] = &changes[..] else {
        panic!("{} changes", changes.len());
    };
    assert!(from.viewers.is_empty() && to.viewers == [Share::Everyone]);
    assert!(from.name == to.name);

    // One that this person can't see is said too.
    let unknown = Setup {
        source: Some(Source::Filter("999".into())),
        ..Setup::default()
    };
    jira_has(&mut app, &[gadget(11, RESULTS, (0, 0), Some(unknown))]);
    app.click("more-dashboard");
    click_label(&mut app, "Rename or share…");
    frames(&mut app);
    app.click("add-viewer");
    click_label(&mut app, "Everyone on example.atlassian.net");
    frames(&mut app);
    assert!(has_text(&mut app, "uses a filter that you can't see"));
    app.click("cancel");
    frames(&mut app);

    // Public can go, and not come back.
    go(&mut app, Screen::Dashboard("4".into()));
    app.click("more-dashboard");
    click_label(&mut app, "Rename or share…");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "is-public"));
    app.click("remove-viewer-Anyone on the internet");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "is-public"));
    app.click("add-viewer");
    assert!(!has_label(&mut app, "Anyone on the internet"));
}

#[gpui_kit::test]
fn copy_and_delete(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    app.click("more-dashboard");
    click_label(&mut app, "Copy…");
    frames(&mut app);
    answers(&fake, Ok(Some("3")));
    app.click("send");
    frames(&mut app);
    let changes = sent(&fake);
    let [SiteChange::CopyDashboard { id, to }] = &changes[..] else {
        panic!("{} changes", changes.len());
    };
    assert_eq!((&**id, &*to.name), ("2", "Copy of Mine"));
    assert_eq!(here(&mut app), Screen::Dashboard("3".into()));

    go(&mut app, Screen::Dashboard("2".into()));
    app.click("more-dashboard");
    click_label(&mut app, "Delete…");
    frames(&mut app);
    assert!(has_text(&mut app, "Delete Mine") || has_text(&mut app, "60 days"));
    answers(&fake, Ok(None));
    app.click("send");
    frames(&mut app);
    assert!(sent(&fake) == [SiteChange::DeleteDashboard { id: "2".into() }]);
    assert_eq!(here(&mut app), Screen::Dashboards);
}

#[gpui_kit::test]
fn in_the_browser(cx: &mut TestAppContext) {
    let (mut app, _) = mine(cx, four());
    app.click("more-dashboard");
    click_label(&mut app, "Change layout in browser");
    let url = app.cx.opened_url();
    assert!(url.is_some_and(|it| it.ends_with("/jira/dashboards/2")));
    // The default one can only be copied.
    go(&mut app, Screen::Dashboard("1".into()));
    app.click("more-dashboard");
    assert!(has_label(&mut app, "Copy…"));
    for label in ["Rename or share…", "Change layout in browser", "Delete…"] {
        assert!(!has_label(&mut app, label), "{label}");
    }
}

#[gpui_kit::test]
fn what_jira_lets_you_do(cx: &mut TestAppContext) {
    let (mut app, _) = mine(cx, four());
    go(&mut app, Screen::Dashboards);
    let restore = "Restore a deleted one";
    assert!(!has_label(&mut app, restore));
    let may = May {
        administer: true,
        ..May::default()
    };
    store(&mut app, |store| {
        let saved = store.save_space("1", &[], &vec![], &may, Utc::now());
        saved.unwrap();
    });
    go(&mut app, Screen::Dashboard("2".into()));
    go(&mut app, Screen::Dashboards);
    assert!(has_label(&mut app, restore));
    app.click("create-dashboard");
    frames(&mut app);
    assert!(has_text(&mut app, "Jira doesn't let you share dashboards"));
}

/// The list of gadgets makes the columns narrower, and the names of a pie go below it.
#[gpui_kit::test]
fn heights_beside_the_list_are_not_kept(cx: &mut TestAppContext) {
    let setup = Setup {
        field: Some("labels".into()),
        ..from("project = AB")
    };
    let pie = gadget(11, "pie-chart-gadget", (0, 0), Some(setup));
    let (mut app, _) = mine(cx, vec![pie]);
    resize(&mut app, 1400., 900.);
    let look = |app: &mut TestApp| store(app, |it| it.setting("app.dashboard_look.2").unwrap());
    let before = look(&mut app);
    assert!(before.is_some());
    edit(&mut app);
    assert!(is_on_screen(&mut app, "close-gadget-list"));
    assert_eq!(look(&mut app), before);
}

#[gpui_kit::test]
fn a_spacer_shows_while_editing(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, vec![gadget(11, "spacer-gadget", (0, 0), None)]);
    assert!(!is_on_screen(&mut app, ("more-gadget", 11u64)));
    edit(&mut app);
    assert!(is_on_screen(&mut app, ("more-gadget", 11u64)));
    answers(&fake, Ok(None));
    menu(&mut app, 11, "Remove");
    assert_eq!(sent(&fake).len(), 1);
}

fn waiting(app: &mut TestApp) -> Vec<SiteChange> {
    let all = store(app, |store| store.waiting().unwrap());
    all.into_iter().map(|it| it.change).collect()
}

/// Opening the local copy again is what signing in again does too.
#[gpui_kit::test]
fn what_waits_survives_a_restart(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    let the_page = page(&mut app);
    // The token is dead, but nobody noticed yet.
    answers(&fake, Err(ChangeError::SignIn));
    app.window(|window, cx| {
        the_page.update(cx, |page, cx| {
            page.move_to(11, (1, 0), window, cx);
            page.change_look(12, Some("New".into()), None, window, cx);
        });
    });
    frames(&mut app);
    // Only the first was tried. Nothing was undone, and no message says that it failed.
    assert_eq!(moves(&fake), [(11, (1, 0))]);
    assert_eq!(shown(&mut app)[0], [12, 11, 13]);
    assert_eq!(notes(&mut app), 0);
    drop(the_page);

    app.restart();
    let fake = connect(&mut app, Fake::default());
    go(&mut app, Screen::Dashboard("2".into()));
    assert_eq!(shown(&mut app)[0], [12, 11, 13]);
    assert_eq!(waiting(&mut app).len(), 2);
    sent(&fake);
    answers(&fake, Ok(None));
    answers(&fake, Err(refused("Nope")));
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    frames(&mut app);
    let went = sent(&fake);
    assert!(matches!(went[0], SiteChange::MoveGadget { gadget: 11, .. }));
    assert!(matches!(went[1], SiteChange::EditGadget { gadget: 12, .. }));
    assert!(went.len() == 2 && waiting(&mut app).is_empty());
    // This one says that it didn't work.
    assert_eq!(notes(&mut app), 1);

    // With a connection they go, also when sync fails on something else.
    answers(&fake, Err(ChangeError::Offline));
    let the_page = page(&mut app);
    app.window(|window, cx| {
        the_page.update(cx, |page, cx| {
            page.start_editing(window, cx);
            page.move_to(13, (0, 0), window, cx);
        });
    });
    assert_eq!(waiting(&mut app).len(), 1);
    frames(&mut app);
    app.sync_says(SyncEvent::Offline);
    app.wait(Duration::from_secs(11));
    assert_eq!(sent(&fake).len(), 1);
    answers(&fake, Ok(None));
    let reason = "Jirst can't read this.".into();
    app.sync_says(SyncEvent::Failed { reason });
    frames(&mut app);
    assert!(sent(&fake).len() == 1 && waiting(&mut app).is_empty());
}

#[gpui_kit::test]
fn a_waiting_change_can_be_discarded(cx: &mut TestAppContext) {
    let (mut app, fake) = mine(cx, four());
    edit(&mut app);
    // Jira doesn't answer.
    menu(&mut app, 11, "Move down");
    assert_eq!(moves(&fake), [(11, (1, 0))]);
    let page = page(&mut app);
    app.window(|window, cx| {
        page.update(cx, |page, cx| page.move_to(11, (2, 0), window, cx));
    });
    frames(&mut app);
    assert_eq!(shown(&mut app)[0], [12, 13, 11]);
    // It tries again by itself.
    sent(&fake);
    app.wait(Duration::from_secs(11));
    assert_eq!(moves(&fake), [(11, (1, 0))]);
    // The next time it waits longer.
    app.wait(Duration::from_secs(11));
    assert!(moves(&fake).is_empty());
    app.wait(Duration::from_secs(10));
    assert_eq!(moves(&fake), [(11, (1, 0))]);

    with(&mut app, |shell, window, cx| shell.show_pending(window, cx));
    frames(&mut app);
    let rows = labels(&mut app, "waiting-");
    let first = "Mine, Move One. Jira doesn't answer. Trying again at ";
    assert!(rows[0].starts_with(first), "{rows:?}");
    assert!(rows[0].ends_with(". Discard also takes back a later move"));
    assert_eq!(rows[1], "Mine, Move One. Goes after another change");

    // The button stays while it is sent, and the keyboard stays in the list after it.
    let id = store(&mut app, |store| store.waiting().unwrap()[0].id) as u64;
    app.window(|window, cx| window.click(("try-waiting", id), cx));
    frames(&mut app);
    assert_eq!(moves(&fake), [(11, (1, 0))]);
    let in_list = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            let focus = shell.pending_focus().unwrap();
            focus.contains_focused(window, cx)
        })
    };
    assert!(in_list(&mut app));
    // The second move started from the first.
    app.window(|window, cx| window.click(("discard-waiting", id), cx));
    frames(&mut app);
    assert!(in_list(&mut app));
    assert!(waiting(&mut app).is_empty());
    assert_eq!(shown(&mut app)[0], [11, 12, 13]);
}

#[gpui_kit::test]
fn signing_out_counts_what_waits(cx: &mut TestAppContext) {
    let (mut app, _) = mine(cx, four());
    edit(&mut app);
    menu(&mut app, 11, "Move down");
    app.shell()
        .update(app.cx, |_, cx| cx.emit(crate::shell::ShellEvent::SignOut));
    app.settle();
    assert!(has_text(&mut app, "Sign out and lose 1 edit?"));
    assert!(has_text(&mut app, "Mine"));
}

/// Editing shows a list beside the gadgets, and a new setup still isn't cut off.
#[gpui_kit::test]
fn height_after_a_setup_while_editing(cx: &mut TestAppContext) {
    let one = gadget(11, RESULTS, (0, 0), Some(from("project = AB")));
    let (mut app, _fake) = mine(cx, vec![one]);
    edit(&mut app);
    let page = page(&mut app);
    let to = Setup {
        number: Some(1),
        ..from("project = AB")
    };
    app.window(|window, cx| {
        page.update(cx, |page, cx| page.keep_mine(11, Some(&to), window, cx));
    });
    frames(&mut app);
    app.cx.read(|cx| {
        let page = page.read(cx);
        assert!(page.editing.as_ref().unwrap().shows_list);
        let frame = page.frame(11, cx).unwrap().read(cx);
        assert_ne!(frame.height, frame.usual_height());
    });
}
