//! The stand-up, and the board that fills the window.

use super::*;
use crate::board::standup::Choices;

fn work() -> Vec<WorkItem> {
    vec![
        item(1, TO_DO, person("b", "Bo")),
        item(2, DOING, person("a", "Ann")),
        item(3, DONE, person("a", "Ann")),
        item(4, TO_DO, json!({})),
        item(5, TO_DO, person("c", "Cy")),
    ]
}

/// What a screen reader hears for everyone in the list, in order.
fn speakers(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let is_speaker = |it: &ElementSnapshot| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with("speaker-"))
        };
        let all = window.elements().into_iter().filter(is_speaker);
        all.map(|it| it.label().unwrap().to_string()).collect()
    })
}

/// Only their names, with a star after who had their turn.
fn names(app: &mut TestApp) -> Vec<String> {
    let all = speakers(app).into_iter().map(|label| {
        let star = if label.contains("had their turn") {
            "*"
        } else {
            ""
        };
        format!("{}{star}", label.split(':').next().unwrap())
    });
    all.collect()
}

fn begin(app: &mut TestApp) {
    app.click("more-actions");
    click_label(app, "Start stand-up");
}

fn time(app: &mut TestApp) -> String {
    app.window(|window, _| {
        let time = window.find("time").label().unwrap().to_string();
        time.strip_prefix("Time left: ").unwrap().into()
    })
}

fn about(app: &mut TestApp) -> String {
    app.window(|window, _| window.find("about-time").label().unwrap().to_string())
}

fn assign(app: &mut TestApp, id: u64, status: usize, to: Value) {
    let mut item = item(id, status, to);
    item.updated += TimeDelta::seconds(9);
    store(app, |store| store.save_work_items(&[item]).unwrap());
    news(app, changed(&[id]));
}

/// How often it rang since.
fn bells(app: &mut TestApp) -> Rc<RefCell<usize>> {
    let bells = Rc::new(RefCell::new(0));
    let (area, heard) = (area(app), bells.clone());
    app.cx.update(|cx| {
        cx.subscribe(&area, move |_, event: &BoardEvent, _| {
            *heard.borrow_mut() += usize::from(matches!(event, BoardEvent::Bell));
        })
        .detach();
    });
    bells
}

thread_local! {
    static AHEAD: Cell<TimeDelta> = const { Cell::new(TimeDelta::zero()) };
}

/// The clock of the computer stands still, until [`pass`].
fn hold_clock(app: &mut TestApp) {
    AHEAD.set(TimeDelta::zero());
    area(app).update(app.cx, |area, _| {
        area.clock = || "2026-01-05T09:00:00Z".parse::<DateTime<Utc>>().unwrap() + AHEAD.get();
    });
}

fn pass(app: &mut TestApp, seconds: i64) {
    for _ in 0..seconds {
        AHEAD.set(AHEAD.get() + TimeDelta::seconds(1));
        app.wait(Duration::from_secs(1));
    }
}

#[gpui_kit::test]
fn people(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    change_view(&mut app, |view| view.filters.text = "nothing".into());
    begin(&mut app);
    assert_eq!(
        speakers(&mut app),
        [
            "Ann: 0 to do, 1 in progress, 1 done",
            "Bo: 1 to do, 0 in progress, 0 done",
            "Cy: 1 to do, 0 in progress, 0 done",
            "Unassigned: 1 to do, 0 in progress, 0 done",
        ]
    );
    // Someone picks up a card, and joins before "Unassigned".
    app.click("speaker-");
    assign(&mut app, 4, TO_DO, person("0", "Aart"));
    assert_eq!(names(&mut app), ["Ann", "Bo", "Cy", "Aart", "Unassigned"]);
    // Whoever has nothing left keeps their place.
    assign(&mut app, 1, TO_DO, person("a", "Ann"));
    assert_eq!(
        speakers(&mut app)[..2],
        [
            "Ann: 1 to do, 1 in progress, 1 done",
            "Bo: 0 to do, 0 in progress, 0 done"
        ]
    );
}

#[gpui_kit::test]
fn nobody_to_stand_up(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![]);
    let area = area(&mut app);
    app.cx
        .read(|cx| assert_eq!(area.read(cx).has_standup(), None));
}

#[gpui_kit::test]
fn choose(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    let before = Filters {
        text: "ab-".into(),
        work_types: vec!["Story".into()],
        ..Filters::default()
    };
    let filters = before.clone();
    change_view(&mut app, |view| view.filters = filters);
    begin(&mut app);
    // Nothing changes until it is someone's turn.
    assert!(view(&mut app).filters == before);
    app.click("speaker-a");
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![3]]);
    app.click("speaker-");
    assert_eq!(cards(&mut app), [vec![4], vec![], vec![]]);
    // News from Jira and another choice of this person don't bring the filters back early.
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    change_view(&mut app, |view| {
        view.collapsed_columns = vec!["Done".into()]
    });
    assert_eq!(cards(&mut app), [vec![4], vec![], vec![]]);
    // It goes on after a look at another board.
    open_board(&mut app, "20");
    assert!(!is_on_screen(&mut app, "standup"));
    open_board(&mut app, "10");
    assert_eq!(cards(&mut app), [vec![4], vec![], vec![]]);
    app.click("end-standup");
    assert!(!is_on_screen(&mut app, "standup"));
    assert!(view(&mut app).filters == before);
    assert_eq!(view(&mut app).collapsed_columns, ["Done"]);

    // Also when Jirst stops halfway.
    begin(&mut app);
    app.click("speaker-a");
    app.restart();
    assert!(!is_on_screen(&mut app, "standup"));
    assert!(view(&mut app).filters == before);
}

#[gpui_kit::test]
fn timer(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    hold_clock(&mut app);
    let bells = bells(&mut app);
    begin(&mut app);
    assert_eq!(time(&mut app), "2:00");
    pass(&mut app, 3);
    assert_eq!(time(&mut app), "2:00");

    // Without anyone on, the first one is.
    app.click("play");
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![3]]);
    pass(&mut app, 5);
    assert_eq!(time(&mut app), "1:55");
    app.click("play");
    pass(&mut app, 5);
    assert_eq!(
        (time(&mut app), about(&mut app)),
        ("1:55".into(), "Paused".into())
    );
    app.click("play");
    pass(&mut app, 1);
    assert_eq!(time(&mut app), "1:54");
    app.click("stop");
    pass(&mut app, 1);
    assert_eq!(time(&mut app), "2:00");

    app.click("play");
    pass(&mut app, 119);
    assert_eq!((time(&mut app), *bells.borrow()), ("0:01".into(), 0));
    pass(&mut app, 1);
    assert_eq!(time(&mut app), "0:00");
    assert_eq!(about(&mut app), "Time is up");
    pass(&mut app, 9);
    assert_eq!(*bells.borrow(), 1);
    // It is still their turn.
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![3]]);

    // The next one has two minutes at once. Then the computer sleeps for an hour.
    app.click("next-person");
    assert_eq!(time(&mut app), "2:00");
    pass(&mut app, 1);
    assert_eq!(time(&mut app), "1:59");
    AHEAD.set(AHEAD.get() + TimeDelta::hours(1));
    pass(&mut app, 1);
    assert_eq!((time(&mut app), *bells.borrow()), ("0:00".into(), 2));

    // After a pause the next one waits for "Play".
    app.click("play");
    app.click("play");
    app.click("next-person");
    pass(&mut app, 2);
    assert_eq!(time(&mut app), "2:00");

    // It rings on another screen too, but not without sound.
    app.click("play");
    open_board(&mut app, "20");
    pass(&mut app, 120);
    assert_eq!(*bells.borrow(), 3);
    open_board(&mut app, "10");
    app.click("mute");
    app.click("play");
    pass(&mut app, 120);
    assert_eq!((about(&mut app), *bells.borrow()), ("Time is up".into(), 3));
    // And nothing goes on after the end.
    app.click("play");
    app.click("end-standup");
    pass(&mut app, 121);
}

#[gpui_kit::test]
fn done(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    begin(&mut app);
    app.click("speaker-b");
    assert_eq!(names(&mut app), ["Ann", "Bo", "Cy", "Unassigned"]);
    // The same one again changes nothing.
    app.click("speaker-b");
    assert_eq!(names(&mut app), ["Ann", "Bo", "Cy", "Unassigned"]);
    app.click("next-person");
    assert_eq!(names(&mut app), ["Ann", "Bo*", "Cy", "Unassigned"]);
    assert_eq!(cards(&mut app)[TO_DO], [5]);
    app.click("next-person");
    app.click("next-person");
    // After the last one comes who was passed over.
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![3]]);
    assert_eq!(names(&mut app), ["Ann", "Bo*", "Cy*", "Unassigned*"]);
    app.click("next-person");
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![3]]);

    // On the board these go to another column.
    app.click("clear-filters");
    let area = area(&mut app);
    area.update(app.cx, |area, cx| area.select(Some(1), cx));
    app.window(|window, cx| area.read(cx).focus.clone().focus(window, cx));
    press(&mut app, "n");
    app.cx.read(|cx| assert_eq!(area.read(cx).selected(), [2]));
    press(&mut app, "p");
    app.cx.read(|cx| assert_eq!(area.read(cx).selected(), [1]));
    assert_eq!(names(&mut app), ["Ann", "Bo*", "Cy*", "Unassigned*"]);
}

#[gpui_kit::test]
fn leave_out(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    begin(&mut app);
    app.click("leave-b");
    assert_eq!(names(&mut app), ["Ann", "Cy", "Unassigned", "Bo"]);
    app.click("next-person");
    app.click("next-person");
    assert_eq!(cards(&mut app)[TO_DO], [5]);
    // Back in their own place.
    click_label(&mut app, "Add to stand-up: Bo");
    assert_eq!(names(&mut app), ["Ann*", "Bo", "Cy", "Unassigned"]);
    // It is their turn, and they aren't here. They didn't have it.
    app.click("leave-c");
    assert_eq!(names(&mut app), ["Ann*", "Bo", "Unassigned", "Cy"]);
    assert_eq!(cards(&mut app)[TO_DO], [4]);
    // Whoever is chosen is here after all.
    app.click("speaker-c");
    assert_eq!(names(&mut app), ["Ann*", "Bo", "Cy", "Unassigned*"]);
    for id in ["leave-c", "leave-b"] {
        app.click(id);
    }
    // Nobody is left, so everything shows, and there is nobody to run the time for.
    assert_eq!(cards(&mut app), [vec![1, 4, 5], vec![2], vec![3]]);
    app.click("play");
    assert_eq!(about(&mut app), "2 minutes each");
}

/// The one whose turn it is, is in view, and a work item leaves room for the columns.
#[gpui_kit::test]
fn many_people(cx: &mut TestAppContext) {
    let items = (10..60).map(|id| item(id, TO_DO, person(&id.to_string(), &format!("P{id}"))));
    let mut app = start(cx, settings("10"), items.collect());
    begin(&mut app);
    for _ in 0..30 {
        app.click("next-person");
    }
    app.window(|window, _| {
        let row = window.find("speaker-39");
        assert!(row.visible(), "{:?}", row.bounds());
        assert!(row.bounds().bottom() < window.find("end-standup").bounds().top());
    });
    app.click("card-AB-39");
    let shell = app.shell();
    app.window(|window, cx| {
        let covers = shell.read(cx).panel_covers(window, cx);
        let columns = window.try_find("board").map(|it| it.bounds().size.width);
        assert!(covers || columns.unwrap() >= px(279.), "{columns:?}");
    });
}

#[gpui_kit::test]
fn customize(cx: &mut TestAppContext) {
    let mut items = work();
    items.extend((10..30).map(|id| item(id, TO_DO, person(&id.to_string(), &format!("P{id}")))));
    let mut app = start(cx, settings("10"), items);
    begin(&mut app);
    let by_name = names(&mut app);
    let height = |app: &mut TestApp| {
        app.window(|window, _| f32::from(window.find("speaker-a").bounds().size.height))
    };
    assert_eq!(height(&mut app), 48.);
    assert!(is_on_screen(&mut app, "time"));
    for name in [
        "Compact list",
        "Timer",
        "Shuffle at the start",
        "Sound when time is up",
    ] {
        app.click("customize-standup");
        click_label(&mut app, name);
    }
    assert_eq!(height(&mut app), 32.);
    assert!(!is_on_screen(&mut app, "time"));
    // Not in the middle of one.
    assert_eq!(names(&mut app), by_name);

    app.restart();
    let area = area(&mut app);
    let now = app.cx.read(|cx| area.read(cx).standup_choices);
    let expected = Choices {
        compact: true,
        timer: false,
        shuffle: true,
        sound: false,
    };
    assert_eq!(now, expected);
    begin(&mut app);
    let mut shuffled = names(&mut app);
    assert_ne!(shuffled, by_name);
    assert_eq!(shuffled.last().unwrap(), "Unassigned");
    shuffled.sort();
    let mut by_name = by_name;
    by_name.sort();
    assert_eq!(shuffled, by_name);
}

#[gpui_kit::test]
fn reduced_motion(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    hold_clock(&mut app);
    begin(&mut app);
    app.click("play");
    pass(&mut app, 60);
    let ring = |app: &mut TestApp| {
        app.window(|window, _| window.find("time").numeric_value().unwrap() as i64)
    };
    assert_eq!(ring(&mut app), 50);
    app.cx.update(|cx| cx.set_reduce_motion(true));
    assert_eq!((ring(&mut app), time(&mut app)), (100, "1:00".into()));
    pass(&mut app, 1);
    assert_eq!((ring(&mut app), time(&mut app)), (100, "0:59".into()));
}

#[gpui_kit::test]
fn full_screen(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), work());
    let around = |app: &mut TestApp| ["boards", "search"].map(|id| is_on_screen(app, id));
    app.click("full-screen");
    assert_eq!(around(&mut app), [false, false]);

    // Escape first closes what is open. A selection isn't.
    app.click("card-AB-1");
    app.click("view-settings");
    press(&mut app, "escape");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "settings-panel"));
    assert_eq!(around(&mut app), [false, false]);
    press(&mut app, "escape");
    assert_eq!(around(&mut app), [true, true]);

    // From the palette, with the keyboard in what goes away.
    app.click("board-spaces-10");
    let run = |app: &mut TestApp, name: &str| {
        press(app, "secondary-k");
        type_text(app, name);
        press(app, "enter");
    };
    run(&mut app, "enter full screen");
    assert_eq!(around(&mut app), [false, false]);
    press(&mut app, "j");
    assert!(area_selected(&mut app).is_some());
    run(&mut app, "exit full screen");
    assert_eq!(around(&mut app), [true, true]);

    // The button that had the keyboard goes away.
    app.click("search");
    type_text(&mut app, "enter full screen");
    press(&mut app, "enter");
    assert_eq!(around(&mut app), [false, false]);
    press(&mut app, "escape");
    assert_eq!(around(&mut app), [true, true]);

    // The panel of the board doesn't count on another screen.
    app.click("view-settings");
    assert!(is_on_screen(&mut app, "settings-panel"));
    app.click("tab-timeline");
    assert!(!is_on_screen(&mut app, "settings-panel"));
    app.click("full-screen");
    assert_eq!(around(&mut app), [false, false]);
    press(&mut app, "escape");
    assert_eq!(around(&mut app), [true, true]);
    app.click("tab-board");

    // Asking for the sidebar gives it, whether it was hidden or not.
    for is_hidden in [false, true] {
        if is_hidden {
            app.click("toggle-sidebar");
        }
        app.click("full-screen");
        press(&mut app, "[");
        assert_eq!(around(&mut app), [true, true], "{is_hidden}");
    }

    // A board without cards has a way back too.
    app.click("full-screen");
    open_board(&mut app, "20");
    assert_eq!(around(&mut app), [false, false]);
    app.click("full-screen");
    assert_eq!(around(&mut app), [true, true]);

    // It is over after a restart.
    app.click("board-spaces-10");
    app.click("full-screen");
    app.restart();
    assert_eq!(around(&mut app), [true, true]);

    run(&mut app, "start stand-up");
    assert!(is_on_screen(&mut app, "standup"));
    run(&mut app, "end stand-up");
    assert!(!is_on_screen(&mut app, "standup"));
}

fn area_selected(app: &mut TestApp) -> Option<u64> {
    let area = area(app);
    app.cx.read(|cx| area.read(cx).selected().last().copied())
}
