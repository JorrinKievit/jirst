use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    AnyWindowHandle, ClipboardItem, TestAppContext,
    base::Root,
    test::{TestQueryExt, TestWindowExt},
};

use super::{
    sample::{Jira, SOMEONE, Sample},
    *,
};
use crate::{
    sample::PEOPLE,
    shortcuts::{self, Close},
    theme::{self, contrast},
};

/// The keys to the start and the end of the text.
const ENDS: (&str, &str) = match cfg!(target_os = "macos") {
    true => ("cmd-up", "cmd-down"),
    false => ("ctrl-home", "ctrl-end"),
};

/// A window with only the editor. Escape gets to it when the editor doesn't use it.
struct Page {
    editor: Entity<JqlEditor>,
    closed: Rc<RefCell<usize>>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let closed = self.closed.clone();
        v_flex()
            .key_context("Main")
            .on_action(move |_: &Close, _, _| *closed.borrow_mut() += 1)
            .w(px(600.))
            .p_4()
            .child(self.editor.clone())
            .child(Button::new("next").label("Next"))
    }
}

struct Test<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    editor: Entity<JqlEditor>,
    jira: Arc<Jira>,
    events: Rc<RefCell<Vec<JqlEvent>>>,
    closed: Rc<RefCell<usize>>,
}

impl<'a> Test<'a> {
    /// With this text, and the caret after it.
    fn new(cx: &'a mut TestAppContext, text: &str) -> Test<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            shortcuts::init(cx);
            init(cx);
        });
        let sample = Sample::default();
        let jira = sample.jira.clone();
        let (events, closed) = (Rc::<RefCell<Vec<_>>>::default(), Rc::default());
        let mut editor = None;
        let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
            let made = cx.new(|cx| JqlEditor::new(text, sample, window, cx));
            editor = Some(made.clone());
            let page = Page {
                editor: made,
                closed: Rc::clone(&closed),
            };
            let page = cx.new(|_| page);
            Root::new(page, window, cx)
        });
        let editor = editor.unwrap();
        let heard = events.clone();
        cx.update(|cx| {
            cx.subscribe(&editor, move |_, event, _| heard.borrow_mut().push(*event))
                .detach();
        });
        let mut test = Test {
            cx,
            window: window.into(),
            editor,
            jira,
            events,
            closed,
        };
        let editor = test.editor.clone();
        test.window(|window, cx| {
            window.activate_window();
            editor.focus_handle(cx).focus(window, cx);
        });
        test.press(ENDS.1);
        test
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            act(window, cx)
        };
        let result = self.cx.update_window(self.window, act).unwrap();
        self.cx.run_until_parked();
        // What the frame asked for.
        let next = |_, window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
        };
        self.cx.update_window(self.window, next).unwrap();
        self.cx.run_until_parked();
        result
    }

    /// As from a keyboard, where every key is an event of its own.
    fn type_text(&mut self, text: &str) {
        for key in text.chars() {
            self.window(|window, cx| window.input(&key.to_string(), cx));
        }
    }

    fn press(&mut self, key: &str) {
        self.window(|window, cx| window.press(key, cx));
    }

    fn wait(&mut self, millis: u64) {
        let time = Duration::from_millis(millis);
        self.cx.executor().advance_clock(time);
        self.window(|_, _| ());
    }

    fn read<R>(&mut self, read: impl FnOnce(&JqlEditor, &App) -> R) -> R {
        let editor = self.editor.clone();
        self.cx.read(|cx| read(editor.read(cx), cx))
    }

    fn text(&mut self) -> String {
        self.read(|editor, _| editor.text())
    }

    fn wrong(&mut self) -> Option<String> {
        self.read(|editor, _| editor.wrong().map(String::from))
    }

    /// The part with the line under it.
    fn underlined(&mut self) -> Option<String> {
        self.read(|editor, cx| {
            let input = editor.input.read(cx);
            let mut all = input.decorations().iter();
            let wrong = all.find(|it| it.style.underline.is_some_and(|line| line.wavy))?;
            Some(editor.text[wrong.range.clone()].to_string())
        })
    }

    /// The rows on screen, with a star at the chosen one.
    fn list(&mut self) -> Vec<String> {
        self.window(|window, _| {
            let rows = (0usize..200).map_while(|row| window.try_find(("jql-suggestion", row)));
            let rows = rows.map(|row| {
                let star = if row.selected() == Some(true) {
                    "*"
                } else {
                    ""
                };
                format!("{}{star}", row.label().unwrap())
            });
            rows.collect()
        })
    }

    fn ran(&mut self) -> usize {
        let events = std::mem::take(&mut *self.events.borrow_mut());
        events.iter().filter(|it| **it == JqlEvent::Run).count()
    }
}

#[gpui_kit::test]
fn colours(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "status in (Done, currentUser()) AND labels = \"a b\"");
    let looks = test.read(|editor, cx| {
        let looks = editor.input.read(cx).decorations().iter();
        let looks = looks.map(|it| (editor.text[it.range.clone()].to_string(), it.style));
        looks.collect::<Vec<_>>()
    });
    let look_of = |part: &str| looks.iter().find(|it| it.0 == part).unwrap().1;
    let five = ["status", "in", "AND", "currentUser", "Done"].map(look_of);
    for (at, one) in five.iter().enumerate() {
        for other in &five[at + 1..] {
            assert_ne!(one.color, other.color);
            let shape =
                |it: &HighlightStyle| (it.font_weight, it.font_style, it.underline.is_some());
            assert_ne!(shape(one), shape(other));
        }
    }
    assert_eq!(look_of("\"a b\""), look_of("Done"));
    test.cx.update(|cx| {
        use gpui_kit::component::{Theme, ThemeMode};
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            Theme::change(mode, None, cx);
            let roles = cx.roles();
            for kind in [
                PieceKind::Field,
                PieceKind::Operator,
                PieceKind::Keyword,
                PieceKind::Function,
                PieceKind::Value,
                PieceKind::Wrong,
            ] {
                let look = look(kind, roles);
                let back = roles.raised.blend(input_background(cx));
                let ratio = contrast(look.color.unwrap(), back);
                assert!(ratio >= 4.5, "{mode:?} {kind:?}: {ratio:.2}");
            }
            // An address in the list.
            assert!(
                contrast(roles.text_muted, roles.selected) >= 4.5,
                "{mode:?}"
            );
        }
    });
}

#[gpui_kit::test]
fn follows_another_theme(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    let mut test = Test::new(cx, "status = Done");
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        test.window(|window, cx| Theme::change(mode, Some(window), cx));
        let (color, text) = test.read(|editor, cx| {
            let looks = editor.input.read(cx).decorations();
            (looks[0].style.color, cx.roles().text)
        });
        assert_eq!(color, Some(text), "{mode:?}");
    }
}

#[gpui_kit::test]
fn suggestions(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "");
    test.type_text("st");
    assert_eq!(test.list(), ["status*", "Story Points"]);
    test.press("down");
    assert_eq!(test.list(), ["status", "Story Points*"]);
    // A screen reader hears it from the text, which has the focus.
    test.window(|window, _| drop(window.find_by_label("JQL. Story Points, 2 of 2")));
    test.press("down");
    test.press("enter");
    assert_eq!((test.text(), test.ran()), ("status ".into(), 0));

    // What comes next is offered, but Enter would run the query.
    assert_eq!(test.list(), ["=", "in", "was", "changed"]);
    test.type_text("= do");
    assert_eq!(test.list(), ["Doing*", "Done"]);
    test.press("down");
    // Jira's come under the ones from here, without those that are there already.
    test.wait(260);
    assert_eq!(test.list(), ["Doing", "Done*", "Docked", "Docked late"]);
    test.press("tab");
    assert_eq!(test.text(), "status = Done");
    assert_eq!(test.list(), [""; 0]);

    // Only Jira knows that a word is whole. Enter doesn't make it another one, unless someone
    // chose that.
    for (choose, expected) in [
        (false, ("status = docked", 1)),
        (true, ("status = \"Docked late\"", 0)),
    ] {
        test.press("secondary-a");
        test.type_text("status = docked");
        test.wait(260);
        assert_eq!(test.list(), ["Docked late"]);
        if choose {
            test.press("down");
        }
        test.press("enter");
        assert_eq!((test.text().as_str(), test.ran()), expected);
    }
    test.press("secondary-a");
    test.type_text("status = Done");

    // Escape closes only the list, and Jira doesn't open it again.
    test.type_text(" a");
    assert_eq!(test.list(), ["AND*"]);
    test.press("escape");
    assert_eq!((test.list().len(), *test.closed.borrow()), (0, 0));
    test.press("escape");
    assert_eq!(*test.closed.borrow(), 1);
    test.press("ctrl-space");
    assert_eq!(test.list(), ["AND*"]);
    // The caret goes to another word.
    test.press("left");
    test.press("left");
    test.press("left");
    assert_eq!(test.list().len(), 0);
    // The whole word goes, and no space is added to the one that is there.
    test.press(ENDS.0);
    test.press("right");
    test.press("ctrl-space");
    assert_eq!(test.list(), ["status*", "Story Points"]);
    test.window(|window, cx| window.click(("jql-suggestion", 1usize), cx));
    assert_eq!(test.text(), "\"Story Points\" = Done a");
    let has_focus = |window: &mut Window, cx: &mut App, editor: &Entity<JqlEditor>| {
        editor.focus_handle(cx).is_focused(window)
    };
    let editor = test.editor.clone();
    assert!(test.window(|window, cx| has_focus(window, cx, &editor)));
}

#[gpui_kit::test]
fn no_suggestions_after_leaving(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "");
    test.type_text("status = dock");
    assert_eq!(test.list(), [""; 0]);
    test.window(|window, cx| window.blur(cx));
    test.wait(260);
    assert_eq!(test.list(), [""; 0]);
}

#[gpui_kit::test]
fn suggestions_know_what_comes_after(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "assignee ");
    // `in` needs brackets, and a function that needs a name gets the caret between its quotes.
    test.type_text("in");
    assert_eq!(test.list(), [""; 0]);
    test.press("backspace");
    test.press("enter");
    assert_eq!(test.text(), "assignee in (");
    test.type_text("mem");
    test.press("enter");
    test.type_text("crew");
    assert_eq!(test.text(), "assignee in (membersOf(\"crew\")");
}

#[gpui_kit::test]
fn tab_leaves_when_there_is_nothing_to_complete(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "status = Done");
    test.type_text(" ");
    assert_eq!(test.list(), ["AND", "OR", "ORDER BY"]);
    test.press("tab");
    assert_eq!(test.text(), "status = Done ");
    assert_eq!(test.list().len(), 0);
    assert_eq!(test.events.borrow().last(), Some(&JqlEvent::Left));
}

#[gpui_kit::test]
fn one_unit_for_a_person(cx: &mut TestAppContext) {
    let query = format!("assignee = {SOMEONE}");
    let mut test = Test::new(cx, &query);
    let names = |test: &mut Test| -> Vec<String> {
        test.read(|editor, cx| {
            let tokens = editor.input.read(cx).tokens().iter();
            tokens.map(|it| it.token().label().to_string()).collect()
        })
    };
    assert_eq!(names(&mut test), [PEOPLE[0]]);
    let caret = |test: &mut Test| test.read(|editor, cx| editor.input.read(cx).cursor());
    test.press("left");
    assert_eq!(caret(&mut test), "assignee = ".len());
    test.press("shift-right");
    test.press("secondary-c");
    let copied = test.cx.update(|cx| cx.read_from_clipboard());
    assert_eq!(copied, Some(ClipboardItem::new_string(SOMEONE.into())));
    test.press("backspace");
    assert_eq!(test.text(), "assignee = ");

    // Someone that only Jira knows.
    test.type_text("dol");
    test.wait(260);
    assert_eq!(
        test.list(),
        ["Dolores from the harbour desk - dolores@example.com*"]
    );
    test.press("enter");
    assert_eq!(test.text(), "assignee = 712020:ffff-0001");
    assert_eq!(names(&mut test), ["Dolores from the harbour desk"]);
    test.press("secondary-z");
    assert_eq!(test.text(), "assignee = dol");
    // Typed by hand it also becomes a name.
    test.press("secondary-a");
    test.type_text(&query);
    assert_eq!(names(&mut test), [PEOPLE[0]]);
}

#[gpui_kit::test]
fn mistake(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "");
    test.type_text("status = Done labels");
    // Someone is still typing that word.
    assert_eq!((test.wrong(), test.underlined()), (None, None));
    test.type_text(" ");
    let message = parse("status = Done labels").err().unwrap().message;
    assert_eq!(test.wrong().as_deref(), Some(message));
    assert_eq!(test.underlined().as_deref(), Some("labels"));
    test.press("left");
    assert_eq!(test.wrong(), None);
    test.press("home");
    assert_eq!(test.underlined().as_deref(), Some("labels"));
    // It goes as soon as it is right.
    test.press("secondary-a");
    test.type_text("status = Done");
    assert_eq!((test.wrong(), test.underlined()), (None, None));
    // The end is missing.
    test.type_text(" AND");
    assert_eq!(test.wrong(), None);
    test.press("escape");
    test.press("tab");
    assert!(test.wrong().is_some());
    assert_eq!(test.underlined().as_deref(), Some("AND"));
}

#[gpui_kit::test]
fn jira_says_what_is_wrong(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "");
    test.type_text("harbor = 1");
    test.wait(400);
    assert_eq!(test.jira.asked.lock().unwrap().len(), 0);
    test.type_text("2");
    test.wait(400);
    assert_eq!(test.wrong(), None);
    test.wait(110);
    assert!(test.wrong().unwrap().starts_with("Field 'harbor'"));
    assert_eq!(test.underlined().as_deref(), Some("harbor"));
    assert_eq!(*test.jira.asked.lock().unwrap(), ["check harbor = 12"]);
    test.press("enter");
    assert_eq!(test.ran(), 0);
    test.press("backspace");
    assert_eq!(test.wrong(), None);
    // Enter doesn't wait for a pause, but it does for Jira.
    test.press("secondary-enter");
    assert_eq!((test.ran(), test.wrong().is_some()), (0, true));
    // What Jirst can answer has nothing unknown in it.
    test.press("secondary-a");
    test.type_text("priority = High");
    test.wait(2_000);
    let asked = test.jira.asked.lock().unwrap().clone();
    assert!(!asked.iter().any(|it| it.contains("check priority")));
}

#[gpui_kit::test]
fn run(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "priority = High");
    test.press("enter");
    assert_eq!(test.ran(), 1);
    test.press("shift-enter");
    assert_eq!((test.text(), test.ran()), ("priority = High\n".into(), 0));
    test.type_text("AND");
    test.press("enter");
    assert_eq!(test.ran(), 0);
    assert!(test.wrong().is_some());
    test.type_text(" stat");
    // This one runs with the list open, and that query is wrong.
    test.press("secondary-enter");
    assert_eq!((test.ran(), test.list().len()), (0, 0));
    assert!(test.text().ends_with(" stat"));
    test.press("secondary-a");
    test.type_text("priority = High");
    test.press("secondary-enter");
    assert_eq!((test.ran(), test.text()), (1, "priority = High".into()));
}

#[gpui_kit::test]
fn expand(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "priority = High");
    let height = |test: &mut Test| {
        test.window(|window, _| f32::from(window.find("jql-editor").bounds().size.height))
    };
    let one = height(&mut test);
    // As an input.
    assert_eq!(one, 32.);
    let mut grown = Vec::new();
    for _ in 0..8 {
        test.press("shift-enter");
        grown.push(height(&mut test));
    }
    assert!(grown[0] > one && grown[4] > grown[3], "{grown:?}");
    assert_eq!(grown[4], grown[7]);

    test.window(|window, cx| window.click("expand-jql", cx));
    let expanded = height(&mut test);
    assert!(expanded > grown[4]);
    // Its text keeps the focus and makes room for the numbers.
    let left = test.read(|editor, cx| {
        let input = editor.input.read(cx);
        let caret = input.cursor();
        input.range_to_bounds(&(caret..caret)).unwrap().left()
    });
    let edge = test.window(|window, _| window.find("jql-editor").bounds().left());
    assert!(left >= edge + NUMBERS);
    let at = |test: &mut Test| test.window(|window, _| window.find("jql-height").bounds().center());
    let grip = at(&mut test);
    test.window(|window, cx| window.drag(grip, grip + point(px(0.), px(61.)), cx));
    let higher = height(&mut test);
    assert!(
        (50. ..=70.).contains(&(higher - expanded)),
        "{expanded} {higher}"
    );
    // A fast mouse moves more than once in a frame.
    let grip = at(&mut test);
    test.window(|window, cx| {
        use gpui_kit::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
        let button = MouseButton::Left;
        let mut send = |event| {
            window.dispatch_event(event, cx);
        };
        send(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: grip,
            click_count: 1,
            ..Default::default()
        }));
        for down in [5., 20., 30., 40.] {
            send(PlatformInput::MouseMove(MouseMoveEvent {
                position: grip + point(px(0.), px(down)),
                pressed_button: Some(button),
                ..Default::default()
            }));
        }
        send(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: grip + point(px(0.), px(40.)),
            click_count: 1,
            ..Default::default()
        }));
    });
    let moved = height(&mut test) - higher;
    assert!((30. ..=50.).contains(&moved), "{moved}");
    // From the text: the button, and then the grip.
    let editor = test.editor.clone();
    test.window(|window, cx| editor.focus_handle(cx).focus(window, cx));
    test.press("tab");
    test.press("tab");
    assert!(test.window(|window, cx| editor.read(cx).resizes.is_focused(window)));
    // From the keyboard, and never too low.
    test.window(|window, cx| window.click("jql-height", cx));
    for _ in 0..30 {
        test.press("up");
    }
    let lowest = height(&mut test);
    assert!(lowest < expanded);
    test.press("down");
    assert!(height(&mut test) > lowest);
    test.window(|window, cx| window.click("expand-jql", cx));
    assert_eq!(height(&mut test), grown[7]);
}

#[gpui_kit::test]
fn help_opens_jiras_page(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, "");
    test.window(|window, cx| window.click("expand-jql", cx));
    test.window(|window, cx| window.click("jql-help-foot", cx));
    let page = "https://support.atlassian.com/jira-software-cloud/docs/\
                use-advanced-search-with-jira-query-language-jql/";
    assert_eq!(test.cx.opened_url().as_deref(), Some(page));
}

/// Run with `-- --ignored --nocapture`.
#[gpui_kit::test]
#[ignore = "measures time"]
fn keypress_in_a_long_query(cx: &mut TestAppContext) {
    let one = format!("status = Done AND assignee in ({SOMEONE}, currentUser()) OR ");
    let long = one.repeat(2_000 / one.len() + 1);
    let test = Test::new(cx, &long);
    let mut times: Vec<_> = (0..20)
        .map(|at| {
            let start = std::time::Instant::now();
            let key = ["s", "t", " ", "p"][at % 4];
            let act = |_, window: &mut Window, cx: &mut App| window.input(key, cx);
            test.cx.update_window(test.window, act).unwrap();
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("a keypress in {} characters: {:?}", long.len(), times[10]);
}
