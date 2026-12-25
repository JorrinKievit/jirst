//! The row of buttons, as "Basic" has it.

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, MouseButton, Pixels, Point, TestAppContext, Window,
    base::Root,
    point, px, size,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::query::Test;

use super::{sample::SampleFilters, summary};
use crate::{fields::DateStyle, theme};

struct Bar<'a> {
    cx: &'a mut TestAppContext,
    handle: AnyWindowHandle,
    sample: Entity<SampleFilters>,
}

impl<'a> Bar<'a> {
    fn new(cx: &'a mut TestAppContext) -> Bar<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            crate::fields::init(cx);
        });
        let mut sample = None;
        let handle = cx.open_window(size(px(1000.), px(900.)), |window, cx| {
            let view = cx.new(|cx| SampleFilters::new(window, cx));
            sample = Some(view.clone());
            Root::new(view, window, cx)
        });
        cx.run_until_parked();
        Bar {
            cx,
            handle: handle.into(),
            sample: sample.unwrap(),
        }
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            act(window, cx)
        };
        let result = self.cx.update_window(self.handle, act).unwrap();
        self.cx.run_until_parked();
        result
    }

    fn click(&mut self, id: &'static str) {
        self.window(|window, cx| window.click(id, cx));
    }

    fn click_label(&mut self, label: &str) {
        let at = self.window(|window, _| window.find_all_by_label(label)[0].bounds());
        self.click_at(at.center());
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        self.window(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
        self.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    }

    /// Searches in the open list and chooses the first one.
    fn choose(&mut self, text: &str) {
        self.window(|window, cx| window.input(text, cx));
        self.window(|window, cx| window.press("enter", cx));
    }

    fn escape(&mut self) {
        self.window(|window, cx| window.press("escape", cx));
    }

    fn has(&mut self, id: &'static str) -> bool {
        self.window(|window, _| window.try_find(id).is_some())
    }

    fn jql(&mut self) -> String {
        self.cx.read(|cx| self.sample.read(cx).jql())
    }
}

#[gpui_kit::test]
fn basic(cx: &mut TestAppContext) {
    let mut bar = Bar::new(cx);
    for id in ["by-project", "by-issuetype", "by-status", "by-assignee"] {
        assert!(bar.has(id), "{id}");
    }
    // A choice counts at once, and the list stays open for the next one.
    bar.click("by-status");
    bar.choose("to do");
    assert_eq!(bar.jql(), "status = 0");
    bar.escape();
    bar.click("by-assignee");
    // Whoever is signed in comes first.
    bar.window(|window, cx| window.press("down", cx));
    bar.window(|window, cx| window.press("enter", cx));
    assert_eq!(bar.jql(), "status = 0 AND assignee = currentUser()");
    bar.escape();

    // Any other field, that can go away again.
    assert!(!bar.has("by-customfield_1"));
    bar.click("more-fields");
    bar.choose("passengers");
    assert!(bar.has("by-customfield_1"));
    bar.window(|window, cx| window.input("4", cx));
    assert!(bar.jql().ends_with("cf[1] >= 4"));
    bar.click("remove-field");
    assert!(!bar.has("by-customfield_1"));
    assert_eq!(bar.jql(), "status = 0 AND assignee = currentUser()");
    // One of the first four can't.
    bar.click("by-project");
    assert!(!bar.has("remove-field"));
}

/// The calendar hangs out of the popover, and a click in it isn't a click outside.
#[gpui_kit::test]
fn a_day_from_the_calendar(cx: &mut TestAppContext) {
    let mut bar = Bar::new(cx);
    bar.click("more-fields");
    bar.choose("due date");
    let click = |bar: &mut Bar, x: f32, y: f32| {
        let field = bar.window(|window, _| window.find_all("line")[0].bounds());
        bar.click_at(field.bottom_left() + point(px(x), px(y)));
    };
    let open = |bar: &mut Bar| {
        bar.click_label("Open the calendar");
    };
    open(&mut bar);
    // Its last week but one.
    click(&mut bar, 30., 200.);
    assert!(bar.has("remove-field"));
    assert!(bar.jql().starts_with("due >= "), "{}", bar.jql());
    // A click outside both closes both.
    open(&mut bar);
    click(&mut bar, 600., 400.);
    assert!(!bar.has("remove-field"));
}

#[gpui_kit::test]
fn says_what_is_wrong(cx: &mut TestAppContext) {
    let mut bar = Bar::new(cx);
    let says = |bar: &mut Bar, text: &'static str| {
        bar.window(|window, _| !window.find_all_by_label(text).is_empty())
    };
    bar.click("more-fields");
    bar.choose("passengers");
    bar.window(|window, cx| window.input("9", cx));
    let most = bar.window(|window, _| window.find_all("line")[1].bounds());
    bar.click_at(most.center());
    bar.window(|window, cx| window.input("4", cx));
    assert!(says(&mut bar, "At most is less than At least"));
    bar.window(|window, cx| window.input("0", cx));
    assert!(!says(&mut bar, "At most is less than At least"));
    bar.escape();

    bar.click("more-fields");
    bar.choose("due date");
    bar.window(|window, cx| window.within("filter-by-duedate").click("mode", cx));
    bar.click_label("The last");
    // It types over the amount.
    bar.window(|window, cx| window.input("3", cx));
    assert!(
        bar.jql().ends_with("due >= -3d AND due <= now()"),
        "{}",
        bar.jql()
    );
    bar.window(|window, cx| window.input("x", cx));
    let wrong = "Type a whole number, such as 7";
    assert!(!says(&mut bar, wrong));
    bar.window(|window, cx| window.press("enter", cx));
    assert!(says(&mut bar, wrong));
    bar.window(|window, cx| window.press("backspace", cx));
    assert!(!says(&mut bar, wrong));
}

#[test]
fn filters_in_a_few_words() {
    let dates = DateStyle::of("nl-NL");
    let day = |text: &str| Some(text.parse().unwrap());
    for (test, says) in [
        (Test::Any(vec![None]), "Unassigned"),
        (Test::NoneOf(vec![None]), "Not empty"),
        (Test::Contains(" late boat ".into()), "\"late boat\""),
        (
            Test::Dates {
                from: day("2026-12-01"),
                to: day("2026-12-24"),
            },
            "01-12-2026 to 24-12-2026",
        ),
        (
            Test::Dates {
                from: None,
                to: day("2026-12-24"),
            },
            "Until 24-12-2026",
        ),
        (
            Test::Last {
                amount: 1,
                unit: 'M',
            },
            "The last 1 month",
        ),
        (
            Test::Next {
                amount: 90,
                unit: 'm',
            },
            "The next 90 minutes",
        ),
        (
            Test::Numbers {
                least: Some(2.5),
                most: None,
            },
            "At least 2.5",
        ),
        (
            Test::Numbers {
                least: Some(3.),
                most: Some(3.),
            },
            "3",
        ),
    ] {
        assert_eq!(summary(&test, "assignee", dates), says);
    }
}
