use super::*;
use crate::{
    edit::why,
    sample::PEOPLE,
    sample_fields::{SampleFields, help, samples},
    theme,
};
use gpui_kit::{
    AnyWindowHandle, Keystroke, MouseButton, TestAppContext,
    base::Root,
    size,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{api::ApiError, goals::HomeKind};

/// The fields as in the gallery.
struct Page<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    fields: Entity<SampleFields>,
}

fn dutch() -> Help {
    Help {
        dates: DateStyle::of("nl-NL"),
        ..help()
    }
}

fn place(help: Help) -> FieldPlace {
    FieldPlace {
        space: "1".into(),
        space_key: "FERRY".into(),
        item: Some("FERRY-7".into()),
        is_subtask: false,
        in_panel: true,
        estimate_of: None,
        help: Rc::new(help),
    }
}

/// The sample with this id.
fn sample(id: &str) -> (FormField, Value) {
    let all = samples().into_iter();
    all.into_iter().find(|(field, _)| field.id == id).unwrap()
}

impl<'a> Page<'a> {
    /// With these fields, and the first one open.
    fn new(
        cx: &'a mut TestAppContext,
        fields: Vec<(FormField, Value)>,
        place: FieldPlace,
    ) -> Page<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            crate::editor::init(cx);
            init(cx);
        });
        let mut sample = None;
        let window = cx.open_window(size(px(1000.), px(900.)), |window, cx| {
            let view = cx.new(|cx| SampleFields::with(fields, place, window, cx));
            sample = Some(view.clone());
            Root::new(view, window, cx)
        });
        let mut page = Page {
            cx,
            window: window.into(),
            fields: sample.unwrap(),
        };
        // Without it, inputs don't say that the keyboard left them.
        page.window(|window, _| window.activate_window());
        page.edit(0);
        page
    }

    fn one(cx: &'a mut TestAppContext, id: &str) -> Page<'a> {
        Page::new(cx, vec![sample(id)], place(dutch()))
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            // The second one has what floats.
            window.render_frame(cx);
            window.render_frame(cx);
            act(window, cx)
        };
        let result = self.cx.update_window(self.window, act).unwrap();
        self.cx.run_until_parked();
        result
    }

    /// Opens a field in the panel, and waits for Jira.
    fn edit(&mut self, at: usize) {
        let fields = self.fields.clone();
        self.window(|window, cx| fields.update(cx, |it, cx| it.edit(at, window, cx)));
        self.wait(300);
    }

    fn wait(&mut self, time: u64) {
        let time = std::time::Duration::from_millis(time);
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.window(|window, cx| window.press(key, cx));
        }
    }

    /// Enter in the calendar, which wants the letter that a real keyboard gives with it.
    fn press_day(&mut self) {
        self.window(|window, cx| {
            let enter = Keystroke::parse("enter").unwrap().with_simulated_ime();
            window.dispatch_keystroke(enter, cx);
        });
    }

    fn write(&mut self, text: &str) {
        self.window(|window, cx| window.input(text, cx));
    }

    /// Instead of what was there.
    fn fill(&mut self, text: &str) {
        self.press("secondary-a");
        self.write(text);
    }

    fn click(&mut self, label: &str) {
        self.window(|window, cx| {
            let to = window.find_by_label(label).bounds().center();
            window.pointer_down(to, MouseButton::Left, cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
    }

    /// Where the rows of the open list are.
    fn tops(&mut self) -> Vec<f32> {
        self.window(|window, _| {
            let rows = window.elements().into_iter().filter(|it| {
                let last = it.path().last().map(ToString::to_string);
                last.is_some_and(|id| id.starts_with("list-item-"))
            });
            rows.map(|it| f32::from(it.bounds().top())).collect()
        })
    }

    /// A row of the open list.
    fn click_row(&mut self, label: &str) {
        self.window(|window, cx| {
            let mut all = window.elements().into_iter();
            let row = all.find(|it| {
                let last = it.path().last().map(ToString::to_string);
                it.label().is_some_and(|it| *it == *label)
                    && last.is_some_and(|id| id.starts_with("list-item-"))
            });
            let to = row.expect("a row with this name").bounds().center();
            window.pointer_down(to, MouseButton::Left, cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
    }

    fn click_elsewhere(&mut self) {
        self.window(|window, cx| {
            let to = point(px(980.), px(880.));
            window.pointer_down(to, MouseButton::Left, cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
    }

    fn is_open(&mut self) -> bool {
        self.fields.read_with(self.cx, |it, _| it.open.is_some())
    }

    /// Whether the keyboard is in the editor.
    fn is_focused(&mut self) -> bool {
        let fields = self.fields.clone();
        self.window(|window, cx| {
            let open = fields.read(cx).open.as_ref().map(|it| it.1.clone());
            open.is_some_and(|it| it.focus_handle(cx).is_focused(window))
        })
    }

    /// What was saved since the last time.
    fn saved(&mut self) -> Vec<Change> {
        self.fields
            .update(self.cx, |it, _| std::mem::take(&mut it.saved))
    }

    /// The new value of the only thing that was saved.
    #[track_caller]
    fn to(&mut self) -> Value {
        match self.saved().as_slice() {
            [Change::Field { to, .. }] => to.clone(),
            all => panic!("{} changes", all.len()),
        }
    }

    fn words(&mut self) -> Vec<String> {
        self.saved().iter().map(Change::words).collect()
    }

    /// What a screen reader hears of the rows of the open list.
    fn rows(&mut self) -> Vec<String> {
        self.window(|window, _| {
            let rows = window.elements().into_iter().filter(|it| {
                let last = it.path().last().map(ToString::to_string);
                last.is_some_and(|id| id.starts_with("list-item-"))
            });
            rows.filter_map(|it| it.label().map(ToString::to_string))
                .collect()
        })
    }

    fn has(&mut self, label: &str) -> bool {
        self.window(|window, _| !window.find_all_by_label(label).is_empty())
    }
}

// Together these are `each_kind`: every kind opens on its value, changes with the keyboard and
// with the mouse, and shows the new value at once.

#[gpui_kit::test]
fn each_list(cx: &mut TestAppContext) {
    // The field, what is typed, and the row to click after that.
    let lists = [
        ("assignee", PEOPLE[2], PEOPLE[1]),
        ("priority", "Highest", "Low"),
        ("parent", "FERRY-2 Boats after midnight", "None"),
        ("customfield_1", "Sprint 13", "Winter, still empty"),
        ("customfield_3", "Harbour - Pier 2", "Boat"),
        ("customfield_9", "Captains", "Ticket office"),
        ("customfield_11", "Ticket office", "None"),
        ("customfield_15", "Night boats", "New harbour"),
        ("issuetype", "Bug", "Task"),
        ("security", "Management", "Crew only"),
        ("classification", "Secret", "Public"),
    ];
    let mut page = Page::new(cx, lists.map(|(id, ..)| sample(id)).into(), place(dutch()));
    for (at, (id, typed, clicked)) in lists.into_iter().enumerate() {
        let name = sample(id).0.name;
        page.edit(at);
        assert!(page.is_focused(), "{id}");
        page.write(typed);
        page.wait(300);
        page.press("enter");
        assert!(!page.is_open(), "{id}");
        assert_eq!(page.saved().len(), 1, "{id}");
        assert!(page.has(&format!("{name}: {typed}")), "{id}");

        page.edit(at);
        let rows = page.rows();
        let row = rows.iter().find(|it| it.starts_with(clicked)).unwrap();
        page.click_row(row);
        assert!(!page.is_open(), "{id}");
        assert_eq!(page.saved().len(), 1, "{id}");
        assert!(page.has(&format!("{name}: {clicked}")), "{id}");
    }
}

/// One more, and then the first one off again.
#[gpui_kit::test]
fn each_list_of_several(cx: &mut TestAppContext) {
    let several = [
        ("labels", "night", "boats"),
        ("components", "", "Quotes"),
        ("fixVersions", "1.1", "1.0"),
        ("customfield_2", "Rain", "Fog"),
        ("customfield_8", PEOPLE[1], PEOPLE[0]),
        ("customfield_10", "", "Captains"),
        ("issuerestriction", "Administrators", "Members"),
    ];
    let mut page = Page::new(
        cx,
        several.map(|(id, ..)| sample(id)).into(),
        place(dutch()),
    );
    for (at, (id, was, new)) in several.into_iter().enumerate() {
        let name = sample(id).0.name;
        page.edit(at);
        page.write(new);
        page.wait(300);
        page.press("enter enter");
        assert!(!page.is_open(), "{id}");
        assert_eq!(page.saved().len(), 1, "{id}");
        if was.is_empty() {
            assert!(page.has(&format!("{name}: {new}")), "{id}");
            continue;
        }
        assert!(page.has(&format!("{name}: {was}, {new}")), "{id}");
        page.edit(at);
        page.click_row(&format!("{was}, chosen"));
        assert!(page.is_open(), "{id}");
        page.click_elsewhere();
        assert!(!page.is_open(), "{id}");
        assert_eq!(page.saved().len(), 1, "{id}");
        assert!(page.has(&format!("{name}: {new}")), "{id}");
    }
}

#[gpui_kit::test]
fn each_line(cx: &mut TestAppContext) {
    let lines = [
        ("duedate", "1-2-2027", "01-02-2027"),
        ("customfield_4", "1-2-2027 9:05", "01-02-2027 09:05"),
        ("timeoriginalestimate", "1d", "1d"),
        ("customfield_5", "2,5", "2.5"),
        ("customfield_6", "Sea Lion", "Sea Lion"),
        ("customfield_7", "example.com/a", "https://example.com/a"),
    ];
    let mut page = Page::new(cx, lines.map(|(id, ..)| sample(id)).into(), place(dutch()));
    for (at, (id, typed, shown)) in lines.into_iter().enumerate() {
        page.edit(at);
        assert!(page.is_focused(), "{id}");
        page.write(typed);
        page.press("enter");
        assert_eq!(page.saved().len(), 1, "{id}");
        assert!(page.has(&format!("{}: {shown}", sample(id).0.name)), "{id}");
    }
}

#[gpui_kit::test]
fn long_text(cx: &mut TestAppContext) {
    let fields = vec![sample("customfield_12"), sample("customfield_13")];
    let mut page = Page::new(cx, fields, place(dutch()));
    assert!(page.is_focused());
    // Escape asks first when something changed.
    page.press("secondary-a delete escape");
    assert!(page.is_open() && page.has("Discard"));
    page.click("Discard");
    assert!(!page.is_open());
    page.edit(0);
    page.press("escape");
    assert!(!page.is_open());
    page.edit(0);
    page.click_elsewhere();
    assert_eq!(page.saved().len(), 0);
    for leave in ["secondary-enter", "tab", "click"] {
        page.edit(0);
        page.press("delete");
        match leave {
            "click" => page.click_elsewhere(),
            key => page.press(key),
        }
        assert!(!page.is_open(), "{leave}");
        assert_eq!(page.saved().len(), 1, "{leave}");
    }
    // What Jirst can't edit doesn't open.
    page.edit(1);
    assert!(!page.is_open());
    for (field, _) in samples() {
        let is_known = field.kind != FieldKind::Unknown;
        assert_eq!(can_edit(&field.kind, false), is_known);
    }
}

#[gpui_kit::test]
fn saves_when_you_leave(cx: &mut TestAppContext) {
    let fields = vec![
        sample("customfield_6"),
        sample("priority"),
        sample("labels"),
    ];
    let mut page = Page::new(cx, fields, place(dutch()));
    for keys in ["enter", "tab", "shift-tab"] {
        page.edit(0);
        page.fill(keys);
        page.press(keys);
        assert!(!page.is_open(), "{keys}");
        assert_eq!(page.to(), json!(keys));
    }
    page.edit(0);
    page.fill("Clicked");
    page.click_elsewhere();
    assert_eq!(page.to(), json!("Clicked"));

    page.edit(0);
    page.fill("Gone");
    page.press("escape");
    assert!(!page.is_open());
    page.edit(0);
    page.press("enter");
    page.edit(0);
    page.fill(" Clicked ");
    page.press("tab");
    assert_eq!(page.saved().len(), 0);

    // A list: Tab takes what is selected, a click elsewhere doesn't.
    page.edit(1);
    page.press("enter");
    page.edit(1);
    page.press("down");
    page.click_elsewhere();
    page.edit(1);
    page.press("down escape");
    assert!(!page.is_open());
    assert_eq!(page.saved().len(), 0);
    page.edit(1);
    page.press("down tab");
    assert_eq!(page.words(), ["Priority: Medium to Low"]);

    // Several: Escape takes back all of it.
    page.edit(2);
    page.write("boats");
    page.press("enter escape");
    assert!(!page.is_open());
    page.edit(2);
    page.press("enter");
    assert!(!page.is_open());
    assert_eq!(page.saved().len(), 0);
    // On and off again is no change.
    page.edit(2);
    page.click_row("boats");
    page.click_row("boats, chosen");
    page.press("tab");
    assert_eq!(page.saved().len(), 0);
}

/// Ordinary keys that change nothing.
#[gpui_kit::test]
fn keeps_the_value(cx: &mut TestAppContext) {
    let ids = [
        "priority",
        "assignee",
        "parent",
        "customfield_1",
        "labels",
        "customfield_2",
    ];
    let mut page = Page::new(cx, ids.map(sample).into(), place(dutch()));
    for (at, id) in ids.into_iter().enumerate() {
        for leave in ["tab", "enter"] {
            page.edit(at);
            page.write("x");
            page.press("backspace");
            page.wait(300);
            page.press(leave);
            assert!(!page.is_open(), "{id} {leave}");
            assert_eq!(page.words(), [""; 0], "{id} {leave}");
        }
    }
    // Enter is still done after choosing one.
    page.edit(5);
    page.press("down down enter");
    page.write("x");
    page.press("backspace enter");
    assert!(!page.is_open());
    assert_eq!(page.words(), ["Weather: add Fog"]);
    page.edit(5);
    page.click_row("Fog, chosen");
    page.press("tab");
    assert_eq!(page.saved().len(), 1);
    // Tab never takes away one that is chosen, Enter does.
    page.edit(5);
    page.write("rain");
    page.press("tab");
    assert_eq!(page.saved().len(), 0);
    page.edit(5);
    page.write("rain");
    page.press("enter tab");
    assert_eq!(page.saved().len(), 1);
}

/// Clearing it for several work items gives the same as taking all roles away here.
#[test]
fn clear_restriction() {
    let (field, value) = sample("issuerestriction");
    let change = place(dutch()).change_how(&field, How::Clear, value, &Value::Null);
    let to = json!({"issuerestrictions": {}});
    assert!(matches!(change, Some(Change::Field { to: it, .. }) if it == to));
}

/// Without roles it's what Jira gives for everyone.
#[gpui_kit::test]
fn restriction(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "issuerestriction");
    page.click_row("Administrators, chosen");
    page.press("tab");
    assert_eq!(page.to(), json!({"issuerestrictions": {}}));
}

#[gpui_kit::test]
fn wrong_value(cx: &mut TestAppContext) {
    let ids = ["customfield_5", "duedate", "timeestimate", "customfield_7"];
    let mut page = Page::new(cx, ids.map(sample).into(), place(dutch()));
    let wrong = [
        "Enter a number",
        "Enter a date like 24-12-2026",
        "Enter a time like 2h 30m",
        "Enter a web address, like https://example.com",
    ];
    for (at, sentence) in wrong.into_iter().enumerate() {
        for leave in ["enter", "tab", "click"] {
            page.edit(at);
            page.fill("soon");
            match leave {
                "click" => page.click_elsewhere(),
                key => page.press(key),
            }
            assert!(page.is_open(), "{sentence} {leave}");
            assert!(page.is_focused(), "{sentence} {leave}");
            assert!(page.has(sentence), "{sentence} {leave}");
        }
        // The text is still there, and goes on.
        page.press("backspace");
        assert!(page.has(sentence));
        page.press("escape");
        assert!(!page.is_open());
    }
    assert_eq!(page.saved().len(), 0);
}

#[gpui_kit::test]
fn required(cx: &mut TestAppContext) {
    let fields = ["customfield_6", "priority", "labels"].map(|id| {
        let (mut field, value) = sample(id);
        field.required = true;
        (field, value)
    });
    let mut page = Page::new(cx, fields.into(), place(dutch()));
    page.press("secondary-a backspace enter");
    assert!(page.is_open() && page.has("Fill this in"));
    page.write("a");
    assert!(!page.has("Fill this in"));
    page.press("escape");
    page.edit(1);
    assert!(!page.rows().contains(&"None".into()));
    page.press("escape");
    page.edit(2);
    page.click_row("night, chosen");
    page.press("tab");
    assert!(page.is_open() && page.has("Choose at least one"));
    assert_eq!(page.saved().len(), 0);
}

#[gpui_kit::test]
fn reads_dates(cx: &mut TestAppContext) {
    let day = |year, month, day| chrono::NaiveDate::from_ymd_opt(year, month, day);
    let first = day(2027, 2, 1);
    for (locale, shown, typed) in [
        ("nl-NL", "01-02-2027", "1/2/27"),
        ("en-GB", "01/02/2027", "1-2-2027"),
        ("en-US", "02/01/2027", "2/1/2027"),
        ("en-150", "01/02/2027", "1/2/2027"),
        ("de", "01.02.2027", "1.2.2027"),
        ("sv-SE", "2027-02-01", "2027-02-01"),
        ("ja-JP", "2027/02/01", "27/2/1"),
        ("zh-Hans-CN", "2027/02/01", "2027-2-1"),
    ] {
        let style = DateStyle::of(locale);
        assert_eq!(style.write(first.unwrap()), shown, "{locale}");
        assert_eq!(style.read(shown), first, "{locale}");
        assert_eq!(style.read(typed), first, "{locale}");
        assert_eq!(style.read("2027-02-01"), first, "{locale}");
        for wrong in [
            "",
            "soon",
            "1-2",
            "30-30-2027",
            "1-2-202",
            "1-2-2027-3",
            "é-1-2",
        ] {
            assert_eq!(style.read(wrong), None, "{locale} {wrong}");
        }
    }
    let style = DateStyle::of("nl-NL");
    let noon = |hour, minute| chrono::NaiveTime::from_hms_opt(hour, minute, 0);
    for (text, time) in [
        ("1-2-2027 14:30", noon(14, 30)),
        ("1-2-2027 2:30 pm", noon(14, 30)),
        ("1-2-2027 12:05am", noon(0, 5)),
        ("1-2-2027", None),
    ] {
        assert_eq!(style.parts(text), (first, time), "{text}");
    }
    assert_eq!(style.parts("1-2-2027 25:00"), (None, None));

    let mut page = Page::new(
        cx,
        vec![sample("duedate"), sample("customfield_4")],
        place(dutch()),
    );
    // What is typed shows in the calendar at once, and a day there saves.
    page.fill("1-2-2027");
    page.press("down right");
    page.press_day();
    assert_eq!(page.to(), json!("2027-02-02"));
    page.edit(0);
    page.press("secondary-a backspace enter");
    assert_eq!(page.to(), Value::Null);
    page.edit(0);
    page.fill("1-2-2027");
    page.click("2027-02-15");
    assert_eq!(page.to(), json!("2027-02-15"));
    // The day keeps the time, and doesn't save yet.
    page.edit(1);
    page.write("1-2-2027 14:30");
    page.press("down right");
    page.press_day();
    assert!(page.is_open() && page.is_focused());
    page.press("enter");
    let to = page.to();
    assert_eq!(style.show(&to, true), "02-02-2027 14:30");
    // Seconds that the text doesn't show aren't lost.
    let (field, _) = sample("customfield_4");
    let with_seconds = json!("2027-02-01T10:00:42.000+0000");
    let fields = page.fields.clone();
    page.window(|window, cx| {
        fields.update(cx, |it, cx| {
            *it = SampleFields::with(vec![(field, with_seconds)], place(dutch()), window, cx);
        });
    });
    page.edit(0);
    page.press("enter");
    assert_eq!(page.saved().len(), 0);
}

#[gpui_kit::test]
fn estimates(cx: &mut TestAppContext) {
    let ids = ["timeoriginalestimate", "timeestimate", "customfield_5"];
    let mut page = Page::new(cx, ids.map(sample).into(), place(dutch()));
    page.fill("1,5h");
    assert!(page.has("Saves as 1h 30m"));
    assert_eq!(page.saved().len(), 0);
    page.press("enter");
    assert_eq!(page.words(), ["Original estimate: 2h 30m to 1h 30m"]);
    // No time and 0 are the same to Jira.
    page.edit(1);
    page.write("0m");
    page.press("enter");
    assert_eq!(page.saved().len(), 0);
    page.edit(1);
    page.write("1d");
    page.press("enter");
    assert_eq!(page.words(), ["Remaining estimate: None to 8h"]);

    // A thousand to some people, and 1 to Jira.
    page.edit(2);
    page.fill("1.000");
    assert!(page.has("Saves as 1"));
    page.fill("1.5");
    assert!(!page.has("Saves as 1.5"));
    page.press("escape");

    let on_board = FieldPlace {
        estimate_of: Some("7".into()),
        ..place(dutch())
    };
    let fields = page.fields.clone();
    page.window(|window, cx| {
        fields.update(cx, |it, _| it.place = on_board);
        fields.update(cx, |it, cx| it.edit(2, window, cx));
    });
    page.fill("5");
    page.press("enter");
    let is_estimate = |it: &Change| matches!(it, Change::Estimate { board, from: Some(3.), to: Some(5.), .. } if board == "7");
    let saved = page.saved();
    assert!(saved.len() == 1 && saved.iter().all(is_estimate));
}

#[gpui_kit::test]
fn labels(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "labels");
    page.write("ha");
    // Nothing here has it, and Jira isn't asked yet.
    assert_eq!(page.rows(), ["Create label \"ha\""]);
    page.wait(200);
    assert_eq!(page.rows().len(), 1);
    page.wait(100);
    let all = ["Create label \"ha\"", "harbour", "harbour-master"];
    assert_eq!(page.rows(), all);
    // From the local copy at once.
    page.fill("oa");
    assert_eq!(page.rows(), ["boats", "Create label \"oa\""]);
    // One that Jira has isn't new, and stays where it was.
    page.fill("harbour");
    page.wait(300);
    assert_eq!(page.rows(), ["harbour", "harbour-master"]);
    // A space ends it, with exactly what was typed.
    page.fill("boat");
    page.press("space");
    page.write("tide");
    page.press("space space tab");
    match page.saved().as_slice() {
        [Change::Items { add, remove, .. }] => {
            assert_eq!(*add, [json!("boat"), json!("tide")]);
            assert!(remove.is_empty());
        }
        _ => panic!(),
    }
    // Tab takes the row that someone went to.
    page.edit(0);
    page.write("harb");
    page.wait(300);
    page.press("down tab");
    assert_eq!(page.words(), ["Labels: add harbour"]);
    // Leaving doesn't lose what was typed, and pasting gives several.
    page.edit(0);
    page.click_row("night, chosen");
    page.write("red green");
    page.click_elsewhere();
    let words = "Labels: add red, green; remove night";
    assert_eq!(page.words(), [words]);
}

#[gpui_kit::test]
fn goals(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_14");
    let first = "Every boat on time, On track, chosen";
    let all = [
        first,
        "Half the waste, Off track",
        "Tickets without paper, Done",
    ];
    assert_eq!(page.rows(), all);
    // A link finds one, and Enter links it.
    page.write("https://home.atlassian.com/goal/FERRY-2");
    page.wait(300);
    assert_eq!(page.rows(), ["Half the waste, Off track"]);
    page.press("enter enter");
    assert_eq!(page.words(), ["Goals: add Half the waste"]);

    page.edit(0);
    page.click_row(first);
    page.click_elsewhere();
    assert_eq!(page.words(), ["Goals: remove Every boat on time"]);

    // Making one is never the first choice: Enter goes to it, and Tab doesn't make it.
    page.edit(0);
    page.write("Quiet nights");
    page.wait(300);
    let new = "Create Objective \"Quiet nights\"";
    assert_eq!(page.rows(), [new]);
    page.press("enter");
    assert!(page.is_open() && page.rows() == [new]);
    page.press("tab");
    assert!(page.saved().is_empty());

    page.edit(0);
    page.write("Quiet nights");
    page.wait(300);
    page.press("enter enter enter");
    assert_eq!(page.words(), ["Goals: add Quiet nights"]);
    // One that is there isn't offered again.
    page.edit(0);
    page.write("half the waste");
    page.wait(300);
    assert_eq!(page.rows(), ["Half the waste, Off track, chosen"]);
}

/// A work item has one, so a new one takes the place of what it had.
#[gpui_kit::test]
fn new_project(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_15");
    page.write("Quiet ferry");
    page.wait(300);
    let new = "Create Atlassian project \"Quiet ferry\"";
    assert_eq!(page.rows(), [new]);
    // Jira makes it at once, so the first Enter only goes to it.
    page.press("enter");
    assert!(page.is_open() && page.saved().is_empty());
    page.press("enter");
    page.window(|_, _| {});
    assert_eq!(page.to()["name"], "Quiet ferry");
}

/// A form that is sent, or a panel that shows another work item, can't go on without the goal.
#[gpui_kit::test]
fn goal_on_its_way(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_14");
    page.write("Quiet nights");
    page.wait(300);
    page.press("enter");
    let fields = page.fields.clone();
    let editor = fields.read_with(page.cx, |it, _| it.open.as_ref().unwrap().1.clone());
    page.window(|window, cx| {
        window.press("enter", cx);
        editor.update(cx, |it, cx| {
            assert!(it.end(cx).is_err() && !it.check(cx));
            // Asking twice doesn't let it go either.
            assert!(it.end(cx).is_err() && !it.check(cx));
        });
    });
    page.window(|_, cx| editor.update(cx, |it, cx| assert!(it.end(cx).is_ok() && it.check(cx))));
    page.click_elsewhere();
    assert_eq!(page.words(), ["Goals: add Quiet nights"]);
}

#[gpui_kit::test]
fn refused_new_goal(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_14");
    page.write("Refuse this");
    page.wait(300);
    page.click_row("Create Objective \"Refuse this\"");
    assert!(page.is_open());
    assert!(page.has(&why(&ApiError::NotAllowed)));
    page.click_elsewhere();
    assert!(page.saved().is_empty());
}

#[gpui_kit::test]
fn without_goals(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_14");
    page.write("No goals on this site");
    page.wait(300);
    assert!(page.has(HomeKind::Goal.not_used()) && page.has("Open in browser"));
    // It doesn't keep asking, or this would find one.
    page.fill("waste");
    page.wait(300);
    assert!(page.rows().is_empty());
    assert!(page.has(HomeKind::Goal.not_used()));
    page.press("enter");
    assert_eq!(page.cx.opened_url().as_deref(), Some(goals::HOME));
}

#[gpui_kit::test]
fn goals_offline(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_14");
    page.write("No connection");
    page.wait(300);
    assert!(page.rows().is_empty());
    assert!(page.has("No connection, so you can't search or create goals"));
    assert!(!page.has("Open in browser"));
    page.fill("waste");
    page.wait(300);
    assert_eq!(page.rows()[0], "Half the waste, Off track");
}

#[gpui_kit::test]
fn versions(cx: &mut TestAppContext) {
    let (mut field, value) = sample("fixVersions");
    let fields = vec![(field.clone(), value), sample("components")];
    let mut page = Page::new(cx, fields, place(dutch()));
    assert_eq!(page.rows(), ["1.1, chosen", "1.0"]);
    // Rows are 32 high, and between these is a heading.
    let tops = page.tops();
    assert!(tops[1] - tops[0] > 50., "{tops:?}");
    page.click_row("1.0");
    page.press("tab");
    assert_eq!(page.words(), ["Fix versions: add 1.0"]);
    page.edit(1);
    assert_eq!(page.rows(), ["App", "Quotes", "Website"]);
    page.press("escape");

    // An archived one that is chosen can only go.
    let archived = json!([{"id": "0", "name": "0.9"}]);
    // Without these, Jira only takes the whole list.
    field.operations = vec!["set".into()];
    let fields = page.fields.clone();
    page.window(|window, cx| {
        fields.update(cx, |it, cx| {
            *it = SampleFields::with(vec![(field, archived)], place(dutch()), window, cx);
        });
    });
    page.edit(0);
    assert_eq!(page.rows(), ["0.9, chosen", "1.1", "1.0"]);
    let tops = page.tops();
    assert!(
        tops[1] - tops[0] > 50. && tops[2] - tops[1] > 50.,
        "{tops:?}"
    );
    page.click_row("0.9, chosen");
    page.press("tab");
    assert_eq!(page.to(), json!([]));
}

#[gpui_kit::test]
fn sprint(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "customfield_1");
    let all = [
        "None",
        "Sprint 12, Ferry board, active, chosen",
        "Sprint 13, Ferry board",
        "Winter, still empty, Ferry board",
    ];
    // The closed one isn't there.
    assert_eq!(page.rows(), all);
    page.press("down enter");
    match page.saved().as_slice() {
        [Change::Field { from, to, .. }] => {
            assert_eq!(from["id"], 12);
            assert_eq!(to["id"], 13);
            assert_eq!(to["state"], "future");
        }
        _ => panic!(),
    }
    assert!(!can_edit(&FieldKind::Sprint, true));
}

#[gpui_kit::test]
fn parent(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "parent");
    assert_eq!(
        page.rows(),
        [
            "None",
            "FERRY-1 Tickets on your phone, chosen",
            "FERRY-2 Boats after midnight"
        ]
    );
    page.write("ferry-2");
    page.press("enter");
    assert_eq!(page.to()["key"], "FERRY-2");
    page.edit(0);
    page.write("midn");
    assert_eq!(page.rows(), ["FERRY-2 Boats after midnight, chosen"]);
    page.press("escape");
    page.edit(0);
    page.click_row("None");
    assert_eq!(page.to(), Value::Null);

    let fields = page.fields.clone();
    fields.update(page.cx, |it, _| it.place.is_subtask = true);
    page.edit(0);
    assert!(!page.rows().contains(&"None".into()));
}

/// Two people with one name, someone who comes from Jira, and no connection.
#[gpui_kit::test]
fn people(cx: &mut TestAppContext) {
    let person = |id: &str, name: &str| Person {
        id: id.into(),
        name: name.into(),
        email: Some(format!("{id}@example.com")),
    };
    let own = Help {
        people: vec![person("a", "Kim"), person("b", "Kim"), person("c", "Lee")],
        questions: None,
        ..dutch()
    };
    let mut page = Page::new(cx, vec![sample("assignee")], place(own));
    let first = format!("{}, chosen", PEOPLE[0]);
    let all = [
        "Unassigned",
        &first,
        "Kim, a@example.com",
        "Kim, b@example.com",
        "Lee",
    ];
    assert_eq!(page.rows(), all);
    assert!(page.has("No connection, so this is only what Jirst knows"));
    // Enter doesn't empty the field while someone searches.
    page.write("lee");
    page.press("enter");
    let is_lee = |it: &Change| matches!(it, Change::Assignee { to: Some(to), .. } if to.id == "c");
    let saved = page.saved();
    assert!(saved.len() == 1 && saved.iter().all(is_lee));
    page.edit(0);
    page.write("una");
    page.press("enter");
    assert!(matches!(
        page.saved().as_slice(),
        [Change::Assignee { to: None, .. }]
    ));
}

/// Jira's answer comes while someone is choosing.
#[gpui_kit::test]
fn late_answer(cx: &mut TestAppContext) {
    let mut page = Page::one(cx, "assignee");
    page.press("down");
    page.wait(300);
    page.press("enter");
    let is_next = |it: &Change| matches!(it, Change::Assignee { to: Some(to), .. } if to.id == "1");
    let saved = page.saved();
    assert!(saved.len() == 1 && saved.iter().all(is_next));
    assert!(!page.is_open());
}

/// In a form nothing is saved, and the keys do what they do in a form.
#[gpui_kit::test]
fn in_a_form(cx: &mut TestAppContext) {
    let ids = [
        "priority",
        "labels",
        "duedate",
        "customfield_5",
        "customfield_12",
    ];
    let mut page = Page::new(cx, ids.map(sample).into(), place(dutch()));
    page.press("escape");
    let form = |page: &mut Page, at: usize| page.fields.read_with(page.cx, |it, _| it.form(at));
    let value = |page: &mut Page, at: usize| {
        let editor = form(page, at);
        editor.read_with(page.cx, |it, cx| it.value(cx))
    };
    let focus = |page: &mut Page, at: usize| {
        let editor = form(page, at);
        page.window(|window, cx| editor.focus_handle(cx).focus(window, cx));
    };
    focus(&mut page, 0);
    page.press("enter");
    page.write("high");
    page.press("enter");
    assert_eq!(value(&mut page, 0).unwrap()["name"], "High");
    // Escape only closes the list.
    page.press("enter down escape");
    assert_eq!(value(&mut page, 0).unwrap()["name"], "High");
    // Tab goes to the next field.
    // Between them is the button of the panel, here in the gallery.
    page.press("enter tab tab enter");
    page.write("boats");
    page.press("enter tab tab");
    assert_eq!(value(&mut page, 1), Ok(json!(["night", "boats"])));
    // Escape keeps what was chosen too.
    focus(&mut page, 1);
    page.press("enter");
    page.write("quay");
    page.press("enter escape");
    let all = json!(["night", "boats", "quay"]);
    assert_eq!(value(&mut page, 1), Ok(all));
    focus(&mut page, 2);
    // Wrong is said when someone leaves, and goes when it is right.
    page.fill("soon");
    assert!(!page.has("Enter a date like 24-12-2026"));
    page.press("tab tab");
    assert!(page.has("Enter a date like 24-12-2026"));
    assert!(value(&mut page, 2).is_err());
    focus(&mut page, 2);
    page.fill("1-2-2027");
    assert!(!page.has("Enter a date like 24-12-2026"));
    page.press("down right");
    page.press_day();
    assert_eq!(value(&mut page, 2), Ok(json!("2027-02-02")));
    assert_eq!(page.saved().len(), 0);
    // A long text keeps these keys to itself, so it tells the form.
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (long, heard) = (form(&mut page, 4), events.clone());
    page.cx.update(|cx| {
        cx.subscribe(&long, move |_, event, _| heard.borrow_mut().push(*event))
            .detach();
    });
    focus(&mut page, 4);
    page.press("secondary-enter escape");
    let all = [FieldEvent::Save(Left::Here), FieldEvent::Cancel];
    assert_eq!(*events.borrow(), all);
}

#[test]
fn numbers() {
    assert_eq!(text::number("2,5"), Some(2.5));
    assert_eq!(text::number(" 1200 "), Some(1200.));
    // One, or one thousand.
    assert_eq!(text::number("1,000"), None);
    assert_eq!(text::number("1,000.5"), None);
}
