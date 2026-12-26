//! "Format rules".

use chrono::{Days, NaiveDate};
use gpui_kit::point;

use super::*;
use jirst_core::{
    board::CardColour,
    format::{Day, FormatRule, When},
    query::Choice,
};

const RED: usize = 0;

fn today() -> NaiveDate {
    Utc::now().date_naive()
}

/// Work item 1 was due three days ago, 2 has a higher priority and 3 is Kim's.
fn three() -> Vec<WorkItem> {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    let late = (today() - Days::new(3)).to_string();
    vec![
        item(
            1,
            TO_DO,
            json!({"summary": "Late", "duedate": late, "priority": null}),
        ),
        item(
            2,
            TO_DO,
            json!({"summary": "First", "priority": {"id": "1", "name": "Hoogst"}}),
        ),
        item(
            3,
            TO_DO,
            json!({"summary": "Hers", "assignee": kim, "priority": null}),
        ),
    ]
}

fn open_rules(app: &mut TestApp) {
    menu(app, "Format rules");
    assert!(is_on_screen(app, "format-panel"));
}

/// Chooses a field for the open rule.
fn choose_field(app: &mut TestApp, name: &str) {
    app.click("rule-field");
    choose(app, name);
}

/// Searches in the open list and takes the first one.
fn choose(app: &mut TestApp, text: &str) {
    type_text(app, text);
    press(app, "enter");
}

fn choose_label(app: &mut TestApp, button: &'static str, label: &str) {
    app.click(button);
    click_label(app, label);
}

fn save(app: &mut TestApp) {
    app.click("save-rule");
    frames(app);
}

fn rules(app: &mut TestApp) -> Vec<FormatRule> {
    let list = view(app);
    app.cx.read(|cx| list.read(cx).format.rules.clone())
}

/// What a screen reader says about the colours of a row: of the whole row, and of its cells.
fn colours(app: &mut TestApp, row: usize) -> Vec<String> {
    let list = view(app);
    app.cx.read(|cx| {
        let table = list.read(cx).table.read(cx);
        let columns = table.fields(cx).len();
        let words = (1..=columns).filter_map(|column| table.colour_words(row, column, cx));
        words.collect()
    })
}

fn rule(colour: CardColour, whole_row: bool, field: &str, when: When) -> FormatRule {
    let field = field.into();
    FormatRule {
        colour,
        whole_row,
        field,
        when,
    }
}

fn set(app: &mut TestApp, rules: Vec<FormatRule>) {
    let list = view(app);
    app.window(|_, cx| {
        list.update(cx, |list, cx| {
            list.format.rules = rules;
            list.save_formats(cx);
        });
    });
    app.settle();
}

fn late(colour: CardColour) -> FormatRule {
    rule(colour, true, "duedate", When::Before(Day::Today(0)))
}

#[gpui_kit::test]
fn add_change_remove(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    open_rules(&mut app);
    app.click("add-rule");
    // Nothing is wrong until someone saves.
    assert!(!is_on_screen(&mut app, "rule-wrong"));
    save(&mut app);
    assert!(has_label(&mut app, "Choose a field"));
    choose_field(&mut app, "due date");
    // The usual condition for a date is there already.
    assert!(has_label(&mut app, "Condition: Is before"));
    assert!(has_label(&mut app, "Day: Today"));
    assert_eq!(colours(&mut app, 0), [""; 0]);
    save(&mut app);
    assert!(rules(&mut app) == [late(CardColour::ALL[RED])]);
    assert!(has_label(&mut app, "Red row: Due date is before today"));
    assert_eq!(colours(&mut app, 0), ["Row colour: Red"]);
    assert_eq!(colours(&mut app, 1), [""; 0]);

    // One cell, of someone in particular or nobody.
    app.click("add-rule");
    app.click("one-cell");
    choose_field(&mut app, "assignee");
    save(&mut app);
    assert!(has_label(&mut app, "Choose what it has to be"));
    app.click("open");
    choose(&mut app, "unassigned");
    press(&mut app, "escape");
    // One at a time.
    assert!(!is_on_screen(&mut app, "add-rule"));
    save(&mut app);
    assert!(has_label(&mut app, "Orange cell: Assignee is unassigned"));
    assert_eq!(colours(&mut app, 0), ["Row colour: Red"]);
    assert_eq!(colours(&mut app, 1), ["Cell colour: Orange"]);
    assert_eq!(colours(&mut app, 2), [""; 0]);

    // Another condition of the same kind keeps the day.
    app.window(|window, cx| window.click(("change-rule", 0usize), cx));
    app.settle();
    choose_label(&mut app, "rule-day", "Days ago");
    choose_label(&mut app, "rule-condition", "Is after");
    app.click("line");
    press(&mut app, "secondary-a");
    type_text(&mut app, "1.5");
    save(&mut app);
    let wrong = "Enter a whole number of days, such as 7";
    assert!(has_label(&mut app, wrong));
    press(&mut app, "secondary-a");
    type_text(&mut app, "4");
    assert!(!has_label(&mut app, wrong));
    // Enter saves it too.
    press(&mut app, "enter");
    assert!(rules(&mut app)[0].when == When::After(Day::Today(-4)));
    assert!(has_label(&mut app, "Red row: Due date is after 4 days ago"));
    assert_eq!(colours(&mut app, 0), ["Row colour: Red"]);

    // Escape leaves a rule as it was, and then closes the panel.
    app.window(|window, cx| window.click(("change-rule", 1usize), cx));
    app.settle();
    app.click("whole-row");
    press(&mut app, "escape");
    assert!(!rules(&mut app)[1].whole_row);
    assert!(is_on_screen(&mut app, "format-panel"));

    app.window(|window, cx| window.click(("more-rule", 0usize), cx));
    app.settle();
    click_label(&mut app, "Delete");
    assert_eq!(rules(&mut app).len(), 1);
    assert_eq!(colours(&mut app, 0), ["Cell colour: Orange"]);
    app.click("undo-rule");
    assert_eq!(rules(&mut app).len(), 2);
    assert_eq!(colours(&mut app, 0), ["Row colour: Red"]);
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "format-panel"));
}

#[gpui_kit::test]
fn order(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    let unassigned = When::Is(vec![None]);
    let all = [
        late(CardColour::Yellow),
        rule(CardColour::Green, false, "duedate", When::Filled),
        rule(CardColour::Blue, true, "assignee", unassigned),
    ];
    set(&mut app, all.to_vec());
    open_rules(&mut app);
    assert!(has_label(
        &mut app,
        "The first rule that fits gives the colour."
    ));
    let yellow = ["Row colour: Yellow"];
    let both = ["Row colour: Yellow", "Cell colour: Green"];
    assert_eq!(colours(&mut app, 0), yellow);
    for (label, at, wanted) in [("Move down", 0usize, &both[..]), ("Move up", 1, &yellow)] {
        app.window(|window, cx| window.click(("more-rule", at), cx));
        app.settle();
        click_label(&mut app, label);
        assert_eq!(colours(&mut app, 0), wanted);
    }

    let button = MouseButton::Left;
    for escape in [true, false] {
        let to = app.window(|window, cx| {
            let from = window.find(("rule-grip", 0usize)).bounds().center();
            let to = window.find(("rule", 2usize)).bounds();
            // On the last one, or below all of them.
            let past = if escape { px(-4.) } else { px(20.) };
            let to = point(from.x, to.bottom() + past);
            window.pointer_down(from, button, cx);
            window.pointer_move(from + point(px(0.), px(9.)), Some(button), cx);
            to
        });
        app.settle();
        // Past the second one, but not past the middle of the third.
        let between = app.window(|window, _| {
            let third = window.find(("rule", 2usize)).bounds();
            point(to.x, third.top() + px(4.))
        });
        app.window(|window, cx| window.pointer_move(between, Some(button), cx));
        app.settle();
        assert_eq!(rules(&mut app)[1].colour, CardColour::Yellow);
        app.window(|window, cx| window.pointer_move(to, Some(button), cx));
        app.settle();
        // The list follows before someone lets go.
        assert_eq!(
            colours(&mut app, 0),
            ["Row colour: Blue", "Cell colour: Green"]
        );
        if escape {
            press(&mut app, "escape");
        }
        app.window(|window, cx| window.pointer_up(to, button, cx));
        app.settle();
        frames(&mut app);
        let first = rules(&mut app)[0].colour;
        let wanted = if escape {
            CardColour::Yellow
        } else {
            CardColour::Green
        };
        assert_eq!(first, wanted);
    }
    app.restart();
    open(&mut app, list_of("1", Some("10"), None));
    assert_eq!(rules(&mut app)[2].colour, CardColour::Yellow);
}

#[gpui_kit::test]
fn after_a_restart(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    set(&mut app, vec![late(CardColour::Red)]);
    app.restart();
    open(&mut app, list_of("1", Some("10"), None));
    assert_eq!(colours(&mut app, 0), ["Row colour: Red"]);
    open_rules(&mut app);
    assert!(has_label(&mut app, "Only you see these rules"));
    // Another space has rules of its own.
    open(&mut app, list_of("5", Some("40"), None));
    assert!(rules(&mut app).is_empty());
}

#[gpui_kit::test]
fn rules_that_no_longer_fit(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    let gone = vec![Some(Choice {
        name: "Urgent".into(),
        ids: vec!["99".into()],
    })];
    let all = vec![
        rule(CardColour::Red, true, "customfield_77", When::Empty),
        rule(CardColour::Green, true, "priority", When::IsNot(gone)),
        rule(CardColour::Blue, false, "resolution", When::Is(vec![None])),
    ];
    set(&mut app, all);
    for row in 0..3 {
        assert_eq!(colours(&mut app, row), [""; 0]);
    }
    open_rules(&mut app);
    for text in [
        "Red row: A field is empty",
        "Green row: Priority is not Urgent",
        "Blue cell: Resolution is empty",
    ] {
        assert!(has_label(&mut app, text), "{text}");
    }
    for text in [
        "This field is gone or has changed",
        "\"Urgent\" is gone",
        "The list doesn't have this column now",
    ] {
        assert!(has_label(&mut app, text), "{text}");
    }
    // It asks for another field.
    app.window(|window, cx| window.click(("change-rule", 0usize), cx));
    app.settle();
    assert!(has_label(&mut app, "Field: Choose a field"));
}

/// A rule goes further than what is in view.
#[gpui_kit::test]
fn drag_scrolls(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    let mut all = vec![late(CardColour::Red); 20];
    all[0].colour = CardColour::Blue;
    set(&mut app, all);
    open_rules(&mut app);
    let top =
        |app: &mut TestApp| app.window(|window, _| window.find(("rule", 0usize)).bounds().top());
    let before = top(&mut app);
    let button = MouseButton::Left;
    let to = app.window(|window, cx| {
        let from = window.find(("rule-grip", 0usize)).bounds().center();
        let area = window.find("format-panel").bounds();
        window.pointer_down(from, button, cx);
        window.pointer_move(from + point(px(0.), px(9.)), Some(button), cx);
        point(from.x, area.bottom() - px(4.))
    });
    app.settle();
    assert_eq!(top(&mut app), before);
    let next = |app: &mut TestApp| {
        app.window(|window, cx| window.simulate_next_frame(cx));
        frames(app);
    };
    app.window(|window, cx| window.pointer_move(to, Some(button), cx));
    app.settle();
    next(&mut app);
    assert!(top(&mut app) < before);
    // It stays under the pointer, which doesn't move.
    let place = |app: &mut TestApp| {
        let all = rules(app);
        all.iter().position(|it| it.colour == CardColour::Blue)
    };
    let first = place(&mut app);
    for _ in 0..20 {
        next(&mut app);
    }
    assert!(place(&mut app) > first);
    app.window(|window, cx| window.pointer_up(to, button, cx));
    app.settle();
}

/// A rule can wait for something that nothing has yet.
#[gpui_kit::test]
fn values_that_nothing_has(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    open_rules(&mut app);
    for (field, value) in [("status", "Done"), ("assignee", "Aleksandra")] {
        app.click("add-rule");
        choose_field(&mut app, field);
        app.click("open");
        choose(&mut app, value);
        press(&mut app, "escape");
        save(&mut app);
    }
    assert!(has_label(&mut app, "Red row: Status is Done"));
    let me = with(&mut app, |shell, _, _| shell.session().account.clone());
    let me = Choice {
        name: me.display_name,
        ids: vec![me.account_id],
    };
    assert!(rules(&mut app)[1].when == When::Is(vec![Some(me)]));
}

/// Another list of the same space can change the rules while this one has its panel open.
#[gpui_kit::test]
fn changed_somewhere_else(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    let all = [CardColour::Red, CardColour::Green, CardColour::Blue].map(late);
    set(&mut app, all.to_vec());
    open_rules(&mut app);
    app.window(|window, cx| window.click(("change-rule", 1usize), cx));
    app.settle();
    let list = view(&mut app);
    let read = |app: &mut TestApp| {
        app.window(|_, cx| list.update(cx, |list, cx| list.read_again(cx)));
        app.settle();
    };
    // Nothing is different, so the rule stays open.
    read(&mut app);
    assert!(is_on_screen(&mut app, "save-rule"));
    let rest = serde_json::to_string(&all[1..]).unwrap();
    app.window(|_, cx| {
        let store = list.read(cx).copy.store.clone();
        let mut store = store.borrow_mut();
        let store = store.as_mut().unwrap();
        store.set_setting("app.format.1", &rest).unwrap();
    });
    read(&mut app);
    assert!(!is_on_screen(&mut app, "save-rule"));
    assert!(rules(&mut app) == all[1..]);
    assert!(is_on_screen(&mut app, "add-rule"));
}

/// Without room for both, the panel takes the place of the rows. A timeline has no rules.
#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    open_rules(&mut app);
    assert!(is_on_screen(&mut app, "work-table"));
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(600.)));
    app.settle();
    frames(&mut app);
    assert!(is_on_screen(&mut app, "format-panel"));
    assert!(!is_on_screen(&mut app, "work-table"));
    app.click("close-formats");
    assert!(is_on_screen(&mut app, "work-table"));
}

/// Rules that this Jirst can't read aren't replaced.
#[gpui_kit::test]
fn rules_that_cannot_be_read(cx: &mut TestAppContext) {
    let mut app = start(cx, three());
    let stored = "[{\"later\": true}]";
    store(&mut app, |store| {
        store.set_setting("app.format.1", stored).unwrap();
    });
    let list = view(&mut app);
    list.update(app.cx, |list, _| list.read_formats());
    set(&mut app, vec![late(CardColour::Red)]);
    let now = store(&mut app, |store| store.setting("app.format.1").unwrap());
    assert_eq!(now.as_deref(), Some(stored));
}
