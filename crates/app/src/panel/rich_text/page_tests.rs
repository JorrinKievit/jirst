//! A page that scrolls by itself.

use std::{cell::RefCell, rc::Rc};

use chrono::NaiveDate;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Div, Entity, MouseButton, Pixels, Point,
    Render, Role, ScrollDelta, TestAppContext, Window,
    base::{Root, TextSelection},
    div, point, px, size,
    test::{ElementSnapshot, TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::adf::{Block, Macro, read};
use serde_json::{Value, json};

use super::{copying::lines_in, headings::task_words, reader::Selection, *};
use crate::theme;

struct Shown {
    reader: Entity<Reader>,
    around: Rc<Around>,
    width: Width,
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = RichText::page("page", &self.reader, self.around.clone(), cx).width(self.width);
        let title = |_: &mut Window, _: &mut App| div().h(px(60.)).into_any_element();
        div().size_full().child(text.above(title))
    }
}

/// What was pressed: the ids of comments, or the name of a heading.
type Pressed = Rc<RefCell<Vec<String>>>;

struct Page<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    reader: Entity<Reader>,
    pressed: Pressed,
}

fn blocks(content: Value) -> Rc<[Block]> {
    read(&json!({"type": "doc", "version": 1, "content": content})).into()
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn line(words: &str) -> Value {
    json!({"type": "paragraph", "content": [text(words)]})
}

fn heading(level: u8, words: &str) -> Value {
    json!({"type": "heading", "attrs": {"level": level}, "content": [text(words)]})
}

fn cell(kind: &str, words: &str) -> Value {
    json!({"type": kind, "content": [line(words)]})
}

fn row(cells: Vec<Value>) -> Value {
    json!({"type": "tableRow", "content": cells})
}

fn table(rows: Vec<Value>) -> Value {
    json!({"type": "table", "content": rows})
}

fn layout(columns: Vec<Value>) -> Value {
    let width = 100. / columns.len() as f32;
    let columns = columns.into_iter().map(
        |content| json!({"type": "layoutColumn", "attrs": {"width": width}, "content": content}),
    );
    json!({"type": "layoutSection", "content": columns.collect::<Vec<_>>()})
}

fn commented(words: &str, id: &str) -> Value {
    json!({"type": "text", "text": words, "marks": [
        {"type": "annotation", "attrs": {"annotationType": "inlineComment", "id": id}}]})
}

/// `words` with a comment that is solved, and one that isn't.
fn around(pressed: &Pressed) -> Around {
    let (opened, copied) = (pressed.clone(), pressed.clone());
    Around {
        open: Rc::new(move |open, _, _| {
            if let Open::Comments(ids) = open {
                opened.borrow_mut().extend(ids.clone());
            }
        }),
        on_heading: Some(Rc::new(move |name, _, _| {
            copied.borrow_mut().push(name.into());
        })),
        comments: Box::new(|id| match id {
            "solved" => Commented::Not,
            _ => Commented::Shown,
        }),
        today: Box::new(|| NaiveDate::from_ymd_opt(2026, 12, 27)),
        ..Around::default()
    }
}

impl<'a> Page<'a> {
    fn new(cx: &'a mut TestAppContext, width: f32, content: Value) -> Page<'a> {
        let pressed = Pressed::default();
        let around = around(&pressed);
        Page::with(cx, width, content, around, pressed)
    }

    fn with(
        cx: &'a mut TestAppContext,
        width: f32,
        content: Value,
        around: Around,
        pressed: Pressed,
    ) -> Page<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
        });
        let reader = cx.update(|cx| cx.new(|cx| Reader::new(blocks(content), cx)));
        let shown = reader.clone();
        let window = cx.open_window(size(px(width), px(600.)), |window, cx| {
            let view = cx.new(|_| Shown {
                reader: shown,
                around: Rc::new(around),
                width: Width::Text,
            });
            Root::new(view, window, cx)
        });
        let mut page = Page {
            cx,
            window: window.into(),
            reader,
            pressed,
        };
        page.frames();
        page
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            window.refresh();
            window.render_frame(cx);
            act(window, cx)
        };
        let result = self.cx.update_window(self.window, act).unwrap();
        self.cx.run_until_parked();
        result
    }

    /// As many as a jump may take.
    fn frames(&mut self) {
        for _ in 0..8 {
            self.window(|window, cx| window.simulate_next_frame(cx));
        }
    }

    fn all(&mut self, name: &'static str) -> Vec<ElementSnapshot> {
        self.window(|window, _| {
            let all = (0..400_usize).flat_map(|index| window.find_all((name, index)));
            all.collect()
        })
    }

    fn labels(&mut self, label: &'static str) -> Vec<Bounds<Pixels>> {
        self.window(|window, _| {
            let all = window.find_all_by_label(label).into_iter();
            all.map(|it| it.bounds()).collect()
        })
    }

    /// The place of a line of text in view.
    fn line(&mut self, words: &str) -> Bounds<Pixels> {
        let reader = self.reader.clone();
        let lines = self.cx.update(|cx| reader.read(cx).lines_in_view());
        let found = lines.into_iter().find(|it| it.0 == words);
        found.expect("it is in view").1
    }

    fn scroll(&mut self, by: f32) {
        let delta = ScrollDelta::Pixels(point(px(0.), px(-by)));
        self.window(|window, cx| window.scroll("page", delta, cx));
        self.frames();
    }

    fn go(&mut self, name: &str) -> bool {
        let reader = self.reader.clone();
        let found = self
            .cx
            .update(|cx| reader.update(cx, |reader, cx| reader.scroll_to_heading(name, cx)));
        self.frames();
        found
    }

    fn selection(&mut self) -> Option<Selection> {
        let reader = self.reader.clone();
        self.cx.update(|cx| reader.read(cx).selection(cx))
    }

    fn select(&mut self, from: Point<Pixels>, to: Point<Pixels>) -> Selection {
        self.window(|window, cx| window.drag(from, to, cx));
        self.frames();
        self.selection().expect("something is selected")
    }
}

#[gpui_kit::test]
fn columns(cx: &mut TestAppContext) {
    let three = layout(vec![
        json!([line("one")]),
        json!([line("two")]),
        json!([line("three")]),
    ]);
    let mut page = Page::new(cx, 1280., json!([three]));
    let columns: Vec<_> = page.all("column").iter().map(|it| it.bounds()).collect();
    let [one, two, three] = columns[..] else {
        panic!("{columns:?}");
    };
    assert_eq!((one.top(), one.size.width), (two.top(), two.size.width));
    assert!(one.right() < two.left() && two.right() < three.left());
    assert!((three.right() - one.left() - px(760.)).abs() < px(1.));
    // The text is in the middle of the window.
    assert_eq!(one.left(), px(260.));
}

#[gpui_kit::test]
fn narrow_columns(cx: &mut TestAppContext) {
    let two = layout(vec![json!([line("one")]), json!([line("two")])]);
    let mut page = Page::new(cx, 640., json!([two]));
    assert_eq!(page.all("column").len(), 0);
    assert!(page.line("one").bottom() <= page.line("two").top());
    assert_eq!(page.line("one").left(), page.line("two").left());
}

/// 2,000 blocks: a heading after every 19 lines, and a picture above some of them.
fn long() -> Value {
    let picture = json!({"type": "mediaSingle", "content": [
        {"type": "media", "attrs": {"id": "a", "width": 300, "height": 200}}]});
    let block = |at: usize| match at % 20 {
        0 => heading(2, &format!("Part {}", at / 20)),
        7 => picture.clone(),
        _ => line(&format!("line {at}, {}", "with more words ".repeat(at % 9))),
    };
    (0..2000).map(block).collect()
}

#[gpui_kit::test]
fn far_heading(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, 1000., long());
    let reader = page.reader.clone();
    let drawn = page.cx.update(|cx| reader.read(cx).lines_in_view().len());
    assert!((5..60).contains(&drawn), "only what is in view is drawn");
    assert_eq!(page.labels("Part 80").len(), 0);
    assert!(page.go("Part-80"));
    let top = |page: &mut Page| page.labels("Part 80")[0].top();
    assert!(top(&mut page).abs() < px(1.), "{:?}", top(&mut page));
    // What is above it was never drawn, and drawing it moves nothing.
    page.scroll(-100.);
    assert!((top(&mut page) - px(100.)).abs() < px(1.));
    page.scroll(100.);
    assert!(top(&mut page).abs() < px(1.));
    assert!(!page.go("Nowhere"));
}

#[gpui_kit::test]
fn pictures_load_after_a_jump(cx: &mut TestAppContext) {
    let is_ready = Rc::new(std::cell::Cell::new(false));
    let ready = is_ready.clone();
    let pressed = Pressed::default();
    let around = Around {
        picture: Box::new(move |_, _| match ready.get() {
            true => Picture::Missing("It is gone".into()),
            false => Picture::Loading,
        }),
        ..around(&pressed)
    };
    // A small one grows for the words when it can't be shown. One is in the block of the heading.
    let picture = json!({"type": "mediaSingle", "content": [
        {"type": "media", "attrs": {"type": "file", "id": "p", "width": 30, "height": 30}}]});
    let mut inside = vec![picture.clone(), heading(2, "Here")];
    inside.extend((0..60).map(|at| line(&format!("line {at}"))));
    let content = json!([picture, line("before"), layout(vec![json!(inside)])]);
    let mut page = Page::with(cx, 1000., content, around, pressed);
    let top = |page: &mut Page| page.labels("Here")[0].top();
    assert!(page.go("Here"));
    assert!(top(&mut page).abs() < px(1.));
    is_ready.set(true);
    page.frames();
    assert!(top(&mut page).abs() < px(1.), "{:?}", top(&mut page));
    // Who scrolls is left alone.
    page.scroll(-50.);
    assert!((top(&mut page) - px(50.)).abs() < px(1.));
}

#[gpui_kit::test]
fn heading_in_view(cx: &mut TestAppContext) {
    let lines = |name: &str| {
        (0..40)
            .map(|at| line(&format!("{name} {at}")))
            .collect::<Vec<_>>()
    };
    let mut inside = vec![heading(2, "A")];
    inside.extend(lines("a"));
    inside.push(heading(2, "B"));
    inside.extend(lines("b"));
    let mut page = Page::new(
        cx,
        1000.,
        json!([layout(vec![json!(inside)]), heading(2, "C")]),
    );
    let here = |page: &mut Page| {
        let reader = page.reader.clone();
        page.cx.update(|cx| {
            let reader = reader.read(cx);
            let here = reader.heading_in_view();
            here.map(|at| reader.headings()[at].words.clone())
        })
    };
    assert_eq!(here(&mut page), None);
    assert!(page.go("A"));
    assert_eq!(here(&mut page).as_deref(), Some("A"));
    page.scroll(200.);
    assert_eq!(here(&mut page).as_deref(), Some("A"));
    assert!(page.go("B"));
    assert_eq!(here(&mut page).as_deref(), Some("B"));
    page.scroll(-100.);
    assert_eq!(here(&mut page).as_deref(), Some("A"));

    // In a table it stands below the first row after a jump.
    let mut rows = vec![row(vec![cell("tableHeader", "head")])];
    for at in 0..40 {
        let words = heading(3, &format!("Row {at}"));
        rows.push(row(vec![json!({"type": "tableCell", "content": [words]})]));
    }
    let new = blocks(json!([table(rows)]));
    let reader = page.reader.clone();
    page.cx
        .update(|cx| reader.update(cx, |reader, cx| reader.show(new, cx)));
    page.frames();
    assert!(page.go("Row-20"));
    assert_eq!(here(&mut page).as_deref(), Some("Row 20"));
}

#[gpui_kit::test]
fn high_heading_row(cx: &mut TestAppContext) {
    let high: Vec<_> = (0..40).map(|at| line(&format!("head {at}"))).collect();
    let mut rows = vec![row(vec![json!({"type": "tableHeader", "content": high})])];
    rows.extend((0..40).map(|at| row(vec![cell("tableCell", &format!("row {at}"))])));
    let mut page = Page::new(cx, 1000., json!([table(rows)]));
    let mut seen = std::collections::HashSet::new();
    for _ in 0..12 {
        let reader = page.reader.clone();
        let lines = page.cx.update(|cx| reader.read(cx).lines_in_view());
        seen.extend(lines.into_iter().map(|it| it.0));
        page.scroll(300.);
    }
    assert!((0..40).all(|at| seen.contains(&format!("row {at}"))));
}

#[gpui_kit::test]
fn jump_into_a_table_in_a_table(cx: &mut TestAppContext) {
    let mut inside: Vec<_> = (0..30)
        .map(|at| row(vec![cell("tableCell", &format!("in {at}"))]))
        .collect();
    inside.insert(0, row(vec![cell("tableHeader", "inner head")]));
    let deep = json!({"type": "paragraph", "content": [commented("deep", "one")]});
    inside.insert(
        15,
        row(vec![json!({"type": "tableCell", "content": [deep]})]),
    );
    let after = json!({"type": "paragraph", "content": [commented("after", "two")]});
    let mut content = vec![table(inside), after];
    content.extend((0..60).map(|at| line(&format!("more {at}"))));
    let rows = vec![
        row(vec![cell("tableHeader", "outer head")]),
        row(vec![json!({"type": "tableCell", "content": content})]),
    ];
    let mut page = Page::new(cx, 1000., json!([table(rows)]));
    for (id, label, above) in [
        ("one", "Comment on: deep", "inner head"),
        ("two", "Comment on: after", "outer head"),
    ] {
        let reader = page.reader.clone();
        page.cx
            .update(|cx| reader.update(cx, |reader, cx| reader.scroll_to_comment(id, cx)));
        page.frames();
        let top = page.labels(label)[0].top();
        let head = page.line(above).bottom();
        // The padding of a cell and its line are between them.
        assert!(
            top >= head && top < head + px(12.),
            "{id}: {top:?} {head:?}"
        );
    }
}

#[gpui_kit::test]
fn heading_deep_in_a_block(cx: &mut TestAppContext) {
    let mut inside: Vec<_> = (0..40).map(|at| line(&format!("line {at}"))).collect();
    inside.push(heading(3, "Deep"));
    inside.extend((0..40).map(|at| line(&format!("below {at}"))));
    let expand = json!({"type": "expand", "attrs": {"title": "More"}, "content": inside});
    let columns = layout(vec![
        json!([line("first")]),
        json!([heading(3, "Deep"), expand]),
    ]);
    let mut page = Page::new(cx, 1000., json!([line("start"), columns]));
    // The second one with these words, in an expand that was closed.
    assert!(page.go("Deep.1"));
    assert_eq!(page.all("expand")[0].expanded(), Some(true));
    let tops = page.labels("Deep");
    assert!(tops.iter().any(|it| it.top().abs() < px(1.)), "{tops:?}");
}

#[gpui_kit::test]
fn copy_link_of_a_heading(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, 1000., json!([heading(1, "Same"), heading(1, "Same")]));
    let at = page.labels("Copy link to Same");
    assert_eq!(at.len(), 2);
    page.window(|window, cx| window.drag(at[1].center(), at[1].center(), cx));
    assert_eq!(*page.pressed.borrow(), ["Same.1"]);
}

#[gpui_kit::test]
fn wide_table(cx: &mut TestAppContext) {
    let cells = |kind: &str| (0..40).map(|at| cell(kind, &format!("c{at}"))).collect();
    let mut rows = vec![row(cells("tableHeader"))];
    for _ in 0..40 {
        let mut next: Vec<Value> = cells("tableCell");
        next[0] = cell("tableHeader", "name");
        rows.push(row(next));
    }
    let mut page = Page::new(cx, 1000., json!([table(rows), line("below")]));
    let label = page.all("grid")[0].label().map(String::from);
    assert_eq!(label.as_deref(), Some("table, 41 rows, 40 columns"));
    let view = page.all("table")[0].bounds();
    assert_eq!(view.size.width, px(760.));
    let of = |page: &mut Page, role: Role| {
        let all = page
            .all("cell")
            .into_iter()
            .filter(|it| it.role() == Some(role));
        all.map(|it| it.bounds()).collect::<Vec<_>>()
    };
    // Sideways: the first column stays, the others go. Down: the first row stays.
    let left = of(&mut page, Role::RowHeader)[0].left();
    let delta = ScrollDelta::Pixels(point(px(-500.), px(0.)));
    page.window(|window, cx| window.scroll("page", delta, cx));
    page.frames();
    // The line at the edge of the table is one pixel.
    let left = left - px(1.);
    assert_eq!(of(&mut page, Role::RowHeader)[0].left(), left);
    assert!(of(&mut page, Role::Cell)[0].left() < left);
    page.scroll(300.);
    let heads = of(&mut page, Role::ColumnHeader);
    assert!(heads.iter().all(|it| it.top() == px(0.)), "{:?}", heads[0]);
    // The corner stays in both directions.
    assert!(heads.iter().any(|it| it.left() == left));
    // At its end the headings go along with the table.
    page.scroll(5000.);
    let bottom = page.all("grid")[0].bounds().bottom();
    let heads = of(&mut page, Role::ColumnHeader);
    assert!(heads.iter().all(|it| it.bottom() <= bottom));
}

/// 41 rows with headings at both sides. `special` gives what stands in a cell.
fn big_table(columns: usize, special: impl Fn(usize, usize) -> Option<Value>) -> Value {
    let rows = (0..41).map(|down| {
        let cells = (0..columns).map(|across| {
            let kind = match down == 0 || across == 0 {
                true => "tableHeader",
                false => "tableCell",
            };
            let words = special(down, across).unwrap_or_else(|| text("words"));
            json!({"type": kind, "content": [{"type": "paragraph", "content": [words]}]})
        });
        row(cells.collect())
    });
    table(rows.collect())
}

#[gpui_kit::test]
fn jump_into_a_table(cx: &mut TestAppContext) {
    let big = big_table(40, |down, across| match (down, across) {
        (20, 30) => Some(commented("here", "one")),
        (30, 0) => Some(commented("beside", "two")),
        (0, 35) => Some(commented("above", "three")),
        _ => None,
    });
    let mut lines = vec![line("before"), big];
    lines.extend((0..50).map(|at| line(&format!("after {at}"))));
    let mut page = Page::new(cx, 1000., json!(lines));
    let view = page.all("table")[0].bounds();
    for (id, label) in [
        ("one", "Comment on: here"),
        ("two", "Comment on: beside"),
        ("three", "Comment on: above"),
        ("one", "Comment on: here"),
    ] {
        let reader = page.reader.clone();
        let found = page
            .cx
            .update(|cx| reader.update(cx, |reader, cx| reader.scroll_to_comment(id, cx)));
        assert!(found);
        page.frames();
        let words = page.labels(label)[0];
        let cells = page.all("cell");
        let of = |role: Role| cells.iter().find(|it| it.role() == Some(role)).unwrap();
        let (head, side) = (
            of(Role::ColumnHeader).bounds(),
            of(Role::RowHeader).bounds(),
        );
        assert!(words.right() <= view.right(), "{id}: {words:?}");
        if id == "three" {
            // Not further than needed: its own row, and the first one below it.
            assert_eq!(head.top(), px(0.));
            let next = cells.iter().find(|it| it.role() == Some(Role::RowHeader));
            // The words come to the top, so the padding above them is gone.
            let below = head.bottom() - next.unwrap().bounds().top();
            assert!(below >= px(0.) && below < px(8.), "{below:?}");
        } else {
            assert_eq!(head.top(), px(0.));
            let below = words.top() - head.bottom();
            assert!(
                below > px(-1.) && below < px(1.),
                "{id}: {words:?} {head:?}"
            );
        }
        if id != "two" {
            assert!(words.left() >= side.right(), "{id}: {words:?} {side:?}");
        }
    }
}

#[gpui_kit::test]
fn nothing_below_fixed_cells(cx: &mut TestAppContext) {
    let big = big_table(4, |down, across| match (down, across) {
        (0, 2) => Some(commented("top", "head")),
        (2..=30, 0) => {
            let id = format!("side {down}");
            Some(commented(&id, &id))
        }
        (2..=30, 2) => {
            let id = format!("low {down}");
            Some(commented(&id, &id))
        }
        _ => None,
    });
    let mut page = Page::new(cx, 1000., json!([big.clone()]));
    page.scroll(500.);
    // What is pressed on a heading is the heading, also between its words.
    let head = page.labels("Comment on: top")[0];
    for down in 0..30 {
        let at = point(head.center().x, px(down as f32));
        page.window(|window, cx| window.drag(at, at, cx));
    }
    let pressed = page.pressed.borrow().clone();
    assert!(pressed.iter().all(|id| id == "head"), "{pressed:?}");
    assert!(!pressed.is_empty());

    // The same for the first column, with the rest scrolled sideways.
    let wide = big_table(12, |down, across| match (down, across) {
        (2..=30, 0) => Some(commented("side", "side")),
        (2..=30, 1..=5) => Some(commented("low", "low")),
        _ => None,
    });
    let new = blocks(json!([wide]));
    let reader = page.reader.clone();
    page.cx
        .update(|cx| reader.update(cx, |reader, cx| reader.show(new, cx)));
    page.frames();
    page.scroll(-5000.);
    let sideways = ScrollDelta::Pixels(point(px(-130.), px(0.)));
    page.window(|window, cx| window.scroll("page", sideways, cx));
    page.frames();
    let side = page.labels("Comment on: side")[0];
    page.pressed.borrow_mut().clear();
    for across in 0..12 {
        let at = point(side.left() + px(across as f32 * 8.), side.center().y);
        page.window(|window, cx| window.drag(at, at, cx));
    }
    let pressed = page.pressed.borrow().clone();
    assert!(
        !pressed.is_empty() && pressed.iter().all(|id| id == "side"),
        "{pressed:?}"
    );
    let new = blocks(json!([big]));
    page.cx
        .update(|cx| reader.update(cx, |reader, cx| reader.show(new, cx)));
    page.frames();
    page.scroll(500.);

    // Back with the keyboard: what has the focus isn't below the first row, nor beside it.
    page.window(|window, cx| window.press("tab", cx));
    for _ in 0..40 {
        page.window(|window, cx| window.press("tab", cx));
    }
    for _ in 0..30 {
        page.window(|window, cx| window.press("shift-tab", cx));
        page.pressed.borrow_mut().clear();
        // It says which one has the focus.
        page.window(|window, cx| window.press("enter", cx));
        let id = page.pressed.borrow().concat();
        let head = page.all("cell")[0].bounds();
        let label: &'static str = format!("Comment on: {id}").leak();
        let it = page.labels(label)[0];
        assert!(it.top() > head.bottom() - px(1.), "{id}: {it:?} {head:?}");
        assert!(it.bottom() <= px(600.), "{id}: {it:?}");
    }
}

#[gpui_kit::test]
fn merged_cells(cx: &mut TestAppContext) {
    let tall = json!({"type": "tableHeader", "attrs": {"rowspan": 2}, "content": [line("tall")]});
    let mut rows = vec![
        row(vec![tall, cell("tableHeader", "head")]),
        row(vec![cell("tableCell", "beside")]),
    ];
    rows.extend((0..60).map(|_| row(vec![cell("tableHeader", "a"), cell("tableCell", "b")])));
    let mut table = table(rows);
    table["attrs"] = json!({"isNumberColumnEnabled": true});
    let mut page = Page::new(cx, 1000., json!([table]));
    // The numbers fill their column, up to the first cell.
    let edge = page.all("cell")[0].bounds().left();
    let numbers = page.all("number");
    assert_eq!(numbers.len(), 62);
    assert!(numbers.iter().all(|it| it.bounds().right() == edge));
    page.scroll(400.);
    let heads: Vec<_> = page.all("cell").into_iter().collect();
    let heads: Vec<_> = heads
        .iter()
        .filter(|it| it.role() == Some(Role::ColumnHeader))
        .map(|it| it.bounds())
        .collect();
    assert_eq!(heads.len(), 2, "each is drawn once");
    assert!(heads.iter().all(|it| it.top() == px(0.)));
    assert!(heads[0].size.height > heads[1].size.height);
}

#[gpui_kit::test]
fn select_over_blocks(cx: &mut TestAppContext) {
    let rows = vec![
        row(vec![cell("tableHeader", "x"), cell("tableHeader", "y")]),
        row(vec![cell("tableCell", "1 < 2"), cell("tableCell", "2")]),
    ];
    let bold = json!({"type": "text", "text": "bold", "marks": [{"type": "strong"}]});
    let mixed = json!({"type": "paragraph", "content": [text("a "), bold]});
    let mut page = Page::new(cx, 1000., json!([heading(2, "Title"), mixed, table(rows)]));
    let start = page.labels("Title")[0].origin + point(px(1.), px(5.));
    let end = page.all("cell").last().unwrap().bounds();
    let end = point(end.right() - px(2.), end.center().y);
    let selected = page.select(start, end);
    assert_eq!(selected.plain, "Title\na bold\nx\ty\n1 < 2\t2");
    assert!(
        selected
            .html
            .starts_with("<h2>Title</h2><p>a <b>bold</b></p><table><tr><th")
    );
    assert!(selected.html.contains(">1 &lt; 2</"), "{}", selected.html);
    page.window(|window, cx| window.press("secondary-c", cx));
    let copied = page.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied, Some(selected.plain));
}

#[gpui_kit::test]
fn copied_cells_keep_their_column(cx: &mut TestAppContext) {
    let tall = json!({"type": "tableCell", "attrs": {"rowspan": 2}, "content": [line("tall")]});
    let wide = json!({"type": "tableCell", "attrs": {"colspan": 2}, "content": [line("wide")]});
    let of = |words: &[&str]| {
        let cells = words.iter().map(|it| match *it {
            "" => json!({"type": "tableCell", "content": [{"type": "paragraph"}]}),
            words => cell("tableCell", words),
        });
        cells.collect::<Vec<_>>()
    };
    let broken = json!({"type": "paragraph", "content": [
        text("one"), {"type": "hardBreak"}, text("two")]});
    let rows = vec![
        row(of(&["", "A", "B"])),
        row(of(&["1", "", "3"])),
        row(vec![tall, cell("tableCell", "x"), cell("tableCell", "y")]),
        row(of(&["b", "c"])),
        row(vec![wide, cell("tableCell", "z")]),
    ];
    let mut page = Page::new(cx, 1000., json!([table(rows), broken]));
    let first = page.all("cell")[0].bounds();
    let end = page.line("one\ntwo");
    let to = point(end.left() + px(300.), end.bottom() - px(3.));
    let selected = page.select(first.origin + point(px(9.), px(9.)), to);
    assert_eq!(
        selected.plain,
        "\tA\tB\n1\t\t3\ntall\tx\ty\n\tb\tc\nwide\t\tz\none\ntwo"
    );
    assert_eq!(
        selected.html.matches("<td").count(),
        13,
        "{}",
        selected.html
    );
    assert!(
        selected.html.ends_with("<p>one<br>two</p>"),
        "{}",
        selected.html
    );
    page.window(|window, cx| window.press("secondary-c", cx));
    let copied = page.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied, Some(selected.plain));

    // From the middle of a row, over a part of one, and in one cell.
    let from = |page: &mut Page, words: &str| page.line(words).origin + point(px(0.), px(5.));
    let end = |page: &mut Page, words: &str| from(page, words) + point(px(60.), px(0.));
    let (x, y, c) = (
        from(&mut page, "x"),
        end(&mut page, "y"),
        end(&mut page, "c"),
    );
    assert_eq!(page.select(x, c).plain, "x\ty\nb\tc");
    assert_eq!(page.select(x, y).plain, "x\ty");
}

#[gpui_kit::test]
fn copied_row_without_cells(cx: &mut TestAppContext) {
    let tall = |words: &str| json!({"type": "tableCell", "attrs": {"rowspan": 2}, "content": [line(words)]});
    let rows = vec![
        row(vec![tall("a"), tall("b")]),
        row(vec![]),
        row(vec![cell("tableCell", "c")]),
    ];
    let mut page = Page::new(
        cx,
        1000.,
        json!([line("before"), table(rows), line("after")]),
    );
    let from = page.line("before").origin + point(px(1.), px(5.));
    let to = page.line("after").origin + point(px(60.), px(5.));
    let selected = page.select(from, to);
    assert_eq!(selected.plain, "before\na\tb\nc\nafter");
    assert_eq!(
        selected.html.matches("<tr>").count(),
        3,
        "{}",
        selected.html
    );
}

#[gpui_kit::test]
fn selection_stays_out_of_view(cx: &mut TestAppContext) {
    let lines: Value = (0..500).map(|at| line(&format!("line {at}"))).collect();
    let mut page = Page::new(cx, 1000., lines);
    let from = page.line("line 1").origin + point(px(1.), px(5.));
    // Hold the button, scroll far down, and let go there.
    page.window(|window, cx| {
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(from + point(px(100.), px(30.)), Some(MouseButton::Left), cx);
    });
    // A wheel event of a test lets go of the button, so scroll the list itself.
    let reader = page.reader.clone();
    page.cx.update(|cx| {
        reader.update(cx, |reader, cx| {
            reader.list().scroll_by(px(3000.));
            cx.notify();
        });
    });
    page.frames();
    let to = point(px(500.), px(300.));
    page.window(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    page.window(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    page.frames();
    let selected = page.selection().unwrap().plain;
    let lines: Vec<_> = selected.lines().collect();
    assert_eq!(lines[0], "line 1");
    assert!(lines.len() > 80, "{}", lines.len());
    // Every line between them, also those that were never drawn.
    for (at, line) in lines[..lines.len() - 1].iter().enumerate() {
        assert_eq!(*line, format!("line {}", at + 1));
    }
    let all = page.window(TextSelection::selected_text);
    assert_eq!(all, selected);
}

/// Copying counts the same lines as drawing.
#[gpui_kit::test]
fn all_that_is_drawn_can_be_copied(cx: &mut TestAppContext) {
    for json in [
        include_str!("../../../../core/src/adf/confluence.json"),
        include_str!("usual.json"),
        include_str!("worst.json"),
    ] {
        let document: Value = serde_json::from_str(json).unwrap();
        let blocks: Vec<_> = read(&document);
        let count = blocks.len();
        let mut drawn_blocks = 0;
        let mut page = Page::new(cx, 1000., document["content"].clone());
        // Once more with every expand open.
        for index in (0..count).chain(0..count) {
            let reader = page.reader.clone();
            drawn_blocks += 1;
            if drawn_blocks == count + 1 {
                page.cx.update(|cx| reader.read(cx).open_all());
            }
            page.cx.update(|cx| {
                reader.update(cx, |reader, cx| {
                    let to = gpui_kit::ListOffset {
                        item_ix: index + 1,
                        offset_in_item: px(0.),
                    };
                    reader.list().scroll_to(to);
                    cx.notify();
                });
            });
            page.window(|_, _| ());
            let found = page.cx.update(|cx| reader.read(cx).drawn_and_counted(cx));
            for (drawn, counted) in found {
                assert_eq!(drawn, counted, "block {index}");
            }
        }
    }
}

#[test]
fn lines_of_a_block() {
    let content = json!([
        {"type": "expand", "content": [line("a"), {"type": "codeBlock"}]},
        layout(vec![json!([line("a")]), json!([heading(1, "b"), {"type": "rule"}])]),
    ]);
    assert_eq!(lines_in(&blocks(content)), 5);
}

#[gpui_kit::test]
fn comments(cx: &mut TestAppContext) {
    let words = json!({"type": "paragraph", "content": [
        text("a "), commented("open", "one"), text(" b "), commented("done", "solved")]});
    let far = json!({"type": "paragraph", "content": [text("so "), commented("far", "two")]});
    let mut lines = vec![words];
    lines.extend((0..200).map(|at| line(&format!("line {at}"))));
    lines.push(far);
    lines.extend((0..50).map(|at| line(&format!("end {at}"))));
    let mut page = Page::new(cx, 1000., lines.into());
    assert_eq!(page.labels("done").len(), 0);
    let at = page.labels("Comment on: open")[0].center();
    page.window(|window, cx| window.drag(at, at, cx));
    assert_eq!(*page.pressed.borrow(), ["one"]);
    let reader = page.reader.clone();
    let go = |page: &mut Page, id: &str| {
        page.cx
            .update(|cx| reader.update(cx, |reader, cx| reader.scroll_to_comment(id, cx)))
    };
    assert!(go(&mut page, "two"));
    page.frames();
    assert!(page.labels("Comment on: far")[0].top().abs() < px(1.));
    assert!(!go(&mut page, "gone"));
}

#[gpui_kit::test]
fn new_version(cx: &mut TestAppContext) {
    let expand = |title: &str| json!({"type": "expand", "attrs": {"title": title}, "content": [line("inside")]});
    let mut lines: Vec<_> = (0..100).map(|at| line(&format!("line {at}"))).collect();
    lines.insert(51, expand("More"));
    lines.insert(50, heading(2, "Here"));
    let mut page = Page::new(cx, 1000., lines.clone().into());
    page.go("Here");
    page.window(|window, cx| window.click(("expand", 1_usize), cx));
    page.frames();
    let top = page.labels("Here")[0].top();
    // Ten blocks above it, and one changed below it.
    lines[90] = line("changed");
    for _ in 0..10 {
        lines.insert(3, line("new"));
    }
    let reader = page.reader.clone();
    let new = blocks(lines.into());
    page.cx
        .update(|cx| reader.update(cx, |reader, cx| reader.show(new, cx)));
    page.frames();
    assert_eq!(page.labels("Here")[0].top(), top);
    assert_eq!(page.all("expand")[0].expanded(), Some(true));
}

#[gpui_kit::test]
fn line_above_an_open_expand(cx: &mut TestAppContext) {
    let expand = |title: &str| json!({"type": "expand", "attrs": {"title": title}, "content": [line(title)]});
    let mut inside = vec![
        line("first"),
        expand("More"),
        expand("Other"),
        expand("More"),
    ];
    let mut page = Page::new(cx, 1000., json!([layout(vec![json!(inside)])]));
    page.window(|window, cx| window.click(("expand", 3_usize), cx));
    inside.insert(0, line("new"));
    inside.insert(2, line("new too"));
    let new = blocks(json!([layout(vec![json!(inside)])]));
    let reader = page.reader.clone();
    page.cx
        .update(|cx| reader.update(cx, |reader, cx| reader.show(new, cx)));
    page.frames();
    let open: Vec<_> = page.all("expand").iter().map(|it| it.expanded()).collect();
    assert_eq!(open, [Some(false), Some(false), Some(true)]);
}

#[gpui_kit::test]
fn open_expand_scrolls_away(cx: &mut TestAppContext) {
    let mut lines: Vec<_> = (0..200).map(|at| line(&format!("line {at}"))).collect();
    let inside = json!([line("inside")]);
    lines.insert(
        0,
        json!({"type": "expand", "attrs": {"title": "More"}, "content": inside}),
    );
    let mut page = Page::new(cx, 1000., lines.into());
    page.window(|window, cx| window.click(("expand", 1_usize), cx));
    page.scroll(4000.);
    assert_eq!(page.all("expand").len(), 0);
    page.scroll(-4000.);
    assert_eq!(page.all("expand")[0].expanded(), Some(true));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let lines: Value = (0..200).map(|at| line(&format!("line {at}"))).collect();
    let mut page = Page::new(cx, 1000., lines);
    let top = |page: &mut Page| {
        let reader = page.reader.clone();
        page.cx
            .update(|cx| reader.read(cx).list().logical_scroll_top())
    };
    page.window(|window, cx| window.press("tab", cx));
    let mut before = top(&mut page).item_ix;
    for key in ["pagedown", "space", "end"] {
        page.window(|window, cx| window.press(key, cx));
        page.frames();
        let now = top(&mut page).item_ix;
        assert!(now > before, "{key}");
        before = now;
    }
    page.window(|window, cx| window.press("home", cx));
    page.frames();
    assert_eq!(top(&mut page).item_ix, 0);
}

#[gpui_kit::test]
fn tab_scrolls(cx: &mut TestAppContext) {
    // One high block, so all of it is drawn. The expand is below the edge of the window.
    let mut inside: Vec<_> = (0..24).map(|at| line(&format!("line {at}"))).collect();
    inside.push(json!({"type": "expand", "attrs": {"title": "More"}, "content": [line("in it")]}));
    let panel = json!({"type": "panel", "attrs": {"panelType": "info"}, "content": inside});
    let mut page = Page::new(cx, 1000., json!([panel]));
    assert!(page.labels("More")[0].top() > px(600.));
    page.window(|window, cx| window.press("tab", cx));
    page.window(|window, cx| window.press("tab", cx));
    page.frames();
    let expand = page.labels("More")[0];
    assert!(
        expand.top() > px(0.) && expand.bottom() <= px(600.),
        "{expand:?}"
    );
}

struct Answers;

impl Macros for Answers {
    fn view(&self, one: &Macro, _: Seat, _: &mut Window, _: &mut App) -> Option<macros::Shown> {
        let known: Div = div().h(px(33.));
        let known = known.id("answer").test_support().into_any_element();
        ["toc", "chart"]
            .contains(&&*one.key)
            .then_some(macros::Shown::Whole(known))
    }
}

#[gpui_kit::test]
fn macros(cx: &mut TestAppContext) {
    let one = |kind: &str, key: &str, content: Value| {
        let about = json!({"macroMetadata": {"title": format!("The {key}")}});
        json!({"type": kind, "attrs": {"extensionKey": key, "parameters": about}, "content": content})
    };
    let pressed = Pressed::default();
    let around = Around {
        macros: Some(Rc::new(Answers)),
        ..around(&pressed)
    };
    let content = json!([
        one("extension", "toc", json!([])),
        one("bodiedExtension", "excerpt", json!([heading(2, "In it")])),
        heading(2, "After"),
    ]);
    let mut page = Page::with(cx, 1000., content, around, pressed);
    assert_eq!(
        page.window(|window, _| window.find("answer").bounds().size.height),
        px(33.)
    );
    assert_eq!(page.labels("The excerpt").len(), 1);
    assert_eq!(page.labels("In it").len(), 1);
    assert_eq!(page.labels("The toc").len(), 0);
}

#[gpui_kit::test]
fn late_tasks_and_spoken(cx: &mut TestAppContext) {
    let level = json!({"type": "heading", "attrs": {"level": 4}, "content": [text("Four")]});
    let small = table(vec![
        row(vec![cell("tableCell", "a"), cell("tableCell", "b")]),
        row(vec![cell("tableCell", "a"), cell("tableCell", "b")]),
        row(vec![cell("tableCell", "a"), cell("tableCell", "b")]),
    ]);
    let expand = json!({"type": "expand", "attrs": {"title": "More"}, "content": [line("x")]});
    let mut page = Page::new(cx, 1000., json!([level, small, expand]));
    let heads = page.all("heading");
    assert_eq!(
        (heads[0].role(), heads[0].label()),
        (Some(Role::Heading), Some("Four"))
    );
    let grid = page.all("grid").remove(0);
    assert_eq!(
        (grid.role(), grid.label()),
        (Some(Role::Table), Some("table, 3 rows, 2 columns"))
    );
    let head = page.all("expand").remove(0);
    assert_eq!((head.label(), head.expanded()), (Some("More"), Some(false)));

    // Only the day of a task that isn't done, and only when it has passed.
    let around = around(&Pressed::default());
    page.window(|_, cx| {
        let late = |day: u32, done: bool| {
            let task = Task {
                done,
                text: vec![Inline::Date(
                    NaiveDate::from_ymd_opt(2026, 12, day).unwrap(),
                )],
                depth: 0,
                at: 0,
            };
            let (words, is_said) = task_words(&task, &around, cx);
            let is_red = words.colour_of_first() == Some(cx.roles().danger);
            assert_eq!(is_red, is_said);
            is_red
        };
        assert!(late(26, false));
        assert!(!late(27, false));
        assert!(!late(26, true));
    });
}

/// A comment on words says which letters they are, so those are counted as Confluence does.
#[gpui_kit::test]
fn selected_letters(cx: &mut TestAppContext) {
    let raised = json!({"type": "text", "text": "12", "marks": [
        {"type": "subsup", "attrs": {"type": "sup"}}]});
    let named = json!({"type": "mention", "attrs": {"id": "1", "text": "@Kim"}});
    let url = "https://example.atlassian.net/browse/AB-1";
    let titled = json!({"type": "text", "text": url,
        "marks": [{"type": "link", "attrs": {"href": url}}]});
    let content = json!([
        line("First"),
        {"type": "paragraph", "content": [text("a\tb"), raised, text(" with "), named,
            text(" after")]},
        {"type": "expand", "attrs": {"title": "More"}, "content": [line("Closed")]},
        {"type": "codeBlock", "content": [text("let a;\nlet b;")]},
        {"type": "paragraph", "content": [titled]},
        line("Last"),
    ]);
    let doc = json!({"type": "doc", "version": 1, "content": content});
    let all = jirst_core::wiki::comments::letters(&doc);
    let pressed = Pressed::default();
    let mut around = around(&pressed);
    around.title = Box::new(|_| {
        Some(Title {
            text: "A work item".into(),
            status: None,
        })
    });
    let mut page = Page::with(cx, 900., content, around, pressed);
    let mut chosen = |from: &str, to: &str| {
        let (from, to) = (page.line(from), page.line(to));
        let y = point(px(0.), px(6.));
        page.select(from.origin + y, to.top_right() + y + point(px(-1.), px(0.)));
        let reader = page.reader.clone();
        let it = page
            .window(|_, cx| reader.read(cx).selected_letters(cx))
            .unwrap();
        assert_eq!(it.all, all);
        it.all[it.range.unwrap()].iter().collect::<String>()
    };
    assert_eq!(chosen("First", "First"), "First");
    assert_eq!(chosen("Last", "Last"), "Last");
    let whole: String = all.iter().collect();
    assert_eq!(chosen("First", "Last"), whole);
}

impl Page<'_> {
    fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.window(|window, cx| window.press(key, cx));
            self.frames();
        }
    }

    fn turn_caret(&mut self) -> Option<bool> {
        let reader = self.reader.clone();
        let done = self.window(|window, cx| Reader::turn_caret(&reader, window, cx));
        self.frames();
        done
    }

    fn selected(&mut self) -> Option<String> {
        self.selection().map(|it| it.plain)
    }
}

#[gpui_kit::test]
fn select_with_the_keyboard(cx: &mut TestAppContext) {
    let content = json!([
        line("One two three"),
        {"type": "expand", "attrs": {"title": "More"}, "content": [line("Closed")]},
        table(vec![row(vec![cell("tableCell", "left"), cell("tableCell", "right")])]),
        line("Last"),
    ]);
    let mut page = Page::new(cx, 900., content);
    page.press("shift-right");
    assert_eq!(
        page.selected(),
        None,
        "without a caret the keys only scroll"
    );
    assert_eq!(page.turn_caret(), Some(true));
    page.press("right right right right shift-right shift-right shift-right");
    assert_eq!(page.selected().as_deref(), Some("two"));
    // Back over where it started.
    page.press("shift-left shift-left shift-left shift-left");
    assert_eq!(page.selected(), None, "only a space");
    page.press("shift-home");
    assert_eq!(page.selected().as_deref(), Some("One "));
    page.press("end shift-home");
    assert_eq!(page.selected().as_deref(), Some("One two three"));

    // Past what is closed, from cell to cell.
    page.press("end right shift-end");
    assert_eq!(page.selected().as_deref(), Some("left"));
    page.press("right right shift-end");
    assert_eq!(page.selected().as_deref(), Some("right"));
    page.press("right down home shift-end");
    assert_eq!(page.selected().as_deref(), Some("Last"));

    // Ctrl+C takes it as when the mouse selected it, and a press elsewhere ends it.
    let whole = page.window(TextSelection::selected_text);
    assert_eq!(whole, "Last");
    let at = page.line("Last").origin + point(px(2.), px(6.));
    page.window(|window, cx| window.drag(at, at, cx));
    page.frames();
    assert_eq!(page.selected(), None);
    page.press("shift-left");
    assert_eq!(page.selected(), None, "the caret is gone too");
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn select_by_word_and_to_the_end(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, 900., long());
    assert_eq!(page.turn_caret(), Some(true));
    page.press("ctrl-shift-right");
    assert_eq!(page.selected().as_deref(), Some("Part "));
    page.press("ctrl-end");
    let reader = page.reader.clone();
    let has_caret_in_view = |page: &mut Page| {
        page.window(|_, cx| {
            let reader = reader.read(cx);
            let at = reader.place(reader.caret.get().unwrap().at).unwrap();
            let id = reader.id_of(at.block);
            let drawn = reader.drawn.borrow();
            let mut seen = drawn.iter().filter(|it| it.is_seen());
            seen.any(|it| (Some(it.at.0), it.at.1) == (id, at.line))
        })
    };
    assert!(has_caret_in_view(&mut page));
    page.press("shift-home");
    let last = page.selected().unwrap();
    assert!(last.starts_with("line 1999"), "{last}");
    // It scrolls along, over pictures too.
    for _ in 0..40 {
        page.press("up");
        assert!(has_caret_in_view(&mut page));
    }
    page.press("ctrl-home");
    assert!(has_caret_in_view(&mut page));
    for _ in 0..40 {
        page.press("down");
        assert!(has_caret_in_view(&mut page));
    }
    // Scrolled away with the mouse, it goes on from what is in view, and Shift takes all between.
    page.scroll(5000.);
    page.press("shift-down");
    assert!(has_caret_in_view(&mut page));
    assert!(page.selected().unwrap().lines().count() > 50);
}

/// The mouse selects, and the keyboard goes on from there.
#[gpui_kit::test]
fn caret_at_what_the_mouse_selected(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, 900., json!([line("First"), line("Second")]));
    let at = page.line("First");
    let y = point(px(0.), px(6.));
    page.select(at.origin + y, at.top_right() + y + point(px(-1.), px(0.)));
    assert_eq!(page.turn_caret(), Some(true));
    assert_eq!(page.selected().as_deref(), Some("First"));
    page.press("shift-right shift-end");
    assert_eq!(page.selected().as_deref(), Some("First\nSecond"));
    page.press("escape");
    assert_eq!(page.selected(), None);
    assert!(!page.window(TextSelection::has_selection));

    let mut page = Page::new(page.cx, 900., json!([{"type": "rule"}]));
    assert_eq!(page.turn_caret(), None);
}

/// Text that something else stands for, such as the table of a chart, isn't on the screen.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn caret_past_what_is_not_shown(cx: &mut TestAppContext) {
    let chart = |first: &str| {
        json!({"type": "bodiedExtension", "attrs": {"extensionKey": "chart"},
            "content": [line(first), line("hidden too")]})
    };
    let mut content = vec![
        chart("before all"),
        line("Above"),
        chart("hidden"),
        line("Below"),
    ];
    // Far enough that the last one was never drawn.
    content.extend((0..60).map(|at| line(&format!("line {at}"))));
    content.extend([chart("late"), line("Last"), chart("after all")]);
    let pressed = Pressed::default();
    let around = Around {
        macros: Some(Rc::new(Answers)),
        ..around(&pressed)
    };
    let mut page = Page::with(cx, 900., json!(content), around, pressed);
    assert_eq!(page.turn_caret(), Some(true));
    let mut line_after = |keys: &str| {
        page.press(keys);
        page.press("home shift-end");
        let selected = page.selected();
        page.press("left");
        selected.unwrap_or_default()
    };
    assert_eq!(line_after("home"), "Above");
    assert_eq!(line_after("down"), "Below");
    assert_eq!(line_after("up"), "Above");
    assert_eq!(line_after("end right"), "Below");
    assert_eq!(line_after("left"), "Above");
    assert_eq!(line_after("up"), "Above", "what is before it isn't shown");
    for _ in 0..61 {
        page.press("down");
    }
    page.press("down home shift-end");
    assert_eq!(page.selected().as_deref(), Some("Last"));
    page.press("left down home shift-end");
    assert_eq!(page.selected().as_deref(), Some("Last"));

    // Straight to the end, where the last text isn't shown.
    page.press("ctrl-home");
    page.press("ctrl-end");
    page.press("shift-home");
    assert_eq!(page.selected().as_deref(), Some("Last"));

    // What is selected goes over it, and doesn't turn around.
    page.press("ctrl-home home shift-down shift-end");
    let selected = page.selected().unwrap();
    assert!(selected.starts_with("Above"), "{selected}");
    assert!(selected.ends_with("Below"), "{selected}");
}

/// Escape on a link in the page is for what is around the page, also with a caret.
#[gpui_kit::test]
fn escape_on_a_link_beside_a_caret(cx: &mut TestAppContext) {
    let link = json!({"type": "paragraph", "content": [{"type": "text", "text": "a link",
        "marks": [{"type": "link", "attrs": {"href": "https://example.com"}}]}]});
    let mut page = Page::new(cx, 900., json!([link]));
    assert_eq!(page.turn_caret(), Some(true));
    let is_in = |page: &mut Page| {
        page.window(|window, _| {
            let context = window.context_stack();
            context.iter().any(|it| it.contains("PageCaret"))
        })
    };
    assert!(is_in(&mut page));
    page.press("tab");
    assert!(!is_in(&mut page));
}
