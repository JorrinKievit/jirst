use std::sync::Arc;

use gpui_kit::TestAppContext;
use jirst_core::{
    board::BoardKind,
    model::RefKind,
    site_changes::{ChangeError, SiteChange},
    sync::SyncEvent,
};
use serde_json::json;

use super::*;
use crate::{
    all_work::tests::{connect, frames},
    board::tests::{
        boards, click_label, has_label, is_on_screen, item, news, press, settings, start, store,
        type_text,
    },
    edit::tests::{Fake, with},
    testing::{TestApp, board, space},
};

const ME: &str = "70121:sam";
const NO_ORDER: &str = "Work items on this board can't be put in another order, because the \
                        filter isn't ordered by rank";
const PRIVATE: &str = "Only you will see this board, because the filter is private";

type Answers = Vec<Result<Option<String>, ChangeError>>;

fn filter(id: &str, name: &str, jql: &str, is_shared: bool) -> Reference {
    let shares = match is_shared {
        true => json!([{"id": 1, "type": "loggedin"}]),
        false => json!([]),
    };
    let json = json!({"id": id, "name": name, "jql": jql, "favourite": false,
        "isWritable": true, "sharePermissions": shares, "editPermissions": [],
        "owner": {"accountId": ME, "displayName": "Sam"}});
    Reference {
        kind: RefKind::Filter,
        id: id.into(),
        name: name.into(),
        json,
    }
}

fn save(app: &mut TestApp, kind: RefKind, all: &[Reference]) {
    store(app, |store| store.replace_references(kind, all).unwrap());
    news(app, SyncEvent::ReferencesChanged);
    frames(app);
}

/// Board 10 is open. Alpha is company-managed, and Team is team-managed.
fn open(cx: &mut TestAppContext, answers: Answers) -> (TestApp<'_>, Arc<Fake>) {
    let mut app = start(cx, settings("10"), vec![]);
    let mut team = space("2", "TM", "Team");
    team.json["simplified"] = json!(true);
    let mut shop = space("3", "SH", "Shop");
    shop.json["projectTypeKey"] = json!("business");
    save(
        &mut app,
        RefKind::Space,
        &[space("1", "AB", "Alpha"), team, shop],
    );
    let filters = [
        filter("7", "Ranked", "type = Bug ORDER BY Rank ASC", true),
        filter("8", "Newest", "ORDER BY created DESC", true),
        filter("9", "Mine", "ORDER BY Rank ASC", false),
    ];
    save(&mut app, RefKind::Filter, &filters);
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = answers.into();
    let fake = connect(&mut app, fake);
    (app, fake)
}

fn begin(app: &mut TestApp, start: Start) {
    with(app, |shell, window, cx| {
        shell.create_board(start, window, cx)
    });
    frames(app);
}

/// Types a name for the board, instead of what was there.
fn call(app: &mut TestApp, name: &str) {
    app.click("name");
    press(app, "secondary-a");
    type_text(app, name);
}

fn sent(fake: &Fake) -> BoardForm {
    let mut changes = fake.changes.lock().unwrap();
    assert_eq!(changes.len(), 1);
    match changes.remove(0) {
        SiteChange::CreateBoard(form) => form,
        _ => panic!("no new board"),
    }
}

fn refused() -> Result<Option<String>, ChangeError> {
    Err(ChangeError::Refused {
        reason: "No".into(),
        fields: Vec::new(),
    })
}

fn current(app: &mut TestApp) -> Option<String> {
    with(app, |shell, _, _| shell.current_board().map(String::from))
}

#[gpui_kit::test]
fn from_a_filter(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused(), refused()]);
    app.click("entry-Filters");
    app.click("more-filter-7");
    click_label(&mut app, "Create board…");
    frames(&mut app);
    assert!(!has_label(&mut app, NO_ORDER) && !has_label(&mut app, PRIVATE));
    app.click("send");
    assert!(has_label(&mut app, "Fill this in"));
    type_text(&mut app, "Bugs");
    click_label(&mut app, "Scrum, for work in sprints");
    app.click("send");
    let form = sent(&fake);
    assert_eq!((&*form.name, form.scrum), ("Bugs", true));
    // No space was chosen, so it goes under this person.
    assert!(form.from == BoardFrom::Filter("7".into()) && form.space.is_none());
}

#[gpui_kit::test]
fn from_spaces(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused(), refused(), refused()]);
    begin(&mut app, Start::Space("1".into()));
    assert!(has_label(
        &mut app,
        "Jirst also makes a filter, shared with the spaces you choose"
    ));
    call(&mut app, "Bugs");
    app.click("send");
    let form = sent(&fake);
    let spaces = |filter: Option<&str>| BoardFrom::Spaces {
        ids: vec!["1".into()],
        filter: filter.map(String::from),
    };
    assert!(form.from == spaces(None));
    assert_eq!((form.scrum, form.space.as_deref()), (false, Some("1")));

    // Jira made the filter and not the board. The next try uses that one, also with another name.
    let jql = "project in (1) ORDER BY Rank ASC";
    save(
        &mut app,
        RefKind::Filter,
        &[filter("20", "Filter for Bugs", jql, true)],
    );
    for name in ["Errors", "Faults"] {
        call(&mut app, name);
        app.click("send");
        let form = sent(&fake);
        assert_eq!(form.name, name);
        assert!(form.from == spaces(Some("20")), "{name}");
    }
}

#[gpui_kit::test]
fn filters_of_other_boards(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused(), refused()]);
    let jql = "project in (1) ORDER BY Rank ASC";
    let old = filter("20", "Filter for Bugs", jql, false);
    save(&mut app, RefKind::Filter, std::slice::from_ref(&old));
    begin(&mut app, Start::Space("1".into()));
    call(&mut app, "Bugs");
    app.click("send");
    sent(&fake);
    // A colleague of the old one, made meanwhile for another board.
    let other = filter("21", "Filter for Bugs archive", jql, true);
    save(&mut app, RefKind::Filter, &[old, other]);
    app.click("send");
    let from = sent(&fake).from;
    assert!(matches!(from, BoardFrom::Spaces { filter: None, .. }));
}

#[gpui_kit::test]
fn filter_that_is_gone(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused(), refused(), refused()]);
    begin(&mut app, Start::Space("1".into()));
    call(&mut app, "Bugs");
    app.click("send");
    sent(&fake);
    let jql = "project in (1) ORDER BY Rank ASC";
    let made = filter("20", "Filter for Bugs", jql, true);
    for (all, expected) in [(vec![made], Some("20")), (vec![], None)] {
        save(&mut app, RefKind::Filter, &all);
        app.click("send");
        let BoardFrom::Spaces { filter, .. } = sent(&fake).from else {
            panic!("no spaces");
        };
        assert_eq!(filter.as_deref(), expected);
    }
}

#[gpui_kit::test]
fn needs_a_space(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![]);
    app.click("entry-Filters");
    app.click("create-board");
    frames(&mut app);
    type_text(&mut app, "Bugs");
    app.click("send");
    assert!(fake.changes.lock().unwrap().is_empty());
    assert!(is_on_screen(&mut app, "send"));
}

#[gpui_kit::test]
fn goes_under_the_chosen_space(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused()]);
    begin(&mut app, Start::Filter("7".into()));
    click_label(&mut app, "Everything in one or more spaces");
    let elsewhere = "You find it under Other boards";
    assert!(has_label(&mut app, elsewhere));
    click_label(&mut app, "Spaces, required: None");
    type_text(&mut app, "Alpha");
    press(&mut app, "enter");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(!has_label(&mut app, elsewhere));
    call(&mut app, "Bugs");
    app.click("send");
    assert_eq!(sent(&fake).space.as_deref(), Some("1"));
}

#[gpui_kit::test]
fn stays_under_the_first_space(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused()]);
    // The other one comes first in the alphabet.
    begin(&mut app, Start::Space("2".into()));
    click_label(&mut app, "Spaces, required: Team");
    type_text(&mut app, "Alpha");
    press(&mut app, "enter");
    press(&mut app, "enter");
    call(&mut app, "Bugs");
    app.click("send");
    let form = sent(&fake);
    let ids = vec!["2".into(), "1".into()];
    assert!(form.from == BoardFrom::Spaces { ids, filter: None });
    assert_eq!(form.space.as_deref(), Some("2"));
}

#[gpui_kit::test]
fn without_rank_or_private(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, vec![]);
    for (id, no_order, is_private) in [("7", false, false), ("8", true, false), ("9", false, true)]
    {
        begin(&mut app, Start::Filter(id.into()));
        assert_eq!(has_label(&mut app, NO_ORDER), no_order, "{id}");
        assert_eq!(has_label(&mut app, PRIVATE), is_private, "{id}");
        app.click("cancel");
        frames(&mut app);
    }
}

#[gpui_kit::test]
fn opens(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, vec![Ok(Some("30".into()))]);
    begin(&mut app, Start::Space("1".into()));
    call(&mut app, "Bugs");
    // As core does before it answers.
    let mut all = boards();
    all.retain(|it| it.kind == RefKind::Board);
    all.push(board("30", "Bugs", Some(1), "software"));
    store(&mut app, |store| {
        store.replace_references(RefKind::Board, &all).unwrap()
    });
    app.click("send");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "send"));
    assert!(is_on_screen(&mut app, "board-spaces-30"));
    assert_eq!(current(&mut app).as_deref(), Some("30"));
}

#[gpui_kit::test]
fn where_from(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused()]);
    // Jira puts no board under a business space.
    assert!(!is_on_screen(&mut app, "create-board-3"));
    app.click("create-board-1");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "send"));
    app.click("cancel");
    frames(&mut app);
    press(&mut app, "secondary-k");
    type_text(&mut app, "create board");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "send"));
    app.click("cancel");
    frames(&mut app);

    app.click("create-board-2");
    frames(&mut app);
    let note = "Team is team-managed, so this board needs a filter. Jirst makes one, shared with \
                the spaces you choose";
    assert!(has_label(&mut app, note));
    call(&mut app, "Second");
    app.click("send");
    let form = sent(&fake);
    let from = BoardFrom::Spaces {
        ids: vec!["2".into()],
        filter: None,
    };
    assert!(form.from == from && form.space.as_deref() == Some("2"));
}

#[gpui_kit::test]
fn delete(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, vec![refused(), Ok(None)]);
    with(&mut app, |shell, _, cx| shell.star("10", cx));
    store(&mut app, |store| {
        let view = store.board_view("10").unwrap();
        store.set_board_view("10", &view).unwrap();
        store.set_setting("app.days_off.10", "Sun").unwrap();
        store.set_setting("app.report.10.Sprint", "{}").unwrap();
        store.set_setting("app.report.100.Sprint", "{}").unwrap();
    });
    with(&mut app, |shell, window, cx| {
        shell.open_item(1, window, cx);
        shell.full_screen(true, window, cx);
    });
    app.click("more-actions");
    click_label(&mut app, "Delete board…");
    frames(&mut app);
    assert!(has_label(&mut app, "Delete board Alpha board?"));
    app.click("send");
    // Refused, so everything stays.
    assert_eq!(current(&mut app).as_deref(), Some("10"));
    // As core does before it answers.
    store(&mut app, |store| {
        store.remove_reference(RefKind::Board, "10").unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    app.click("send");
    frames(&mut app);
    let deletes = |it: &SiteChange| matches!(it, SiteChange::DeleteBoard { id } if id == "10");
    assert!(fake.changes.lock().unwrap().iter().all(deletes));
    assert_eq!(current(&mut app), None);
    store(&mut app, |store| {
        for name in ["app.board.10", "app.days_off.10", "app.report.10.Sprint"] {
            assert_eq!(store.setting(name).unwrap(), None, "{name}");
        }
        assert!(store.setting("app.report.100.Sprint").unwrap().is_some());
        for name in ["app.starred_boards", "app.recent_boards"] {
            assert_eq!(
                store.setting(name).unwrap().as_deref(),
                Some("[]"),
                "{name}"
            );
        }
    });
    assert!(!is_on_screen(&mut app, "board-starred-10"));
    // Nothing of the board is left around the empty screen.
    assert!(is_on_screen(&mut app, "boards"));
    assert_eq!(
        with(&mut app, |shell, _, cx| shell.panel.read(cx).item()),
        None
    );
    // The button that opened the dialog is gone too, and shortcuts still work.
    press(&mut app, "secondary-k");
    assert!(is_on_screen(&mut app, "palette"));
}

#[gpui_kit::test]
fn delete_a_broken_board(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, vec![]);
    app.click("board-spaces-20");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "more-actions"));
    let failed = SyncEvent::BoardFailed {
        id: "20".into(),
        reason: "No filter".into(),
    };
    news(&mut app, failed);
    app.click("more-actions");
    assert!(has_label(&mut app, "Delete board…"));
}

#[gpui_kit::test]
fn team_managed_board_stays(cx: &mut TestAppContext) {
    let mut team = settings("10");
    team.kind = BoardKind::Team {
        sprints: false,
        backlog: false,
    };
    let mut app = start(cx, team, vec![item(1, 0, json!({}))]);
    app.click("more-actions");
    assert!(has_label(&mut app, "Start stand-up"));
    assert!(!has_label(&mut app, "Delete board…"));
}
