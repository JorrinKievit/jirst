use std::{cell::RefCell, time::Instant};

use chrono_tz::Europe::Amsterdam;
use gpui_kit::{
    AnyWindowHandle, Context, MouseMoveEvent, Render, TestAppContext, base::Root,
    test::TestWindowExt,
};

use super::{
    bars, pie,
    time::{between, cut, placed, spread, stacked, value_at},
    *,
};
use crate::theme;

const DAY: f64 = 86_400.;
const WORK: Unit = Unit::Time {
    hours_per_day: 8.,
    days_per_week: 5.,
};

/// Midnight in Amsterdam on this day of December 2026.
fn december(day: u32) -> f64 {
    day_start(NaiveDate::from_ymd_opt(2026, 12, day).unwrap(), Amsterdam)
}

fn wide(text: &str) -> f32 {
    text.chars().count() as f32 * 7.
}

type Draw = Rc<dyn Fn(&Entity<ChartState>) -> AnyElement>;

struct Host {
    state: Entity<ChartState>,
    draw: Rc<RefCell<Draw>>,
    /// What a table next to the chart would mark.
    in_table: Rc<RefCell<Option<Marked>>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        *self.in_table.borrow_mut() = self.state.read(cx).marked(window);
        let chart = self.draw.borrow()(&self.state);
        div().size_full().child(chart)
    }
}

struct Test<'a> {
    cx: &'a mut TestAppContext,
    handle: AnyWindowHandle,
    state: Entity<ChartState>,
    draw: Rc<RefCell<Draw>>,
    in_table: Rc<RefCell<Option<Marked>>>,
}

impl<'a> Test<'a> {
    fn new<E: IntoElement>(
        cx: &'a mut TestAppContext,
        width: f32,
        draw: impl Fn(&Entity<ChartState>) -> E + 'static,
    ) -> Test<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
        });
        let draw: Draw = Rc::new(move |state| draw(state).into_any_element());
        let draw = Rc::new(RefCell::new(draw));
        let in_table = Rc::new(RefCell::new(None));
        let mut state = None;
        let window = cx.open_window(size(px(width), px(800.)), |window, cx| {
            let made = cx.new(|cx| ChartState::new(cx));
            state = Some(made.clone());
            let view = cx.new(|_| Host {
                state: made,
                draw: draw.clone(),
                in_table: in_table.clone(),
            });
            Root::new(view, window, cx)
        });
        let mut test = Test {
            cx,
            handle: window.into(),
            state: state.unwrap(),
            draw,
            in_table,
        };
        test.window(|_, _| {});
        test
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            let result = act(window, cx);
            window.render_frame(cx);
            result
        };
        let result = self.cx.update_window(self.handle, act).unwrap();
        self.cx.run_until_parked();
        result
    }

    fn id(&self) -> (&'static str, gpui_kit::EntityId) {
        ("chart", self.state.entity_id())
    }

    fn point_at(&mut self, x: f32, y: f32) {
        let from = self.cx.read(|cx| self.state.read(cx).bounds.origin);
        self.window(|window, cx| {
            let event = MouseMoveEvent {
                position: from + point(px(x), px(y)),
                ..Default::default()
            };
            window.dispatch_event(gpui_kit::PlatformInput::MouseMove(event), cx);
        });
    }

    fn press(&mut self, key: &str) {
        self.window(|window, cx| window.press(key, cx));
    }

    fn marked(&mut self) -> Option<usize> {
        self.window(|_, _| {});
        self.in_table.borrow().map(|marked| marked.index)
    }

    /// What a screen reader says about the point.
    fn spoken(&mut self) -> Option<String> {
        self.window(|window, _| Some(window.try_find("point")?.label()?.to_string()))
    }

    fn points(&self) -> Vec<(f32, f32)> {
        let points = self.cx.read(|cx| self.state.read(cx).points.clone());
        points.iter().map(|point| (point.x, point.y)).collect()
    }
}

fn near(one: f32, other: f32) -> bool {
    (one - other).abs() < 0.6
}

fn left(points: impl IntoIterator<Item = (f64, f64)>) -> Series {
    Series::new("Left", ChartColour::Remaining, points)
}

fn time_chart(state: &Entity<ChartState>) -> TimeChart {
    TimeChart::new(
        state,
        "Burndown chart",
        "This sprint hasn't started",
        Amsterdam,
    )
}

#[gpui_kit::test]
fn right_places(cx: &mut TestAppContext) {
    let state = cx.new(|cx| ChartState::new(cx));
    // 10 is at the top (8) and 0 at the bottom (224 - 24). "10" is 14 wide and 8 from the grid.
    let line = left([(december(1), 10.), (december(5), 0.), (december(11), 5.)]);
    let (points, ticks, at) = placed(&time_chart(&state).steps(line), (430., 224.));
    let middle = at(december(5), 5.);
    assert!(near(middle.0, 182.) && near(middle.1, 104.), "{middle:?}");
    assert!(near(at(december(1), 10.).1, 8.));
    assert_eq!(ticks.first().unwrap(), "0");
    assert_eq!(ticks.last().unwrap(), "10");
    let xs: Vec<_> = points.iter().map(|point| point.0).collect();
    for (x, wanted) in xs.iter().zip([22., 182., 422.]) {
        assert!(near(*x, wanted), "{x} {wanted}");
    }

    // 0 to 1,000 with cube roots: 125 is halfway.
    let dots = [(1, 0.), (2, 125.), (3, 1000.)].map(|(day, y)| Dot {
        x: december(day),
        y,
        name: "BRPA-1".into(),
        items: vec![1],
    });
    let chart = DotChart::new(
        &state,
        "Control chart",
        "Nothing is done",
        Amsterdam,
        "Work item",
        dots,
    );
    let (points, ..) = placed(chart.cube_root().inner(), (430., 224.));
    let ys: Vec<_> = points.iter().map(|point| point.1).collect();
    assert!(
        near(ys[0], 200.) && near(ys[1], 104.) && near(ys[2], 8.),
        "{ys:?}"
    );

    // Two bars per sprint, next to each other around the middle of their place.
    let planned = Series::new("Planned", ChartColour::Scope, [(0., 10.), (1., 5.)]);
    let done = Series::new("Done", ChartColour::Done, [(0., 5.), (1., 0.)]);
    let chart = BarChart::new(&state, "Velocity", "No sprints", ["One", "Two"]);
    let chart = chart.bars(planned).bars(done);
    let found = bars::placed(&chart, (430., 224.));
    let middle = (found[0].left + found[1].left + found[1].width) / 2.;
    assert!(near(middle, 122.), "{middle}");
    assert!(near(found[0].top, 20.) && near(found[1].top, 110.));
    assert!(near(found[0].bottom, 200.) && near(found[2].top, 110.));
    // On top of each other: the second starts where the first ends.
    let found = bars::placed(&chart.stacked(), (430., 224.));
    assert_eq!(found[0].left, found[1].left);
    assert!(near(found[0].top, found[1].bottom + 2.), "{found:?}");
    // Areas lie on top of each other, also where only one of them has a point.
    let done = left([(0., 2.), (10., 4.)]);
    let open = left([(0., 6.), (5., 4.), (10., 2.)]);
    let areas = stacked(&time_chart(&state).area(done).area(open));
    assert_eq!(areas[0], [(0., 0., 2.), (5., 0., 3.), (10., 0., 4.)]);
    assert_eq!(areas[1], [(0., 2., 8.), (5., 3., 7.), (10., 4., 6.)]);
    // Or each from the bottom, when one is a part of the other.
    let (all, part) = (left([(0., 6.), (10., 8.)]), left([(0., 2.), (10., 4.)]));
    let areas = stacked(&time_chart(&state).area(all).area(part).overlapping());
    assert_eq!(areas[0], [(0., 0., 6.), (10., 0., 8.)]);
    assert_eq!(areas[1], [(0., 0., 2.), (10., 0., 4.)]);

    // A quarter from the top, clockwise.
    let slices = [("Bug", 1.), ("Task", 3.)].map(|(name, value)| Slice {
        name: name.into(),
        colour: ChartColour::One,
        value,
    });
    assert_eq!(pie::slice_at(&slices, (40., -40.)), Some(0));
    assert_eq!(pie::slice_at(&slices, (40., 40.)), Some(1));
    assert_eq!(pie::slice_at(&slices, (-40., -40.)), Some(1));
    assert_eq!(pie::slice_at(&slices, (90., 90.)), None);
}

#[test]
fn axis_labels() {
    let text = |low, high, unit: Unit, whole| -> Vec<String> {
        let ticks = ticks(low, high, unit, whole, 200.);
        ticks.into_iter().map(|tick| unit.write(tick)).collect()
    };
    assert_eq!(
        text(0., 37., Unit::Number, true),
        ["0", "10", "20", "30", "40"]
    );
    // Work items are whole, points can be halves.
    assert_eq!(text(0., 1., Unit::Number, true), ["0", "1"]);
    assert_eq!(text(0., 1., Unit::Number, false).len(), 6);
    assert_eq!(text(-3., 8., Unit::Number, true), ["-5", "0", "5", "10"]);
    let day = 8. * 3600.;
    assert_eq!(
        text(0., 4. * day, WORK, true),
        ["0h", "1d", "2d", "3d", "4d"]
    );
    assert_eq!(text(0., 14. * day, WORK, true), ["0h", "1w", "2w", "3w"]);
    assert_eq!(text(0., 6. * day, WORK, true), ["0h", "1w", "2w"]);
    let root = bent_ticks(54., Unit::Number, Bend::CubeRoot, 260., GRID);
    assert_eq!((root[0], root[1]), (0., 1.));
    assert_eq!(root[root.len() - 1], 100.);
    assert_eq!(WORK.write(13. * day), "2w 3d");
    let odd = Unit::Time {
        hours_per_day: 8.33,
        days_per_week: 5.,
    };
    assert_eq!(odd.write(8.33 * 5. * 3600.), "1w");
    assert_eq!(WORK.write(-90. * 60.), "-1h 30m");
    assert_eq!(Unit::Number.write(1_204.5), "1,204.5");
    assert_eq!(Unit::Number.write(-0.001), "0");
    assert_eq!(Unit::Days.write(30.85), "30.9");
    assert_eq!(Unit::Days.write(0.003), "<0.1");
    // Even when everything was quick.
    assert_eq!(text(0., 0.003, Unit::Days, false), ["0", "0.1"]);

    let labels = |from: f64, to: f64, width: f32| -> Vec<String> {
        let scale = Scale {
            ends: (from, to),
            pixels: (30., width - 8.),
            bend: Bend::Straight,
        };
        let found = dates(scale, Amsterdam, &mut wide);
        for pair in found.windows(2) {
            let (one, other) = (&pair[0], &pair[1]);
            let room = other.0 - wide(&other.1) / 2. - one.0 - wide(&one.1) / 2.;
            assert!(room >= DATE_GAP, "{one:?} {other:?}");
        }
        found.into_iter().map(|(_, text)| text).collect()
    };
    let start = december(1);
    assert_eq!(
        labels(start, start + 4. * DAY, 400.)[..2],
        ["1 Dec", "2 Dec"]
    );
    // Weeks start on Monday.
    assert_eq!(
        labels(start, start + 27. * DAY, 400.)[..2],
        ["7 Dec", "14 Dec"]
    );
    assert_eq!(labels(start, start + 27. * DAY, 2000.).len(), 28);
    assert_eq!(
        labels(start, start + 200. * DAY, 400.)[..3],
        ["Dec", "2027", "Feb"]
    );
    // Ten years, and one hour.
    assert!(labels(start, start + 3650. * DAY, 400.).len() > 1);
    assert_eq!(labels(start + 3600., start + 7200., 400.), ["1 Dec"]);
    for days in 1..800 {
        for width in [400., 2000.] {
            let found = labels(start, start + f64::from(days) * DAY, width);
            assert!(!found.is_empty(), "{days} days in {width}");
        }
    }
    // The day the clock goes back has 25 hours, and the next one still starts at midnight.
    let day = |day| day_start(NaiveDate::from_ymd_opt(2026, 10, day).unwrap(), Amsterdam);
    assert_eq!(day(26) - day(25), 25. * 3600.);
}

#[gpui_kit::test]
fn odd_numbers(cx: &mut TestAppContext) {
    let start = december(1);
    let cases: Vec<Vec<(f64, f64)>> = vec![
        vec![(start, 3.)],
        vec![(start, 0.), (start + DAY, 0.)],
        vec![(start, 1_000_000.), (start + DAY, 0.25)],
        vec![(start, -4.), (start, 7.)],
        vec![(start, f64::NAN), (start + DAY, 1.)],
        vec![(start, 0.001), (start + DAY, 0.002)],
    ];
    let shown = Rc::new(RefCell::new(cases[0].clone()));
    let points = shown.clone();
    let mut test = Test::new(cx, 400., move |state| {
        let line = || left(points.borrow().iter().copied());
        time_chart(state).steps(line()).area(line()).line(line())
    });
    for case in cases {
        *shown.borrow_mut() = case.clone();
        test.window(|window, _| window.refresh());
        let points = test.points();
        assert!(!points.is_empty(), "{case:?}");
        for (x, y) in points {
            assert!(
                (0. ..=400.).contains(&x) && (0. ..=280.).contains(&y),
                "{case:?}"
            );
        }
    }
    // Without points it says why, in the same room.
    let id = test.id();
    let height = test.window(|window, _| window.find(id).bounds().size.height);
    shown.borrow_mut().clear();
    test.window(|window, _| window.refresh());
    let empty = test.window(|window, _| {
        let chart = window.find(id);
        let label = chart.label().unwrap().to_string();
        (label, chart.bounds().size.height)
    });
    let widest = test.window(|window, _| {
        let texts = gpui_kit::base::test_support::texts(window);
        texts.iter().map(|text| text.bounds().right()).max()
    });
    assert!(widest.is_none_or(|right| right <= px(400.)), "{widest:?}");
    // Three lines in the legend above it are gone, and it has their room.
    let wanted = "Burndown chart. This sprint hasn't started".to_string();
    assert_eq!(empty, (wanted, height + LINE));
    test.press("tab");
    test.press("right");
    assert_eq!(test.marked(), None);

    // The other charts, without numbers, with nothing but zero, and with one.
    for numbers in [vec![], vec![0.], vec![-2.5], vec![1e6, 0.5, 0.]] {
        let numbers = Rc::new(numbers);
        let (bar, slice) = (numbers.clone(), numbers.clone());
        *test.draw.borrow_mut() = Rc::new(move |state| {
            let points = bar
                .iter()
                .enumerate()
                .map(|(at, value)| (at as f64, *value));
            let series = Series::new("Done", ChartColour::Done, points);
            let places = bar.iter().map(|value| value.to_string());
            BarChart::new(state, "Velocity", "Needs a completed sprint", places)
                .bars(series.clone())
                .bars(series)
                .stacked()
                .into_any_element()
        });
        test.window(|window, _| window.refresh());
        *test.draw.borrow_mut() = Rc::new(move |state| {
            let slices = slice.iter().map(|value| Slice {
                name: "Bug".into(),
                colour: ChartColour::One,
                value: *value,
            });
            PieChart::new(state, "Work types", "No work items", slices).into_any_element()
        });
        test.window(|window, _| window.refresh());
        let label = test.window(|window, _| window.find(id).label().unwrap().to_string());
        let is_empty = !numbers.iter().any(|number| *number > 0.);
        assert_eq!(label.contains("No work items"), is_empty, "{numbers:?}");
    }
    assert_eq!(pie::share(1., 1000.), "<1%");
    assert_eq!(pie::share(999., 1000.), ">99%");
    assert_eq!(pie::share(1., 1.), "100%");
    assert_eq!(pie::share(0., 0.), "0%");
}

fn burndown(state: &Entity<ChartState>) -> TimeChart {
    let points = [(1, 10.), (3, 6.), (8, 7.), (14, 0.)];
    let line = left(points.map(|(day, value)| (december(day), value)));
    let guide = [(december(1), 10.), (december(14), 0.)];
    time_chart(state)
        .steps(line)
        .guide(Series::new("Guideline", ChartColour::Quiet, guide))
        .mark(december(8), "Today")
}

#[gpui_kit::test]
fn pointer(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let calls = opened.clone();
    let mut test = Test::new(cx, 400., move |state| {
        let calls = calls.clone();
        burndown(state).on_open(move |marked, _, _| calls.borrow_mut().push(marked.index))
    });
    let points = test.points();
    assert_eq!(test.marked(), None);
    for (index, (x, _)) in points.iter().enumerate() {
        test.point_at(*x - 3., 100.);
        assert_eq!(test.marked(), Some(index));
        let id = test.id();
        let (chart, tip) =
            test.window(|window, _| (window.find(id).bounds(), window.find("tooltip").bounds()));
        assert!(
            tip.left() >= chart.left() && tip.right() <= chart.right(),
            "{index}"
        );
        assert!(
            tip.top() >= chart.top() && tip.bottom() <= chart.bottom(),
            "{index}"
        );
    }
    // Every number at that moment, and what is marked there.
    test.point_at(points[2].0, 100.);
    let spoken = test.spoken().unwrap();
    assert!(
        spoken.starts_with("Tue 8 Dec 2026. Left: 7, Guideline: 4.6"),
        "{spoken}"
    );
    assert!(spoken.ends_with("Today"), "{spoken}");
    let id = test.id();
    let at = point(px(points[3].0), px(50.));
    test.window(|window, cx| window.click_at(id, at, cx));
    assert_eq!(*opened.borrow(), [3]);
    // Away from the chart nothing is marked.
    test.point_at(100., 600.);
    assert_eq!(test.marked(), None);

    // After a change it stays at the same moment, not at the same number.
    test.point_at(points[2].0, 100.);
    *test.draw.borrow_mut() = Rc::new(|state| {
        let points = [(1, 10.), (2, 9.), (3, 6.), (8, 7.)];
        let line = left(points.map(|(day, value)| (december(day), value)));
        time_chart(state).steps(line).into_any_element()
    });
    test.window(|window, _| window.refresh());
    assert_eq!(test.marked(), Some(3));
}

#[gpui_kit::test]
fn by_keyboard(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let calls = opened.clone();
    let mut test = Test::new(cx, 400., move |state| {
        let calls = calls.clone();
        burndown(state).on_open(move |marked, _, _| calls.borrow_mut().push(marked))
    });
    test.press("tab");
    let state = test.state.clone();
    assert!(test.window(|window, cx| state.read(cx).focus.is_focused(window)));
    let steps = [
        ("right", 0),
        ("right", 1),
        ("end", 3),
        ("right", 3),
        ("left", 2),
        ("home", 0),
        ("left", 0),
        ("right", 1),
    ];
    for (key, wanted) in steps {
        test.press(key);
        assert_eq!(test.marked(), Some(wanted), "{key}");
    }
    let spoken = test.spoken().unwrap();
    assert!(spoken.starts_with("Thu 3 Dec 2026. Left: 6"), "{spoken}");
    test.press("enter");
    let wanted = Marked {
        index: 1,
        x: december(3),
    };
    assert_eq!(*opened.borrow(), [wanted]);
    test.press("escape");
    assert_eq!(test.marked(), None);
    // Somewhere else, the chart lets go.
    test.press("right");
    assert!(test.marked().is_some());
    test.window(|window, cx| window.blur(cx));
    assert_eq!(test.marked(), None);
}

#[gpui_kit::test]
fn dots_and_slices(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, 700., |state| {
        let dots = [(1, 2.), (2, 9.), (2, 1.), (4, 4.)].map(|(day, y)| Dot {
            x: december(day),
            y,
            name: format!("BRPA-{y}").into(),
            items: vec![1],
        });
        DotChart::new(
            state,
            "Control chart",
            "Nothing is done",
            Amsterdam,
            "Work item",
            dots,
        )
    });
    let points = test.points();
    // Two on the same day: the closest one, and nothing in between.
    test.point_at(points[1].0 + 3., points[1].1 + 3.);
    assert!(test.spoken().unwrap().contains("BRPA-9: 9"));
    test.point_at(points[2].0, points[2].1);
    assert!(test.spoken().unwrap().contains("BRPA-1: 1"));
    test.point_at(points[2].0, (points[1].1 + points[2].1) / 2.);
    assert_eq!(test.marked(), None);

    *test.draw.borrow_mut() = Rc::new(|state| {
        let slices = [("Bug", 1.), ("Task", 3.)].map(|(name, value)| Slice {
            name: name.into(),
            colour: ChartColour::One,
            value,
        });
        PieChart::new(state, "Work types", "No work items", slices).into_any_element()
    });
    test.window(|window, _| window.refresh());
    test.point_at(140., 60.);
    assert_eq!(test.spoken().unwrap(), "Bug. 25%: 1");
    // And by its name.
    test.point_at(260., 110.);
    assert_eq!(test.spoken().unwrap(), "Task. 75%: 3");
}

#[test]
fn lines_keep_their_shape() {
    let points = [(0., 5.), (10., 3.), (20., 8.)];
    assert_eq!(value_at(&points, 5., true), Some(5.));
    assert_eq!(value_at(&points, 5., false), Some(4.));
    assert_eq!(value_at(&points, 20., false), Some(8.));
    assert_eq!(value_at(&points, -1., true), None);
    assert_eq!(value_at(&points, 21., true), None);

    // A peak of one point survives, and so do both ends.
    let mut many: Vec<_> = (0..5000)
        .map(|at| (at as f32 / 50., (at % 7) as f32))
        .collect();
    many[2510].1 = 500.;
    many[3333].1 = -500.;
    let few = thin(many.iter().copied());
    assert!(few.len() <= 404, "{}", few.len());
    assert!(few.contains(&many[2510]) && few.contains(&many[3333]));
    assert_eq!((few[0], few.last()), (many[0], many.last()));

    assert_eq!(spread(&[190., 188., 50.], 16., 200.), [190., 174., 50.]);
    // More than fit in the middle move down again.
    let places = spread(&[20., 18., 16.], 16., 200.);
    assert_eq!(places, [40., 24., 8.]);
}

/// 5,000 steps and 10,000 dots, with the pointer moving. In release: under 16 ms per frame.
#[gpui_kit::test]
fn many_points(cx: &mut TestAppContext) {
    let start = december(1);
    let line = left((0..5000).map(|at| (start + at as f64 * 600., (at * 37 % 101) as f64)));
    let dots: Vec<_> = (0..10_000)
        .map(|at| Dot {
            x: start + at as f64 * 600.,
            y: (at * 37 % 1009) as f64,
            name: "BRPA-1".into(),
            items: vec![1],
        })
        .collect();
    let mut test = Test::new(cx, 2000., move |state| {
        time_chart(state).steps(line.clone())
    });
    let measure = |test: &mut Test, name: &str| {
        let handle = test.handle;
        let mut times: Vec<_> = (0..15)
            .map(|at| {
                let draw = |_, window: &mut Window, cx: &mut App| {
                    let marked = Marked {
                        index: at * 50,
                        x: start + (at * 50) as f64 * 600.,
                    };
                    let marked = Some((marked.index, marked));
                    test.state
                        .update(cx, |state, cx| state.mark(marked, false, cx));
                    let began = Instant::now();
                    window.render_frame(cx);
                    began.elapsed()
                };
                test.cx.update_window(handle, draw).unwrap()
            })
            .collect();
        times.sort();
        eprintln!("{name}: {:?}", times[7]);
        let most = if cfg!(debug_assertions) { 400 } else { 16 };
        assert!(times[7].as_millis() < most, "{name}: {:?}", times[7]);
    };
    measure(&mut test, "5,000 steps");
    let average = left((0..10_000).map(|at| {
        let x = at as f64;
        (start + x * 600., 500. + (x / 900.).sin() * 200.)
    }));
    *test.draw.borrow_mut() = Rc::new(move |state| {
        let dots = dots.clone();
        DotChart::new(state, "Control chart", "", Amsterdam, "Work item", dots)
            .line(average.clone())
            .into_any_element()
    });
    measure(&mut test, "10,000 dots");
}

#[gpui_kit::test]
fn no_motion(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, 700., burndown);
    let next = |_, window: &mut Window, cx: &mut App| window.simulate_next_frame(cx);
    // Nothing asks for another frame, so what is there is all there will be.
    assert_eq!(test.cx.update_window(test.handle, next).unwrap(), 0);
    test.point_at(100., 100.);
    assert_eq!(test.cx.update_window(test.handle, next).unwrap(), 0);
    *test.draw.borrow_mut() = Rc::new(|state| {
        let slice = Slice {
            name: "Bug".into(),
            colour: ChartColour::One,
            value: 1.,
        };
        PieChart::new(state, "Work types", "No work items", [slice]).into_any_element()
    });
    test.window(|window, _| window.refresh());
    assert_eq!(test.cx.update_window(test.handle, next).unwrap(), 0);
}

#[gpui_kit::test]
fn only_part_of_the_time(cx: &mut TestAppContext) {
    let points = [(0., 10.), (10., 0.), (20., 20.)];
    // The slope stays the same at the edge.
    assert_eq!(
        cut(&points, (5., 15.), false),
        [(5., 5.), (10., 0.), (15., 10.)]
    );
    assert_eq!(
        cut(&points, (5., 15.), true),
        [(5., 10.), (10., 0.), (15., 0.)]
    );
    assert_eq!(cut(&points, (2., 4.), false), [(2., 8.), (4., 6.)]);
    assert_eq!(cut(&points, (0., 20.), false), points);
    assert_eq!(cut(&points, (30., 40.), false), []);

    let state = cx.new(|cx| ChartState::new(cx));
    let size = (430., 224.);
    // A guideline goes on after the last point, and so does the chart.
    let line = left([(december(1), 10.), (december(8), 4.)]);
    let guide = left([(december(1), 10.), (december(14), 0.)]);
    let chart = time_chart(&state).steps(line).guide(guide);
    let (points, _, at) = placed(&chart, size);
    assert_eq!(points.len(), 2);
    assert!(near(at(december(14), 0.).0, 422.));
    // Only what is inside can be pointed at.
    let chart = chart.span(december(5), december(10));
    assert_eq!(placed(&chart, size).0.len(), 1);
    let areas = time_chart(&state)
        .area(left([(0., 10.), (10., 0.)]))
        .span(5., 20.);
    assert_eq!(stacked(&areas)[0], [(5., 0., 5.), (10., 0., 0.)]);
    // A line that only passes by is there too.
    let line = left([(december(1), 10.), (december(30), 4.)]);
    let chart = time_chart(&state)
        .steps(line)
        .span(december(10), december(20));
    assert_eq!(placed(&chart, size).0.len(), 2);
    let chart = time_chart(&state).steps(left([]));
    let chart = chart.guide(left([(december(1), 4.), (december(3), 0.)]));
    assert_eq!(placed(&chart, size).0.len(), 2);
    // Only a guideline is something to show too.
    let chart = time_chart(&state).guide(left([(december(1), 4.), (december(3), 0.)]));
    assert_eq!(placed(&chart, size).0.len(), 2);
}

/// Dots and slices are sorted and left out, and what someone opens is still the right one.
#[gpui_kit::test]
fn opens_the_right_one(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let calls = opened.clone();
    let mut test = Test::new(cx, 700., move |state| {
        let calls = calls.clone();
        let slices = [("Bug", 0.), ("Task", 3.), ("Story", 1.)].map(|(name, value)| Slice {
            name: name.into(),
            colour: ChartColour::One,
            value,
        });
        PieChart::new(state, "Work types", "No work items", slices)
            .on_open(move |marked, _, _| calls.borrow_mut().push(marked.index))
    });
    let id = test.id();
    let task = point(px(140.), px(140.));
    test.window(|window, cx| window.click_at(id, task, cx));
    test.press("down");
    test.press("enter");
    assert_eq!(*opened.borrow(), [1, 2]);

    let calls = opened.clone();
    *test.draw.borrow_mut() = Rc::new(move |state| {
        let calls = calls.clone();
        let dots = [(9, 1.), (3, f64::NAN), (5, 1.), (1, 1.)].map(|(day, y)| Dot {
            x: december(day),
            y,
            name: "BRPA-1".into(),
            items: vec![day.into()],
        });
        DotChart::new(state, "Control chart", "None", Amsterdam, "Work item", dots)
            .span(december(2), december(9))
            .on_open(move |dot, _, _| calls.borrow_mut().push(dot.items[0] as usize))
            .into_any_element()
    });
    opened.borrow_mut().clear();
    test.window(|window, _| window.refresh());
    for key in ["home", "enter", "right", "enter"] {
        test.press(key);
    }
    assert_eq!(*opened.borrow(), [5, 9]);
}

/// After new numbers or a new size nobody has to move the pointer to see the right thing.
#[gpui_kit::test]
fn draws_again_by_itself(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, 700., burndown);
    let last = test.points()[3].0;
    test.point_at(last, 100.);
    let tooltip = test.window(|window, _| window.find("tooltip").bounds());
    let draw_once = |test: &mut Test| {
        let draw = |_, window: &mut Window, cx: &mut App| {
            window.refresh();
            window.render_frame(cx);
        };
        test.cx.update_window(test.handle, draw).unwrap();
        test.cx.run_until_parked();
        let next = |_, window: &mut Window, cx: &mut App| window.simulate_next_frame(cx);
        while test.cx.update_window(test.handle, next).unwrap() > 0 {
            test.cx.run_until_parked();
        }
    };
    // The same moment is now halfway, and is another point.
    *test.draw.borrow_mut() = Rc::new(|state| {
        let points = [(1, 10.), (14, 7.), (27, 5.)];
        let line = left(points.map(|(day, value)| (december(day), value)));
        time_chart(state).steps(line).into_any_element()
    });
    draw_once(&mut test);
    assert_eq!(test.in_table.borrow().map(|marked| marked.index), Some(1));
    let find = |_, window: &mut Window, _: &mut App| window.find("tooltip").bounds();
    let moved = test.cx.update_window(test.handle, find).unwrap();
    assert!(
        moved.left() < tooltip.left() || moved.left() < px(400.),
        "{moved:?}"
    );
    *test.draw.borrow_mut() = Rc::new(|state| time_chart(state).into_any_element());
    draw_once(&mut test);
    assert_eq!(*test.in_table.borrow(), None);
}

/// GPUI panics when it has to paint a text with a new line.
#[gpui_kit::test]
fn names_with_new_lines(cx: &mut TestAppContext) {
    let mut test = Test::new(cx, 400., |state| {
        burndown(state)
            .area(Series::new(
                "In\nreview",
                ChartColour::One,
                [(december(1), 2.)],
            ))
            .mark(december(4), "Version\r\n2")
            .names_at_end()
    });
    test.point_at(100., 100.);
    *test.draw.borrow_mut() = Rc::new(|state| {
        BarChart::new(
            state,
            "Velocity",
            "No sprints",
            ["Sprint\n1 with a very long name"; 3],
        )
        .bars(left([(0., 1.)]))
        .into_any_element()
    });
    test.window(|window, _| window.refresh());
}

#[gpui_kit::test]
fn tooltip_beside_the_bars(cx: &mut TestAppContext) {
    let count = Rc::new(RefCell::new(1));
    let places = count.clone();
    let mut test = Test::new(cx, 400., move |state| {
        let places = *places.borrow();
        let points = || (0..places).map(|place| (place as f64, 3.));
        BarChart::new(state, "Velocity", "No sprints", vec!["Sprint"; places])
            .bars(Series::new("Commitment", ChartColour::Quiet, points()))
            .bars(Series::new("Completed", ChartColour::Done, points()))
    });
    for (places, middle) in [(1, 0), (3, 1)] {
        *count.borrow_mut() = places;
        test.window(|window, _| window.refresh());
        let x = test.points()[middle].0;
        test.point_at(x, 100.);
        let tooltip = test.window(|window, _| window.find("tooltip").bounds());
        let (left, right) = (tooltip.left().as_f32(), tooltip.right().as_f32());
        assert!(
            left >= x + 25. || right <= x - 25.,
            "{places}: {left} {right} {x}"
        );
        assert!(left >= 0. && right <= 400., "{places}: {left} {right}");
    }
}

/// Dots within reach are one, and apart again when there is room.
#[gpui_kit::test]
fn dots_together(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let calls = opened.clone();
    let dot = |x: f64, items: &[u64]| Dot {
        x,
        y: 2.,
        name: "BRPA-1".into(),
        items: items.into(),
    };
    let xs = [december(1), december(1) + 28_800., december(20)];
    let mut test = Test::new(cx, 300., move |state| {
        let calls = calls.clone();
        let dots = xs.iter().zip([1, 2, 3]).map(|(x, id)| dot(*x, &[id]));
        DotChart::new(state, "Control chart", "None", Amsterdam, "Work item", dots)
            .group(move |place| {
                let (one, other) = (place(xs[0], 2.).0, place(xs[1], 2.).0);
                match other - one <= 6. {
                    true => vec![dot((xs[0] + xs[1]) / 2., &[1, 2]), dot(xs[2], &[3])],
                    false => vec![dot(xs[0], &[1]), dot(xs[1], &[2]), dot(xs[2], &[3])],
                }
            })
            .on_open(move |dot, _, _| calls.borrow_mut().push(dot.items.clone()))
    });
    assert_eq!(test.points().len(), 2);
    test.press("tab");
    test.press("right");
    test.press("enter");
    assert_eq!(*opened.borrow(), [vec![1, 2]]);
    // The axis stays the one of all dots, and in a wide chart they are apart.
    let handle = test.handle;
    gpui_kit::VisualTestContext::from_window(handle, test.cx)
        .simulate_resize(gpui_kit::size(px(2000.), px(600.)));
    test.window(|_, _| {});
    test.window(|_, _| {});
    assert_eq!(test.points().len(), 3);
}

fn day_of(index: usize) -> f64 {
    december(1) + index as f64 * 86_400.
}

#[gpui_kit::test]
fn overview(cx: &mut TestAppContext) {
    let chosen = Rc::new(RefCell::new((2, 5)));
    let now = chosen.clone();
    let mut test = Test::new(cx, 700., move |_| {
        let (now, set) = (*now.borrow(), now.clone());
        let days = (0..10).map(|at| (day_of(at), 5.)).collect();
        Overview::new("overview", days, now, Amsterdam, move |from, to, _, _| {
            *set.borrow_mut() = (from, to);
        })
    });
    let bounds = test.window(|window, _| window.find("overview").bounds());
    let day = bounds.size.width / 10.;
    let at = |place: f32| bounds.origin + point(day * place, bounds.size.height / 2.);
    let drag = |test: &mut Test, from: f32, to: f32| {
        for (event, place) in [
            ("down", from),
            ("move", (from + to) / 2.),
            ("move", to),
            ("up", to),
        ] {
            let position = at(place);
            test.window(|window, cx| {
                let input = match event {
                    "down" => gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                        position,
                        button: gpui_kit::MouseButton::Left,
                        click_count: 1,
                        ..Default::default()
                    }),
                    "move" => gpui_kit::PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: Some(gpui_kit::MouseButton::Left),
                        ..Default::default()
                    }),
                    _ => gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                        position,
                        button: gpui_kit::MouseButton::Left,
                        click_count: 1,
                        ..Default::default()
                    }),
                };
                window.dispatch_event(input, cx);
            });
        }
        test.window(|window, _| window.refresh());
    };
    // The first day, then the last one past the first, and then a new range.
    drag(&mut test, 2., 4.);
    assert_eq!(*chosen.borrow(), (4, 5));
    drag(&mut test, 6., 1.);
    assert_eq!(*chosen.borrow(), (1, 4));
    drag(&mut test, 6.5, 8.5);
    assert_eq!(*chosen.borrow(), (6, 8));

    // The handle of the first day comes first.
    test.press("tab");
    test.press("left");
    assert_eq!(*chosen.borrow(), (5, 8));
    test.press("home");
    test.press("tab");
    test.press("end");
    assert_eq!(*chosen.borrow(), (0, 9));
    test.press("left");
    assert_eq!(*chosen.borrow(), (0, 8));
}

#[test]
fn names_that_start_the_same() {
    let start = |names: &[&str]| {
        let names: Vec<SharedString> = names.iter().map(|it| it.to_string().into()).collect();
        super::bars::shared_start(&names)
    };
    assert_eq!(start(&["Alpha Sprint 11", "Alpha Sprint 12"]), 13);
    assert_eq!(start(&["Alpha Sprint 1", "Alpha 2"]), 6);
    assert_eq!(start(&["Alpha 1", "Beta 1"]), 0);
    assert_eq!(start(&["Alpha 1", "Alpha "]), 0);
    assert_eq!(start(&["Alpha 1"]), 0);
}

#[test]
fn between_two_lines() {
    let one = [(0., 2.), (2., 4.), (4., 0.), (6., 0.)];
    let other = [(0., 2.), (2., 0.), (4., 4.), (6., 0.)];
    let parts = between(&one, &other);
    let above: Vec<_> = parts.iter().map(|part| part.0).collect();
    assert_eq!(above, [true, false]);
    // They cross halfway.
    assert_eq!(parts[0].1.last(), Some(&(3., 2.)));
    assert_eq!(parts[0].2.last(), Some(&(3., 2.)));
    assert_eq!(parts[1].1.first(), Some(&(3., 2.)));
    assert!(between(&one, &one).is_empty());
}

fn bubbles(state: &Entity<ChartState>) -> BubbleChart {
    let bubble = |x, y, size| Bubble {
        x,
        y,
        size,
        name: format!("AB-{x}-{size}").into(),
    };
    let names = ["Days open", "Comments", "People"].map(Into::into);
    let all = [
        bubble(1_000., 9., 4.),
        bubble(1., 0., 0.),
        bubble(1., 0., 1.),
        bubble(10., 99., 1.),
    ];
    BubbleChart::new(state, "Bubble chart", "Nothing is open", names, all)
}

#[gpui_kit::test]
fn bubble_axes(cx: &mut TestAppContext) {
    let state = cx.update(|cx| cx.new(|cx| ChartState::new(cx)));
    let (points, radii, below) = bubbles(&state).placed((600., 224.));
    // The surface follows the number.
    assert_eq!(radii, [5., 12.5, 12.5, 20.]);
    assert_eq!(points[0], points[1]);
    assert_eq!(below.last().map(String::as_str), Some("1,000"));
    let share = |points: &[(f32, f32)]| {
        let whole = points[3].0 - points[0].0;
        (points[2].0 - points[0].0) / whole
    };
    assert!(share(&points) < 0.02);
    let (points, _, below) = bubbles(&state).bend(Bend::Log).placed((600., 224.));
    assert!((0.2..0.4).contains(&share(&points)));
    assert_eq!(below[0], "0");
    assert!(
        below.len() > 3 && below.last().unwrap() == "1,000",
        "{below:?}"
    );
}

#[gpui_kit::test]
fn bubbles_with_the_keyboard(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    let mut test = Test::new(cx, 600., move |state| {
        let seen = seen.clone();
        bubbles(state).on_open(move |marked, _, _| seen.borrow_mut().push(marked.index))
    });
    test.press("tab");
    // Also the two that are in the same place.
    for _ in 0..4 {
        test.press("right");
        test.press("enter");
    }
    assert_eq!(*opened.borrow(), [1, 2, 3, 0]);
    let spoken = test.spoken().unwrap();
    assert_eq!(
        spoken,
        "AB-1000-4. Days open: 1,000, Comments: 9, People: 4"
    );
}

#[test]
fn a_number_is_not_under_a_line() {
    assert_eq!(bars::above(100., &[104.]), 96.);
    assert_eq!(bars::above(100., &[95.]), 87.);
    assert_eq!(bars::above(100., &[120., 60.]), 100.);
}

#[test]
fn a_smooth_line_stays_between_its_points() {
    let points = [(0., 10.), (10., 90.), (20., 90.), (30., 0.), (40., 5.)];
    let line = bars::smooth(&points);
    for part in points.windows(2) {
        let (low, high) = (part[0].1.min(part[1].1), part[0].1.max(part[1].1));
        let inside = line
            .iter()
            .filter(|at| (part[0].0..=part[1].0).contains(&at.0));
        assert!(inside.clone().count() > 10);
        for (x, y) in inside {
            assert!((low - 0.01..=high + 0.01).contains(y), "{x}: {y}");
        }
    }
    assert_eq!(bars::smooth(&points[..2]), points[..2]);
}

#[test]
fn an_axis_of_years() {
    assert_eq!(
        steps_between((2019., 2025.), 12., true),
        [2019., 2020., 2021., 2022., 2023., 2024., 2025.]
    );
    assert_eq!(steps_between((-3., 4.), 4., false), [-4., -2., 0., 2., 4.]);
    assert_eq!(steps_between((7., 7.), 4., true).first(), Some(&6.));
}

#[gpui_kit::test]
fn many_bars_stay_in_their_place(cx: &mut TestAppContext) {
    let state = cx.update(|cx| cx.new(|cx| ChartState::new(cx)));
    let places = (0..200).map(|it| it.to_string());
    let mut chart = BarChart::new(&state, "Long", "Empty", places);
    for name in ["One", "Two", "Three"] {
        let points = (0..200).map(|it| (f64::from(it), 5.));
        chart = chart.bars(Series::new(name, ChartColour::One, points));
    }
    for width in [440., 1000., 3000.] {
        let mut bars = bars::placed(&chart, (width, 224.));
        bars.sort_by_key(|it| (it.place, it.series));
        for pair in bars.windows(2) {
            let end = pair[0].left + pair[0].width;
            assert!(pair[1].left >= end - 0.01, "{width}: {pair:?}");
        }
    }
}

#[gpui_kit::test]
fn a_scatter_says_its_unit(cx: &mut TestAppContext) {
    let groups = || vec![("Sales".into(), ChartColour::One)];
    let mut test = Test::new(cx, 600., move |state| {
        bubbles(state).groups(groups()).sign(Some("€".into()))
    });
    test.press("tab");
    test.press("right");
    let spoken = test.spoken().unwrap();
    assert!(spoken.contains("Comments: €"), "{spoken}");
    assert!(spoken.contains("Days open: 1"), "{spoken}");
}

#[test]
fn colours_that_someone_chose() {
    let red = Some([241, 91, 80]);
    let found = series_colours(&[None, red, red, Some([128, 128, 128]), None]);
    let seen: std::collections::HashSet<_> = found.iter().map(|it| format!("{it:?}")).collect();
    assert_eq!(seen.len(), 5, "{found:?}");
    assert_eq!(found[3], ChartColour::Quiet);
    // More than there are start again.
    assert_eq!(series_colours(&[None; 10]).len(), 10);
    // This green lies between two of ours, on another side in each theme.
    assert_eq!(series_colours(&[Some([34, 160, 107])]), [ChartColour::Five]);
}
