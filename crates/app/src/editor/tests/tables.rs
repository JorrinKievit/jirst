//! Tables and their charts on a page: handles, widths, menus and the form of a chart.

use jirst_core::wiki::macros::{Setup, Shape};

use super::*;

fn row(cells: &[&str], header: bool) -> Value {
    let kind = if header { "tableHeader" } else { "tableCell" };
    let cells = cells.iter().map(|text| {
        let text = match text.is_empty() {
            true => json!({"type": "paragraph"}),
            false => paragraph(text),
        };
        json!({"type": kind, "attrs": {}, "content": [text]})
    });
    json!({"type": "tableRow", "content": cells.collect::<Vec<_>>()})
}

/// Fruit with two columns of numbers, and a line below it.
fn fruit() -> Value {
    json!([
        {"type": "table", "attrs": {}, "content": [
            row(&["Fruit", "Sold", "Left"], true),
            row(&["Pear", "3", "4"], false),
            row(&["Apple", "12", "1"], false),
        ]},
        paragraph("below"),
    ])
}

pub(super) fn on_page<'a>(cx: &'a mut TestAppContext, content: Value) -> Page<'a> {
    let mut page = Page::everything(cx);
    page.page = true;
    page.show(content);
    let editor = page.editor();
    // The title of a page stands above its text.
    page.window(|_, cx| {
        editor.update(cx, |it, cx| {
            let above = |_: &mut Window, _: &mut App| div().h(px(40.)).into_any_element();
            it.set_above(Rc::new(above), cx.focus_handle());
        });
    });
    page.window(|_, _| ());
    page
}

impl Page<'_> {
    /// The words of each row of the first table.
    pub(super) fn rows(&mut self) -> Vec<String> {
        self.read(|it| {
            let table = it.editor.nodes().iter().find(|it| is_table(it));
            let rows = table.map_or(&[][..], Node::children).iter();
            let words = rows.map(|row| {
                let cells = row.children().iter().map(|cell| {
                    let mut leaves = Vec::new();
                    add_leaves(cell.children(), &mut leaves);
                    let words = leaves.iter().map(|it| match it {
                        Node::Text(it) => it.line.text.clone(),
                        _ => "?".into(),
                    });
                    words.collect::<String>()
                });
                cells.collect::<Vec<_>>().join(" ")
            });
            words.collect()
        })
    }

    fn table_attrs(&mut self) -> Value {
        let document = self.read(|it| it.document()).unwrap();
        document["content"][0]["attrs"].clone()
    }

    fn columns(&mut self) -> Vec<f32> {
        self.read(|it| {
            let Node::Holder(table) = &it.editor.nodes()[0] else {
                panic!("no table");
            };
            jirst_core::editor::Grid::of(table).widths(table)
        })
    }

    pub(super) fn middle(&mut self, id: impl Into<gpui_kit::ElementId>) -> Point<Pixels> {
        self.window(|window, _| window.find(id).bounds().center())
    }

    /// Presses here, and goes there without letting go.
    pub(super) fn hold(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let button = MouseButton::Left;
        self.window(|window, cx| window.pointer_down(from, button, cx));
        let first = from + point(px(5.), px(5.));
        self.window(|window, cx| window.pointer_move(first, Some(button), cx));
        self.window(|window, cx| window.pointer_move(to, Some(button), cx));
        self.window(|window, cx| window.pointer_move(to, Some(button), cx));
    }

    pub(super) fn let_go(&mut self, at: Point<Pixels>) {
        self.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
        self.window(|_, _| ());
    }

    /// As a hand does it: a few frames are drawn before the button is up.
    fn press_slowly(&mut self, id: &'static str) {
        let at = self.middle(id);
        self.window(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
        self.window(|_, _| ());
        self.let_go(at);
    }

    /// Presses this line of an open menu, also when a field has the same name.
    fn pick(&mut self, name: &str) {
        self.window(|window, cx| {
            let all = window.find_all_by_label(name);
            // A line is higher than a box with the same name behind it.
            let line = all.iter().rfind(|it| it.bounds().size.height > px(20.));
            let to = line.or(all.last()).expect("there").bounds().center();
            window.pointer_down(to, MouseButton::Left, cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
        self.window(|_, _| ());
    }

    /// In the input that has the keyboard.
    pub(super) fn type_in(&mut self, text: &str) {
        for letter in text.chars() {
            self.window(|window, cx| window.input(&letter.to_string(), cx));
        }
    }

    fn setup(&mut self) -> Setup {
        self.read(|it| {
            let chart = it.editor.charts()[0];
            it.editor.read_chart(chart).expect("has a table").1
        })
    }

    fn label(&mut self, id: impl Into<gpui_kit::ElementId>) -> String {
        self.window(|window, _| {
            let found = window.find(id);
            found.label().map(|it| it.to_string()).unwrap_or_default()
        })
    }

    pub(super) fn is_said(&mut self, words: &str) -> bool {
        self.window(|window, _| window.try_find_by_label(words).is_some())
    }
}

#[gpui_kit::test]
fn handles(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.put((9, 0), (9, 0));
    assert!(
        !page.has(("column-handle", 0_usize)),
        "only with the caret in it"
    );
    page.put((0, 0), (0, 0));

    // A press selects the column and opens its menu.
    page.press_button(("column-handle", 1_usize));
    let selected = page.read(|it| it.editor.selected_lines()).unwrap();
    assert_eq!((selected.1, selected.2), (0..3, 1..2));
    page.choose("Sort Z to A");
    assert_eq!(page.rows(), ["Fruit Sold Left", "Apple 12 1", "Pear 3 4"]);
    page.press_button(("column-handle", 1_usize));
    page.choose("Move column left");
    assert_eq!(page.rows()[0], "Sold Fruit Left");
    page.press("secondary-z secondary-z");
    assert_eq!(page.rows(), ["Fruit Sold Left", "Pear 3 4", "Apple 12 1"]);

    // Shift makes it more, without a menu. The menu knows how many.
    page.press_button(("row-handle", 1_usize));
    page.press("escape");
    page.window(|window, cx| {
        let options = ClickOptions::new().with_modifiers(SHIFT);
        window.click_with_options(("row-handle", 2_usize), options, cx);
    });
    let selected = page.read(|it| it.editor.selected_lines()).unwrap();
    assert_eq!(selected.1, 1..3);
    page.press_button(("row-handle", 2_usize));
    page.choose("Delete 2 rows");
    assert_eq!(page.rows(), ["Fruit Sold Left"]);
    page.press("secondary-z");

    // Between two, and after the last one. The caret goes there.
    page.press_button(("add-column", 1_usize));
    page.write("new");
    page.press_button(("add-row", 3_usize));
    page.write("last");
    assert_eq!(
        page.rows(),
        ["Fruit new Sold Left", "Pear  3 4", "Apple  12 1", "last   "]
    );
}

/// The bar and the handles stay while something of theirs is open.
#[gpui_kit::test]
fn bar_below_the_table(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.press_slowly("table-options");
    assert!(page.has("table-bar") && page.has(("row-handle", 1_usize)));
    page.choose("Numbered rows");
    assert_eq!(page.table_attrs()["isNumberColumnEnabled"], true);
    page.press_slowly("table-options");
    page.choose("Align in the middle");
    assert_eq!(page.table_attrs()["layout"], "center");
    page.press_slowly("table-options");
    page.choose("Another width…");
    assert!(page.has("popup") && page.has("table-bar"));
    page.press("escape");
    page.press_slowly("table-options");
    page.press("escape");
    // The keyboard is back in the text, and the bar isn't in the way while someone types.
    page.write("x");
    assert_eq!(page.rows()[0], "xFruit Sold Left");
    assert!(!page.has("table-bar"));
    page.press("right");
    page.press_slowly("delete-table");
    assert!(page.rows().is_empty());
}

#[gpui_kit::test]
fn drag_rows_and_columns(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    let pear = page.middle(("row-handle", 1_usize));
    let apple = page.middle(("row-handle", 2_usize));
    let below = apple + point(px(30.), px(14.));
    page.hold(pear, below);
    assert!(page.has("drop-line"));
    page.let_go(below);
    assert_eq!(page.rows(), ["Fruit Sold Left", "Apple 12 1", "Pear 3 4"]);

    let (first, last) = (
        page.middle(("column-handle", 0_usize)),
        page.middle(("column-handle", 2_usize)),
    );
    // Where it is already, there is nothing to show and nothing happens.
    page.hold(first, first + point(px(20.), px(40.)));
    assert!(!page.has("drop-line"));
    page.let_go(first + point(px(20.), px(40.)));
    assert_eq!(page.rows()[0], "Fruit Sold Left");
    let end = last + point(px(90.), px(40.));
    page.hold(first, end);
    assert!(page.has("drop-line"));
    page.press("escape");
    page.let_go(end);
    assert_eq!(page.rows()[0], "Fruit Sold Left", "Escape stops it");
    page.hold(first, end);
    assert!(page.has("drop-line"), "again");
    page.let_go(end);
    assert_eq!(page.rows()[0], "Sold Left Fruit");
    // Along the handles themselves.
    let (first, second) = (
        page.middle(("column-handle", 0_usize)),
        page.middle(("column-handle", 1_usize)),
    );
    let end = second + point(px(8.), px(0.));
    page.hold(first, end);
    page.let_go(end);
    assert_eq!(page.rows()[0], "Left Sold Fruit");
}

#[gpui_kit::test]
fn drag_the_widths(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    let edge = page.middle(("column-edge", 1_usize));
    let to = edge + point(px(50.), px(0.));
    page.hold(edge, to);
    let label = page
        .window(|window, _| window.find("width-label").label().map(String::from))
        .unwrap();
    page.let_go(to);
    assert!(!page.has("width-label"));
    let widths = page.columns();
    assert!(widths[0] > widths[1] + 95. && widths[2] > 0., "{widths:?}");
    assert!((widths[0] - widths[1] - widths[2] + widths[1]).abs() < 60.);
    assert_eq!(label, format!("{} px", widths[0].round()));
    // On screen it is where the mouse was, and a page of 760 pixels is drawn in a smaller place.
    let now = page.middle(("column-edge", 1_usize));
    assert!((now.x - to.x).abs() < px(1.5), "{now:?} {to:?}");
    let whole: f32 = widths.iter().sum();
    assert!((whole - 759.).abs() < 2., "{whole}");

    // Escape gives them back.
    page.hold(now, now - point(px(80.), px(0.)));
    page.press("escape");
    page.let_go(now);
    assert_eq!(page.columns(), widths);

    // At the right side it is the whole table, and the columns keep their share.
    let edge = page.middle(("column-edge", 3_usize));
    let to = edge - point(px(200.), px(0.));
    page.hold(edge, to);
    page.let_go(to);
    let narrow = page.columns();
    let share = |all: &[f32]| all[0] / all.iter().sum::<f32>();
    assert!((share(&narrow) - share(&widths)).abs() < 0.01);
    let width = page.table_attrs()["width"].as_f64().unwrap();
    assert!((500. ..520.).contains(&width), "{width}");
    page.press("secondary-z");
    assert_eq!(page.table_attrs()["width"], Value::Null);
    assert_eq!(page.columns(), widths);
}

/// Everything without a mouse.
#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("")]));
    // The size with the arrows.
    page.write("/table of");
    page.press("enter");
    assert_eq!(
        page.label("table-size"),
        "Size of the table: 3 rows, 3 columns"
    );
    page.press("down right right enter");
    assert_eq!(page.rows().len(), 4);
    assert_eq!(page.columns().len(), 5);
    for word in "a b c d e 1 2 3 4 5".split(' ') {
        page.write(word);
        page.press("tab");
    }
    page.press("secondary-alt-up");
    assert_eq!(page.rows()[..3], ["a b c d e", "1 2 3 4 5", "    "]);
    page.press("shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab");
    page.press("secondary-alt-shift-down");
    assert_eq!(page.rows().len(), 5);
    page.press("secondary-alt-shift-right");
    assert_eq!(page.rows()[0], "a b c e d");

    // Colour: arrows go from one to the other, and Enter takes it. It opens on the one there is.
    for (keys, hex) in [
        ("right right down enter", "#b3f5ff"),
        ("up enter", "#e6fcff"),
        ("left enter", "#deebff"),
    ] {
        page.write("/cell colour");
        page.press("enter");
        assert!(page.has("popup"));
        page.press(keys);
        assert!(!page.has("popup"));
        let document = page.read(|it| it.document()).unwrap().to_string();
        assert!(document.contains(hex), "{keys}: {document}");
    }

    // A width in pixels. Out of range it says so, and nothing is lost.
    let before = page.columns();
    page.write("/column width");
    page.press("enter");
    page.press("secondary-a");
    for _ in 0..4 {
        page.press("backspace");
    }
    page.type_in("5");
    page.press("enter");
    assert!(page.has("popup"));
    assert_eq!(page.label("width-note"), "Must be 48 to 1800");
    page.press("secondary-a");
    page.type_in("200");
    page.press("enter");
    assert!(!page.has("popup"));
    let after = page.columns();
    let changed = after.iter().filter(|it| **it == 200.).count();
    assert_eq!(changed, 1, "{before:?} {after:?}");
    let whole: f32 = after.iter().sum();
    let width = page.table_attrs()["width"].as_f64().unwrap() as f32;
    assert!((width - whole - 1.).abs() < 1., "the table grows along");

    page.write("/equal");
    page.press("enter");
    let equal = page.columns();
    assert!(
        equal.iter().all(|it| (it - equal[0]).abs() < 0.1),
        "{equal:?}"
    );
    page.write("/full width");
    page.press("enter");
    assert_eq!(page.table_attrs()["layout"], "full-width");
    page.write("/align table in");
    page.press("enter");
    assert_eq!(page.table_attrs()["layout"], "center");
    assert_eq!(page.table_attrs()["width"], 1800);

    // What can't be done says why.
    page.press("secondary-alt-shift-left secondary-alt-shift-left secondary-alt-shift-left");
    page.press("secondary-alt-shift-left secondary-alt-shift-left");
    assert!(page.is_said("It is at the edge of the table already."));
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.put((4, 0), (4, 0));
    for (id, at, label) in [
        ("column-handle", 1_usize, "Column 2"),
        ("row-handle", 2_usize, "Row 3"),
        ("add-row", 1_usize, "Insert row above row 2"),
        ("add-row", 3_usize, "Insert row at the end"),
        ("add-column", 0_usize, "Insert column left of column 1"),
        ("add-column", 3_usize, "Insert column at the end"),
    ] {
        assert_eq!(page.label((id, at)), label);
    }
    assert_eq!(page.label("table-bar"), "Table");
    page.press_slowly("make-chart");
    assert_eq!(page.label("chart-form"), "Chart options");
    let chart = page.read(|it| it.editor.charts()[0]);
    assert_eq!(page.label(("whole", chart)), "Bar chart");
    assert!(page.is_said("Column with the names: Fruit"));
    assert!(page.is_said("Colour of Sold: Blue"));
}

#[gpui_kit::test]
fn a_block_of_cells(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    // From "Pear" to "12" is two rows of two, and not what lies between them in the text.
    page.put((3, 1), (7, 1));
    let cells = page.read(|it| it.cells.clone()).unwrap();
    assert_eq!((cells.1, cells.2), (1..3, 0..2));
    page.press("backspace");
    assert_eq!(page.rows(), ["Fruit Sold Left", "  4", "  1"]);
    page.press("secondary-z");
    page.put((3, 1), (7, 1));
    // The whole block from the keyboard: the menu keeps it selected.
    page.press("shift-f10");
    page.press("down down down down down down down down down enter");
    assert_eq!(page.rows(), ["Fruit Sold Left", "Pear3Apple12 4", "1"]);
    page.press("secondary-z");
    page.put((3, 1), (7, 1));
    page.press("shift-f10");
    page.choose("Delete 2 rows");
    assert_eq!(page.rows(), ["Fruit Sold Left"]);
    page.press("secondary-z");
    page.put((3, 1), (7, 1));
    let head = page.read(|it| {
        let around = it.around();
        around[around.len() - 2].key()
    });
    page.press_button(("cell-menu", head));
    page.choose("Merge cells");
    assert_eq!(page.rows(), ["Fruit Sold Left", "Pear3Apple12 4", "1"]);
    page.put((8, 0), (8, 0));
    page.press("secondary-alt-shift-up");
    assert!(page.is_said("A merged cell is in the way. Split it first."));
}

/// Only the cells that are selected, not the ones between them in the text.
#[gpui_kit::test]
fn a_list_in_a_block_of_cells(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.put((3, 0), (6, 1));
    let cells = page.read(|it| it.cells.clone()).unwrap();
    assert_eq!((cells.1, cells.2), (1..3, 0..1));
    page.press("secondary-shift-8");
    let document = page.read(|it| it.document()).unwrap();
    let rows = document["content"][0]["content"].as_array().unwrap();
    for row in &rows[1..] {
        let kind = |at: usize| row["content"][at]["content"][0]["type"].clone();
        assert_eq!([kind(0), kind(1)], ["bulletList", "paragraph"]);
    }
}

#[gpui_kit::test]
fn no_table_in_a_table(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    let before = page.rows();
    page.press("shift-alt-t");
    assert_eq!(page.rows(), before);
    assert!(page.is_said("A table can't be in a cell of another table."));
    // A macro in a cell can have one.
    page.show(json!([{"type": "table", "attrs": {}, "content": [
        {"type": "tableRow", "content": [{"type": "tableCell", "attrs": {}, "content": [
            {"type": "bodiedExtension", "attrs": {"extensionType": "a", "extensionKey": "k"},
                "content": [{"type": "paragraph"}]}]}]}]}]));
    page.put((0, 0), (0, 0));
    page.press("shift-alt-t");
    let document = page.read(|it| it.document()).unwrap().to_string();
    assert_eq!(document.matches("\"table\"").count(), 2);
}

/// The third of a page is narrower than the two halves of the form.
#[gpui_kit::test]
fn chart_form_in_a_column(cx: &mut TestAppContext) {
    let column = |content: Value| {
        json!({"type": "layoutColumn", "attrs": {"width": 33.33},
            "content": content})
    };
    let words = || column(json!([paragraph("beside")]));
    let mut table = fruit();
    table[0]["content"][0] = row(
        &[
            "Fruit",
            "A name for a column that is longer than its place",
            "x",
        ],
        true,
    );
    let layout = json!([{"type": "layoutSection",
        "content": [column(table), words(), words()]}]);
    let mut page = on_page(cx, layout);
    page.put((0, 0), (0, 0));
    page.press_slowly("make-chart");
    let chart = page.read(|it| it.editor.charts()[0]);
    page.window(|window, _| {
        let room = window.find(("whole", chart)).bounds();
        assert!(room.size.width < px(280.), "{room:?}");
        for id in [
            "chart-form",
            "chart-names",
            "height-note",
            "close-chart-options",
        ] {
            let it = window.find(id).bounds();
            assert!(
                it.right() <= room.right() + px(1.),
                "{id}: {it:?} in {room:?}"
            );
        }
    });
}

/// A menu instead of a hundred boxes, so "Done" is a few stops away.
#[gpui_kit::test]
fn a_chart_of_many_columns(cx: &mut TestAppContext) {
    let names: Vec<_> = (0..30).map(|at| format!("Month {at}")).collect();
    let numbers: Vec<_> = (0..30).map(|at| at.to_string()).collect();
    let of =
        |all: &[String], is_head| row(&all.iter().map(String::as_str).collect::<Vec<_>>(), is_head);
    let table = json!({"type": "table", "attrs": {}, "content": [
        of(&names, true), of(&numbers, false)]});
    let mut page = on_page(cx, json!([table, paragraph("below")]));
    page.put((0, 0), (0, 0));
    page.press("shift-f10 escape");
    page.write("/make a chart");
    page.press("enter");
    let before = page.setup().series.len();
    assert!(page.is_said("Columns with the numbers: 29 of 29 columns"));
    page.press_button("chart-columns");
    page.choose("Month 2");
    assert_eq!(page.setup().series.len(), before - 1);
    assert!(!page.setup().series.contains(&2));
    // Few lines of a wide table have their colours here too.
    assert!(!page.has(("chart-colour", 0_usize)));
    let few = |at: usize| if at < 4 { at.to_string() } else { "-".into() };
    let few: Vec<_> = (0..30).map(few).collect();
    let table = json!({"type": "table", "attrs": {}, "content": [
        of(&names, true), of(&few, false)]});
    page.show(json!([table, paragraph("below")]));
    page.put((0, 0), (0, 0));
    page.write("/make a chart");
    page.press("enter");
    assert_eq!(page.setup().series, [1, 2, 3]);
    assert!(page.has(("chart-colour", 2_usize)));
}

#[gpui_kit::test]
fn chart_options(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.press_slowly("make-chart");
    assert!(page.has("chart-form"));
    // All of the form is in view, also when its top was already.
    page.window(|window, _| {
        let view = window.viewport_size().height;
        let done = window.find("close-chart-options").bounds();
        assert!(done.bottom() <= view, "{done:?} in {view:?}");
    });
    assert_eq!(page.setup().series, [1, 2]);
    page.press_button(("chart-kind", 1_usize));
    assert_eq!(page.setup().shape, Shape::Line);
    let before = page.setup();
    page.press_button("chart-smooth");
    page.press_button("chart-points");
    let after = page.setup();
    assert_ne!(after.is_smooth, before.is_smooth);
    assert_ne!(after.has_points, before.has_points);

    // The last column with numbers can't go.
    page.press_button(("chart-series", 1_usize));
    assert_eq!(page.setup().series, [2]);
    page.press_button(("chart-series", 2_usize));
    assert_eq!(page.setup().series, [2]);
    // As the names it changes places with the old ones.
    page.press_button("chart-names");
    page.pick("Left");
    let setup = page.setup();
    assert_eq!((setup.names, &setup.series[..]), (2, &[0][..]));
    page.press_button("chart-names");
    page.pick("Fruit");
    let setup = page.setup();
    assert_eq!((setup.names, &setup.series[..]), (0, &[2][..]));

    // A title is one step back, whatever its length.
    let title = |page: &mut Page, text: &str| {
        page.pick("Title");
        page.type_in(text);
    };
    // Letter by letter, as a hand does it: a space at the end stays for the next word.
    title(&mut page, "S");
    for letter in "ales per region".chars() {
        page.type_in(&letter.to_string());
    }
    assert_eq!(page.setup().title, "Sales per region");
    let chart = page.read(|it| it.editor.charts()[0]);
    assert!(page.label(("whole", chart)).contains("Sales per region"));

    // The sentence about a wrong height goes when the number is right again.
    page.pick("Height in pixels");
    page.press("end backspace");
    assert!(page.label("height-note").starts_with("Must be"));
    page.type_in("0");
    assert_eq!(page.label("height-note"), "From 120 to 900 pixels");
    page.press("escape");
    assert!(!page.has("chart-form"));
    page.press("secondary-z");
    assert_eq!(page.setup().title, "");
    // A chart is no macro with a popup.
    page.press_button(("whole", chart));
    assert!(!page.has("popup"));
    // The keyboard is on the chart, so Enter opens it again.
    page.press("enter");
    assert!(page.has("chart-form"));

    page.press_button(("chart-kind", 2_usize));
    assert_eq!(page.setup().shape, Shape::Pie);
    // Another column for the pie, and the bars still have both.
    page.press_button(("chart-kind", 0_usize));
    let missing = 3 - page.setup().series[0];
    page.press_button(("chart-series", missing));
    page.press_button(("chart-kind", 2_usize));
    let mut before = page.setup().series;
    assert_eq!(before.len(), 2);
    page.press_button("chart-numbers");
    page.pick("Left");
    assert_eq!(page.setup().series[0], 2);
    page.press_button(("chart-kind", 0_usize));
    let mut after = page.setup().series;
    before.sort_unstable();
    after.sort_unstable();
    assert_eq!(after, before);
    page.press_button(("chart-kind", 2_usize));
    page.press_button("delete-chart");
    assert!(page.read(|it| it.editor.charts().is_empty()));
    assert!(!page.has("chart-form"));
}

/// It is drawn from the table as it is now.
#[gpui_kit::test]
fn chart_follows_typing(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.press_slowly("make-chart");
    page.press("escape");
    let drawn = |page: &mut Page| {
        page.read(|it| {
            let chart = it.editor.charts()[0];
            let read = it.charts[&chart].read.clone().unwrap();
            read.0.series[0].values.clone()
        })
    };
    assert_eq!(drawn(&mut page), [Some(3.), Some(12.)]);
    page.put((4, 1), (4, 1));
    page.write("5");
    page.window(|_, _| ());
    assert_eq!(drawn(&mut page), [Some(35.), Some(12.)]);
}

#[gpui_kit::test]
fn delete_a_table_with_charts(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    let charts = |page: &mut Page| page.read(|it| it.editor.charts().len());
    page.press_slowly("make-chart");
    page.press("escape");
    for (with_charts, left) in [(true, 0), (false, 1)] {
        page.put((0, 0), (0, 0));
        // All columns are the table too.
        page.press_button(("column-handle", 0_usize));
        page.press("escape");
        page.window(|window, cx| {
            let options = ClickOptions::new().with_modifiers(SHIFT);
            window.click_with_options(("column-handle", 2_usize), options, cx);
        });
        page.press_button(("column-handle", 2_usize));
        page.choose("Delete 3 columns");
        assert_eq!(page.rows().len(), 3, "it asks first");
        if !with_charts {
            page.press_button("charts-too");
        }
        page.choose("Delete table");
        assert!(page.rows().is_empty());
        assert_eq!(charts(&mut page), left);
        if left == 1 {
            assert!(page.has("chart-gone"));
        }
        page.press("secondary-z");
        assert_eq!((page.rows().len(), charts(&mut page)), (3, 1));
    }
}

/// Jira has colours and merged cells, but no widths and charts.
#[gpui_kit::test]
fn in_jira(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, fruit());
    assert!(!page.has("table-bar") && !page.has(("column-edge", 1_usize)));
    assert!(page.has(("column-handle", 1_usize)));
    page.write("/chart");
    assert!(page.offered().is_empty());
    for _ in 0..6 {
        page.press("backspace");
    }
    page.write("/cell col");
    assert_eq!(page.offered(), ["Cell colour"]);
}

/// Deleting the block asks about its charts as well.
#[gpui_kit::test]
fn charts_of_a_deleted_block(cx: &mut TestAppContext) {
    let mut page = on_page(cx, fruit());
    page.put((4, 0), (4, 0));
    page.press_slowly("make-chart");
    page.press("escape");
    let table = page.read(|it| it.editor.nodes()[0].key());
    let editor = page.editor();
    page.window(|window, cx| {
        editor.update(cx, |it, cx| {
            it.choose_blocks(&[table], window, cx);
            it.press(&Command::Page(PageAct::Delete), window, cx);
        });
    });
    assert_eq!(page.rows().len(), 3, "it asks first");
    assert!(page.has("charts-too"));
    page.choose("Delete table");
    assert!(page.rows().is_empty());
    assert!(page.read(|it| it.editor.charts().is_empty()));
    page.press("secondary-z");
    assert_eq!(page.rows().len(), 3);
    assert_eq!(page.read(|it| it.editor.charts().len()), 1);
}
