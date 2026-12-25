//! Sprints in the backlog, above the board and in the palette.

use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDateTime, TimeDelta, Utc};
use jirst_core::{
    edits::Change,
    forms::May,
    site_changes::{ChangeError, OpenWork, SiteChange, SprintForm, Stuck},
    sync::SyncEvent,
};

use gpui_kit::component::WindowExt;

use super::*;
use crate::{board::SprintAct, edit::tests::with, releases::OFFLINE};

type Answer = Result<Option<String>, ChangeError>;

fn may() -> May {
    May {
        create: true,
        edit: true,
        schedule: true,
        sprints: true,
        ..May::default()
    }
}

fn reference(sprint: &Sprint, state: &str) -> Reference {
    let mut json = json!({"id": sprint.id, "name": sprint.name, "state": state,
        "originBoardId": sprint.board});
    for (name, time) in [("startDate", sprint.start), ("endDate", sprint.end)] {
        if let Some(time) = time {
            json[name] = json!(time);
        }
    }
    if let Some(goal) = &sprint.goal {
        json["goal"] = json!(goal);
    }
    Reference {
        kind: RefKind::Sprint,
        id: sprint.id.to_string(),
        name: sprint.name.clone(),
        json,
    }
}

/// Has the board and the lists know these sprints.
fn save(app: &mut TestApp, sprints: Vec<Sprint>) {
    let state = |it: &Sprint| if it.active { "active" } else { "future" };
    let all: Vec<_> = sprints.iter().map(|it| reference(it, state(it))).collect();
    store(app, |store| {
        store.replace_references(RefKind::Sprint, &all).unwrap();
        let settings = BoardSettings { sprints, ..scrum() };
        store.save_board(&settings, &[]).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
    news(app, SyncEvent::BoardChanged { id: "10".into() });
}

/// The backlog of [`open`], for someone who may change sprints. Jira gives these answers.
fn board<'a>(cx: &'a mut TestAppContext, answers: Vec<Answer>) -> (TestApp<'a>, Arc<Fake>) {
    board_with(cx, scrum().sprints, None, answers)
}

fn board_with<'a>(
    cx: &'a mut TestAppContext,
    sprints: Vec<Sprint>,
    items: Option<Vec<WorkItem>>,
    answers: Vec<Answer>,
) -> (TestApp<'a>, Arc<Fake>) {
    let mut app = match items {
        Some(items) => open_with(cx, scrum(), items),
        None => open(cx),
    };
    store(&mut app, |store| know_forms(store, "1", story(), &may()));
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = answers.into();
    let fake = jira(&mut app, fake);
    let (area, questions) = (area(&mut app), fake.clone());
    app.cx
        .update(|cx| area.update(cx, |area, _| area.set_questions(Some(questions))));
    save(&mut app, sprints);
    (app, fake)
}

fn sent(fake: &Fake) -> SiteChange {
    let mut changes = fake.changes.lock().unwrap();
    assert_eq!(changes.len(), 1);
    changes.remove(0)
}

fn act(app: &mut TestApp, act: SprintAct) {
    with(app, |shell, window, cx| {
        shell.act_on_sprint(act, window, cx)
    });
}

fn label(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> Option<String> {
    let id = id.into();
    app.window(|window, _| Some(window.try_find(id)?.label()?.to_string()))
}

fn is_disabled(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    app.window(|window, _| window.find(id).disabled() == Some(true))
}

/// What the menu of a sprint offers.
fn in_menu(app: &mut TestApp, id: u64) -> Vec<String> {
    click(app, ("sprint-menu", id));
    let all = [
        "Start sprint…",
        "Complete sprint…",
        "Edit sprint…",
        "Move sprint up",
        "Move sprint to top",
        "Move sprint down",
        "Move sprint to bottom",
        "Workload",
        "Burndown chart",
        "Delete sprint…",
    ];
    let found = all.into_iter().filter(|label| has_label(app, label));
    let found: Vec<String> = found.map(String::from).collect();
    press(app, "escape");
    found
}

fn from_menu(app: &mut TestApp, id: u64, label: &str) {
    click(app, ("sprint-menu", id));
    click_label(app, label);
}

/// Types something else in a field.
fn fill_in(app: &mut TestApp, field: &str, text: &str) {
    click_label(app, field);
    press(app, "secondary-a");
    type_text(app, text);
}

/// Chooses something in the list of a field, whose label also says what is chosen.
fn choose(app: &mut TestApp, field: &str, text: &str) {
    let label = app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut all = all.filter_map(|it| Some(it.label()?.to_string()));
        all.find(|it| it.starts_with(&format!("{field}, required: ")))
    });
    click_label(app, &label.unwrap());
    type_text(app, text);
    press(app, "enter");
}

fn at(text: &str) -> DateTime<Utc> {
    let time = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap();
    time.and_local_timezone(Local).unwrap().to_utc()
}

fn bare(id: u64) -> Sprint {
    Sprint {
        start: None,
        end: None,
        ..sprint(id, false)
    }
}

#[gpui_kit::test]
fn create(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, vec![Ok(Some("7".into()))]);
    app.click("create-sprint");
    let SiteChange::CreateSprint { board, sprint } = sent(&fake) else {
        panic!("no new sprint");
    };
    assert_eq!((&*board, &*sprint.name), ("10", "Sprint 7"));
    assert!(sprint.start.is_none() && sprint.end.is_none());
    // The new one can be off screen.
    let said = app.window(|window, cx| window.notifications(cx).len());
    assert_eq!(said, 1);

    // Above the backlog, and without dates it offers them.
    save(&mut app, vec![sprint5(), sprint6(), bare(7)]);
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Sprint 7: | Backlog: 3 4 5 6"
    );
    click(&mut app, ("add-dates", 7usize));
    assert!(has_label(&mut app, "Edit Sprint 7"));
}

fn sprint5() -> Sprint {
    sprint(5, true)
}

fn sprint6() -> Sprint {
    sprint(6, false)
}

#[gpui_kit::test]
fn edit(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, vec![Ok(None), Ok(None)]);
    from_menu(&mut app, 6, "Edit sprint…");
    fill_in(&mut app, "Start date", "2026-02-02 09:00");
    // As long as the last one, or two weeks.
    fill_in(&mut app, "End date", "2026-02-01 09:00");
    press(&mut app, "enter");
    assert!(fake.changes.lock().unwrap().is_empty());
    assert_eq!(
        label(&mut app, "wrong-endDate").unwrap(),
        "Choose an end after the start"
    );
    // Another start can also make it right.
    fill_in(&mut app, "Start date", "2026-01-20 09:00");
    assert!(!is_on_screen(&mut app, "wrong-endDate"));
    fill_in(&mut app, "Start date", "2026-02-02 09:00");
    choose(&mut app, "Length", "2 weeks");
    fill_in(&mut app, "Goal", "Ship it");
    app.click("send");
    let SiteChange::EditSprint { id: 6, from, to } = sent(&fake) else {
        panic!("no edit");
    };
    assert_eq!(from.start, sprint6().start);
    assert_eq!((&*to.name, &*to.goal), ("Sprint 6", "Ship it"));
    assert_eq!(to.start, Some(at("2026-02-02 09:00")));
    assert_eq!(to.end, Some(at("2026-02-16 09:00")));

    // The start takes the end along.
    save(
        &mut app,
        vec![Sprint {
            start: Some(at("2026-03-02 09:00")),
            end: Some(at("2026-03-09 09:00")),
            ..sprint6()
        }],
    );
    from_menu(&mut app, 6, "Edit sprint…");
    fill_in(&mut app, "Start date", "2026-03-03 09:00");
    app.click("send");
    let SiteChange::EditSprint { to, .. } = sent(&fake) else {
        panic!("no edit");
    };
    assert_eq!(to.end, Some(at("2026-03-10 09:00")));
}

#[gpui_kit::test]
fn edit_with_theirs(cx: &mut TestAppContext) {
    let theirs = SprintForm {
        name: "Sprint 6".into(),
        goal: String::new(),
        start: Some(at("2026-03-02 09:00")),
        end: Some(at("2026-03-23 09:00")),
    };
    let changed = ChangeError::Changed {
        theirs: json!(theirs),
    };
    let refused = ChangeError::Refused {
        reason: "Not today".into(),
        fields: Vec::new(),
    };
    let (mut app, fake) = board(cx, vec![Err(changed), Err(refused), Ok(None)]);
    let planned = Sprint {
        start: Some(at("2026-03-02 09:00")),
        end: Some(at("2026-03-09 09:00")),
        ..sprint6()
    };
    // Room for both versions of every field.
    let large = gpui_kit::size(px(1200.), px(1600.));
    app.cx.simulate_window_resize(app.handle, large);
    save(&mut app, vec![planned]);
    from_menu(&mut app, 6, "Edit sprint…");
    app.click("send");
    app.click("use-theirs");
    // Their three weeks stay three weeks.
    fill_in(&mut app, "Start date", "2026-03-03 09:00");
    app.click("send");
    let Some(SiteChange::EditSprint { to, .. }) = fake.changes.lock().unwrap().pop() else {
        panic!("no edit");
    };
    assert_eq!(to.end, Some(at("2026-03-24 09:00")));
}

#[gpui_kit::test]
fn edit_a_closed_one(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, vec![Ok(None)]);
    let closed = reference(&sprint(4, false), "closed");
    store(&mut app, |store| {
        store.save_closed_sprints("10", &[closed]).unwrap()
    });
    act(&mut app, SprintAct::Edit(4));
    assert!(has_label(&mut app, "Goal") && !has_label(&mut app, "Start date"));
    fill_in(&mut app, "Name", "Sprint four");
    app.click("send");
    let SiteChange::EditSprint { from, to, .. } = sent(&fake) else {
        panic!("no edit");
    };
    assert_eq!(to.name, "Sprint four");
    assert!(from.start.is_some() && (from.start, from.end) == (to.start, to.end));
}

#[gpui_kit::test]
fn start_a_sprint(cx: &mut TestAppContext) {
    let refused = ChangeError::Refused {
        reason: "Parallel sprints are off".into(),
        fields: Vec::new(),
    };
    let (mut app, fake) = board(cx, vec![Err(refused), Ok(None)]);
    // An empty one can't start, and says why.
    assert!(is_disabled(&mut app, ("sprint-button", 6usize)));
    let why = "Start sprint Sprint 6. Add work items to this sprint first";
    assert!(has_label(&mut app, why));
    let area = area(&mut app);
    app.cx.update(|cx| {
        area.update(cx, |area, cx| {
            area.move_items(&[3], ListKind::Sprint(6), Spot::Top, cx)
        })
    });
    app.settle();
    click(&mut app, ("sprint-button", 6usize));
    let about = label(&mut app, "about").unwrap();
    assert!(about.contains("1 work item in this sprint."), "{about}");
    assert!(about.contains("Planned for 5 January"), "{about}");
    assert!(about.contains("Sprint 5 is still active."), "{about}");
    let before = Utc::now();
    app.click("send");
    assert!(
        label(&mut app, "trouble")
            .unwrap()
            .contains("Parallel sprints are off")
    );
    let SiteChange::StartSprint { id: 6, from, to } = sent(&fake) else {
        panic!("no start");
    };
    // From now, as long as it was planned.
    assert_eq!(from.start, sprint6().start);
    let start = to.start.unwrap();
    assert!((before - start).abs() < TimeDelta::minutes(1));
    assert_eq!((to.end.unwrap() - start).num_days(), 11);
    app.click("send");
    // Then the board opens.
    let area = crate::board::tests::area(&mut app);
    assert!(app.cx.read(|cx| area.read(cx).board().is_some()));
    assert!(is_on_screen(&mut app, ("sprint-button", 5usize)));
}

fn in_sprint(id: u64, status: usize) -> WorkItem {
    item(id, status, json!({SPRINT: within(5)}))
}

#[gpui_kit::test]
fn complete(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, vec![Ok(None), Ok(None), Ok(Some("8".into()))]);
    let sprints = || vec![sprint5(), sprint6(), sprint(7, false)];
    save(&mut app, sprints());
    let open_to = |fake: &Fake| match sent(fake) {
        SiteChange::CompleteSprint {
            id,
            board,
            last,
            open,
            to,
        } => {
            assert_eq!((id, &*board, &*open), (5, "10", &[1][..]));
            assert_eq!(last, [DONE.to_string()]);
            to
        }
        _ => panic!("not completed"),
    };
    click(&mut app, ("sprint-button", 5usize));
    assert_eq!(
        label(&mut app, "about").unwrap(),
        "1 work item done, 1 open."
    );
    // The next sprint, unless someone chooses something else.
    app.click("send");
    assert!(open_to(&fake) == OpenWork::Sprint(6));
    assert!(is_on_screen(&mut app, "view-sprint-report"));

    // From the board too, with another choice.
    app.click("tab-board");
    click(&mut app, ("sprint-button", 5usize));
    choose(&mut app, "Move open work items to", "Backlog");
    app.click("send");
    assert!(open_to(&fake) == OpenWork::Backlog);

    click(&mut app, ("sprint-button", 5usize));
    choose(&mut app, "Move open work items to", "New sprint");
    app.click("send");
    let new = SprintForm {
        name: "Sprint 8".into(),
        ..SprintForm::default()
    };
    assert!(open_to(&fake) == OpenWork::New(new));
}

#[gpui_kit::test]
fn complete_without_open_work(cx: &mut TestAppContext) {
    let items = vec![in_sprint(1, DONE), in_sprint(2, DONE)];
    let (mut app, fake) = board_with(cx, vec![sprint5(), sprint6()], Some(items), vec![Ok(None)]);
    click(&mut app, ("sprint-button", 5usize));
    assert_eq!(label(&mut app, "about").unwrap(), "2 work items done.");
    assert!(!has_label(&mut app, "Move open work items to"));
    app.click("send");
    let change = sent(&fake);
    assert!(
        matches!(change, SiteChange::CompleteSprint { open, to: OpenWork::Backlog, .. }
        if open.is_empty())
    );
    app.wait(std::time::Duration::from_millis(500));
    app.click("view-sprint-report");
    let shell = app.shell();
    assert!(app.cx.read(|cx| shell.read(cx).screens.is_report()));
}

#[gpui_kit::test]
fn complete_with_open_sub_tasks(cx: &mut TestAppContext) {
    let items = vec![
        in_sprint(1, DONE),
        subtask(2, 1, DOING),
        in_sprint(3, DONE),
        subtask(4, 3, DONE),
    ];
    let (mut app, _) = board_with(cx, vec![sprint5()], Some(items), Vec::new());
    click(&mut app, ("sprint-button", 5usize));
    let why = "These work items are done, but have open sub-tasks. Finish those first.";
    assert_eq!(label(&mut app, "stopped").unwrap(), why);
    assert!(!is_on_screen(&mut app, "send") && !is_on_screen(&mut app, "first-AB-3"));
    app.click("first-AB-1");
    let shell = app.shell();
    let open = app.cx.read(|cx| shell.read(cx).panel().read(cx).item());
    assert_eq!(open, Some(1));
}

#[gpui_kit::test]
fn completed_halfway(cx: &mut TestAppContext) {
    let (mut app, _) = board(cx, Vec::new());
    let change = SiteChange::CompleteSprint {
        id: 5,
        board: "10".into(),
        last: vec![DONE.to_string()],
        open: vec![1, 3, 4],
        to: OpenWork::Sprint(6),
    };
    let add = |app: &mut TestApp, stuck: Option<Stuck>| {
        store(app, |store| {
            for row in store.unfinished().unwrap() {
                store.drop_unfinished(row.id).unwrap();
            }
            store.add_unfinished(&change, stuck.as_ref()).unwrap()
        })
    };
    let line = |row: i64| SharedString::from(format!("releasing-{row}"));
    // Closed just before Jirst stopped.
    store(&mut app, |store| {
        let closed = reference(&sprint5(), "closed");
        store.save_references(&[closed]).unwrap();
    });
    let row = add(&mut app, None);
    app.restart();
    let says = "Moving 3 work items to Sprint 6…";
    assert_eq!(label(&mut app, line(row)).unwrap(), says);
    assert!(!is_on_screen(&mut app, "release-anyway"));

    let reason = "That sprint is gone.".into();
    let row = add(&mut app, Some(Stuck::Refused { reason }));
    news(&mut app, SyncEvent::ReferencesChanged);
    let says = "Sprint 5 is completed, but its open work isn't in Sprint 6 yet. That sprint is \
                gone.";
    assert_eq!(label(&mut app, line(row)).unwrap(), says);
    assert!(has_label(&mut app, "Leave in backlog"));
    // Nor when Jirst doesn't know that one any more.
    store(&mut app, |store| {
        let closed = reference(&sprint5(), "closed");
        store
            .replace_references(RefKind::Sprint, &[closed])
            .unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    let says = "Sprint 5 is completed, but its open work isn't moved yet. That sprint is gone.";
    assert_eq!(label(&mut app, line(row)).unwrap(), says);
    store(&mut app, |store| {
        store
            .save_references(&[reference(&sprint6(), "future")])
            .unwrap();
    });

    // The answer to closing never came.
    store(&mut app, |store| {
        let active = reference(&sprint5(), "active");
        store.save_references(&[active]).unwrap();
    });
    let row = add(&mut app, Some(Stuck::NotCompleted));
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(
        label(&mut app, line(row)).unwrap(),
        "Sprint 5 wasn't completed."
    );
    let fake = Fake::default();
    fake.changing.lock().unwrap().push_back(Ok(None));
    let fake = jira(&mut app, fake);
    app.click("release-anyway");
    assert_eq!(*fake.went_on.lock().unwrap(), [row]);
    click_label(&mut app, "Leave active");
    assert!(!is_on_screen(&mut app, line(row)));

    // Someone deletes it in Jira.
    let row = add(&mut app, Some(Stuck::NotCompleted));
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(is_on_screen(&mut app, line(row)));
    save(&mut app, vec![sprint6()]);
    assert!(!is_on_screen(&mut app, line(row)));
    let left = store(&mut app, |store| store.unfinished().unwrap().len());
    assert_eq!(left, 0);
}

#[gpui_kit::test]
fn edits_first(cx: &mut TestAppContext) {
    let refused = ChangeError::EditsFirst { items: vec![1] };
    let (mut app, _) = board(cx, vec![Err(refused)]);
    let change = || Change::Field {
        field: "summary".into(),
        name: "Summary".into(),
        from: json!("Old"),
        to: json!("New"),
    };
    store(&mut app, |store| {
        store.add_edit(1, change(), Utc::now()).unwrap();
        store.add_edit(2, change(), Utc::now()).unwrap();
        // This one isn't in the sprint.
        store.add_edit(4, change(), Utc::now()).unwrap();
    });
    news(&mut app, changed(&[1, 2, 4]));
    click(&mut app, ("sprint-button", 5usize));
    // Before Jira answers.
    let said = app.window(|window, cx| {
        window.click("send", cx);
        window.render_frame(cx);
        let waiting = window.try_find("waiting");
        waiting.and_then(|it| Some(it.label()?.to_string()))
    });
    assert_eq!(said.unwrap(), "Waiting for 2 changes to reach Jira…");
    app.settle();
    assert!(!is_on_screen(&mut app, "waiting"));
    assert!(is_on_screen(&mut app, "first-AB-1"));
}

#[gpui_kit::test]
fn on_other_boards(cx: &mut TestAppContext) {
    let (mut app, _) = board(cx, Vec::new());
    // The filter of this board leaves work item 1 out.
    store(&mut app, |store| {
        let settings = BoardSettings {
            filter: Some("status = Done ORDER BY Rank".into()),
            ..scrum()
        };
        store.save_board(&settings, &[]).unwrap();
    });
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    assert!(said(&mut app, "Sprint 5, 1 work item"));
    click(&mut app, ("sprint-button", 5usize));
    let about = label(&mut app, "about").unwrap();
    let says = "Work of other boards in this sprint goes to the backlog.";
    assert!(about.contains(says), "{about}");
}

#[gpui_kit::test]
fn delete(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, vec![Ok(None)]);
    from_menu(&mut app, 5, "Delete sprint…");
    assert!(has_label(&mut app, "Delete Sprint 5?"));
    let about = "Its 2 work items go to the backlog. This can't be undone.";
    assert_eq!(label(&mut app, "about").unwrap(), about);
    app.click("send");
    assert!(sent(&fake) == SiteChange::DeleteSprint { id: 5 });
}

#[gpui_kit::test]
fn move_a_sprint(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, (0..4).map(|_| Ok(None)).collect());
    let mut all = vec![sprint5()];
    all.extend((6..=9).map(|id| sprint(id, false)));
    save(&mut app, all);
    // Room for all of them, and a menu below the last one.
    let large = gpui_kit::size(px(1200.), px(1600.));
    app.cx.simulate_window_resize(app.handle, large);
    let moves = |app: &mut TestApp, id| {
        let all = in_menu(app, id).into_iter();
        all.filter(|it| it.starts_with("Move")).collect::<Vec<_>>()
    };
    assert!(moves(&mut app, 5).is_empty());
    assert_eq!(
        moves(&mut app, 6),
        ["Move sprint down", "Move sprint to bottom"]
    );
    assert_eq!(moves(&mut app, 9), ["Move sprint up", "Move sprint to top"]);
    for (id, label, expected) in [
        (8, "Move sprint up", &[7][..]),
        (8, "Move sprint to top", &[7, 6]),
        (7, "Move sprint down", &[8]),
        (7, "Move sprint to bottom", &[8, 9]),
    ] {
        from_menu(&mut app, id, label);
        let SiteChange::MoveSprint { swaps, .. } = sent(&fake) else {
            panic!("not moved");
        };
        assert_eq!(swaps, expected, "{label}");
    }
    click(&mut app, ("sprint-menu", 7usize));
    assert!(said(&mut app, "Moves on every board that has it"));
}

#[gpui_kit::test]
fn workload(cx: &mut TestAppContext) {
    let of = |id: u64, points: f64, who: Value| {
        let mut fields = json!({SPRINT: within(5), POINTS: points});
        fields["assignee"] = who["assignee"].clone();
        item(id, TO_DO, fields)
    };
    let items = vec![
        of(1, 8., person("kim", "Kim")),
        of(2, 5., person("kim", "Kim")),
        of(3, 2., person("lee", "Lee")),
        of(4, 1., json!({})),
    ];
    let (mut app, _) = board_with(cx, vec![sprint5()], Some(items), Vec::new());
    let all = [
        "Kim: 2 work items, 13 points",
        "Lee: 1 work item, 2 points",
        "Unassigned: 1 work item, 1 point",
    ];
    for text in all {
        assert!(has_label(&mut app, text), "{text}");
    }
    from_menu(&mut app, 5, "Workload");
    assert_eq!(label(&mut app, ("load", 0usize)).unwrap(), all[0]);
    assert_eq!(
        label(&mut app, "load-total").unwrap(),
        "Total: 4 work items, 16 points"
    );
}

#[gpui_kit::test]
fn may_not(cx: &mut TestAppContext) {
    let (mut app, _) = board(cx, Vec::new());
    store(&mut app, |store| {
        know_forms(store, "1", story(), &may_create())
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(!is_on_screen(&mut app, "create-sprint"));
    assert!(!is_on_screen(&mut app, ("sprint-button", 5usize)));
    assert_eq!(in_menu(&mut app, 5), ["Workload", "Burndown chart"]);
}

#[gpui_kit::test]
fn without_a_connection(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, Vec::new());
    news(&mut app, SyncEvent::Offline);
    assert!(is_disabled(&mut app, "create-sprint"));
    let why = format!("Complete sprint Sprint 5. {OFFLINE}");
    assert!(has_label(&mut app, &why));
    click(&mut app, ("sprint-menu", 5usize));
    assert!(said(&mut app, OFFLINE));
    press(&mut app, "escape");
    act(&mut app, SprintAct::Create);
    assert!(fake.changes.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn an_empty_board(cx: &mut TestAppContext) {
    // Its space says what someone may do there.
    let (mut app, fake) = board_with(cx, Vec::new(), Some(Vec::new()), vec![Ok(None)]);
    app.click("create-sprint");
    let SiteChange::CreateSprint { sprint, .. } = sent(&fake) else {
        panic!("no new sprint");
    };
    assert_eq!(sprint.name, "AB Sprint 1");
}

#[gpui_kit::test]
fn from_the_palette(cx: &mut TestAppContext) {
    let (mut app, fake) = board(cx, vec![Ok(None), Ok(None)]);
    let closed = [3, 4].map(|id| {
        let mut closed = reference(&sprint(id, false), "closed");
        closed.json["completeDate"] = json!(format!("2026-01-0{id}T09:00:00Z"));
        closed
    });
    store(&mut app, |store| {
        store.save_closed_sprints("10", &closed).unwrap()
    });
    let look_for = |app: &mut TestApp, text: &str| {
        press(app, "secondary-k");
        type_text(app, text);
    };
    look_for(&mut app, "create sprint");
    press(&mut app, "enter");
    assert!(matches!(sent(&fake), SiteChange::CreateSprint { .. }));

    look_for(&mut app, "sprints of this");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Sprint 5, Active"));
    assert!(has_label(&mut app, "Sprint 3, Completed"));
    type_text(&mut app, "sprint 4");
    press(&mut app, "enter");
    for label in ["Reopen in browser", "Sprint report", "Edit sprint…"] {
        assert!(has_label(&mut app, label), "{label}");
    }
    type_text(&mut app, "reopen");
    press(&mut app, "enter");
    let url = app.cx.opened_url().unwrap();
    assert!(url.contains("rapidView=10") && url.ends_with("sprint=4"));

    act(&mut app, SprintAct::Delete(4));
    app.click("send");
    assert!(sent(&fake) == SiteChange::DeleteSprint { id: 4 });
}
