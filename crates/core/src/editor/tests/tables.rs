//! Rows, columns and cells of a table as a whole, and the charts of it.

use std::time::Instant;

use super::*;
use crate::{
    adf::{Align, Width},
    wiki::macros::{Chart, LegendAt, Shape},
};

type Change = fn(&mut Editor) -> Result<(), Refused>;

fn table(act: TableAct) -> impl Fn(&mut Editor) -> Result<(), Refused> {
    move |it| it.table_act(act)
}

/// One change, which is one step of undo and gives what Atlassian takes.
#[track_caller]
fn changes(before: &str, change: impl Fn(&mut Editor) -> Result<(), Refused>, after: &str) {
    let mut editor = editor(before);
    let start = editor.document();
    assert_eq!(change(&mut editor), Ok(()), "{before}");
    assert_eq!(show(&editor), after, "from {before}");
    schema::check(&editor.document().unwrap());
    assert!(editor.undo() && !editor.undo());
    assert_eq!(editor.document(), start);
}

#[track_caller]
fn refuses(before: &str, change: impl Fn(&mut Editor) -> Result<(), Refused>, why: Refused) {
    let mut editor = editor(before);
    assert_eq!(change(&mut editor), Err(why), "{before}");
    assert_eq!(show(&editor), before);
    assert!(!editor.undo());
}

fn key(editor: &Editor) -> u64 {
    editor.nodes[0].key()
}

const THREE: &str = "table(tr(th(p(A)) th(p(B)) th(p(C))) tr(td(p(1|)) td(p(2)) td(p(3))) tr(td(p(4)) td(p(5)) td(p(6))))";

/// Cells are selected as a block, also those that come later in the text and are beside it.
#[test]
fn a_block_of_cells() {
    let two = "table(tr(td(p(a)) td(p(^b)) td(p(c))) tr(td(p(d)) td(p(e|)) td(p(f))))";
    check(
        two,
        [Act::Back(By::Letter)],
        "table(tr(td(p(a)) td(p(|)) td(p(c))) tr(td(p(d)) td(p()) td(p(f))))",
    );
    check(
        two,
        [typed("x")],
        "table(tr(td(p(a)) td(p(x|)) td(p(c))) tr(td(p(d)) td(p()) td(p(f))))",
    );
    check(
        two,
        [Act::Mark(Mark::Bold)],
        "table(tr(td(p(a)) td(p(^<b:b>)) td(p(c))) tr(td(p(d)) td(p(<b:e>|)) td(p(f))))",
    );
    // From the right top to the left bottom is the same block as the other way around.
    let copied =
        editor("table(tr(td(p(a)) td(p(b^)) td(p(c))) tr(td(p(|d)) td(p(e)) td(p(f))))").copy();
    assert_eq!(copied.plain, "a\tb\nd\te");
    // Of a cell that reaches out of it only this part.
    let copied = editor("table(tr(td2x1(p(a)) td(p(^b))) tr(td(p(c)) td(p(d)) td(p(e|))))").copy();
    assert_eq!(copied.plain, "b\ne");
    let mut lines = editor(THREE);
    lines.select_lines(key(&lines), Lines::Columns(1..3));
    assert_eq!(lines.selected_lines(), Some((key(&lines), 0..3, 1..3)));
    lines.select_lines(key(&lines), Lines::Rows(2..3));
    assert_eq!(lines.copy().plain, "4\t5\t6");
    lines.select_lines(key(&lines), Lines::Rows(7..8));
    assert_eq!(lines.copy().plain, "4\t5\t6");
}

#[test]
fn moving() {
    changes(
        THREE,
        table(TableAct::ColumnOn),
        "table(tr(th(p(B)) th(p(A)) th(p(C))) tr(td(p(2)) td(p(1|)) td(p(3))) tr(td(p(5)) td(p(4)) td(p(6))))",
    );
    changes(
        THREE,
        table(TableAct::RowDown),
        "table(tr(th(p(A)) th(p(B)) th(p(C))) tr(td(p(4)) td(p(5)) td(p(6))) tr(td(p(1|)) td(p(2)) td(p(3))))",
    );
    // The first row stays the one with the headings.
    changes(
        THREE,
        table(TableAct::RowUp),
        "table(tr(th(p(1|)) th(p(2)) th(p(3))) tr(td(p(A)) td(p(B)) td(p(C))) tr(td(p(4)) td(p(5)) td(p(6))))",
    );
    refuses(THREE, table(TableAct::ColumnBack), Refused::Edge);
    let to = |from: Range<usize>, to: usize| {
        move |it: &mut Editor| it.move_lines(key(it), Lines::Columns(from.clone()), to)
    };
    changes(
        THREE,
        to(0..2, 3),
        "table(tr(th(p(C)) th(p(A)) th(p(B))) tr(td(p(3)) td(p(1|)) td(p(2))) tr(td(p(6)) td(p(4)) td(p(5))))",
    );
    for (from, place, why) in [
        (0..1, 1, Refused::Edge),
        (0..1, 4, Refused::Nothing),
        (2..4, 0, Refused::Nothing),
    ] {
        refuses(THREE, to(from, place), why);
    }
    // A cell over two columns goes along as a whole, and is never cut.
    let merged = "table(tr(td2x1(p(a|)) td(p(b))) tr(td(p(c)) td(p(d)) td(p(e))))";
    changes(
        merged,
        to(2..3, 0),
        "table(tr(td(p(b)) td2x1(p(a|))) tr(td(p(e)) td(p(c)) td(p(d))))",
    );
    refuses(merged, to(0..1, 3), Refused::MergedCells);
    refuses(merged, to(2..3, 1), Refused::MergedCells);
    let high = "table(tr(td1x2(p(a|)) td(p(b))) tr(td(p(c))) tr(td(p(d)) td(p(e))))";
    changes(
        high,
        |it| it.move_lines(key(it), Lines::Rows(2..3), 0),
        "table(tr(td(p(d)) td(p(e))) tr(td1x2(p(a|)) td(p(b))) tr(td(p(c))))",
    );
    refuses(
        high,
        |it| it.move_lines(key(it), Lines::Rows(1..2), 0),
        Refused::MergedCells,
    );
}

#[test]
fn copies_of_rows_and_columns() {
    changes(
        THREE,
        table(TableAct::CopyRow),
        "table(tr(th(p(A)) th(p(B)) th(p(C))) tr(td(p(1|)) td(p(2)) td(p(3))) tr(td(p(1)) td(p(2)) td(p(3))) tr(td(p(4)) td(p(5)) td(p(6))))",
    );
    changes(
        "table(tr(th(p(^A)) th(p(B|)) th(p(C))) tr(td(p(1)) td(p(2)) td(p(3))))",
        table(TableAct::CopyColumn),
        "table(tr(th(p(^A)) th(p(B|)) th(p(A)) th(p(B)) th(p(C))) tr(td(p(1)) td(p(2)) td(p(1)) td(p(2)) td(p(3))))",
    );
    refuses(
        "table(tr(td2x1(p(a))) tr(td(p(b|)) td(p(c))))",
        table(TableAct::CopyColumn),
        Refused::MergedCells,
    );
}

#[test]
fn delete_a_column_through_merged_cells() {
    changes(
        "table(tr(td3x1(p(a))) tr(td(p(b)) td(p(c|)) td1x2(p(d))) tr(td2x1(p(e))))",
        table(TableAct::DeleteColumn),
        "table(tr(td2x1(p(a))) tr(td(p(b)) td1x2(p(|d))) tr(td(p(e))))",
    );
}

#[test]
fn sort_undo() {
    let sort: Change = |it| it.table_act(TableAct::Sort { descending: true });
    changes(
        THREE,
        sort,
        "table(tr(th(p(A)) th(p(B)) th(p(C))) tr(td(p(4)) td(p(5)) td(p(6))) tr(td(p(1|)) td(p(2)) td(p(3))))",
    );
}

#[test]
fn sorted_by_what_it_says() {
    let sorted = |cells: &[&str], descending| {
        let rows = cells.iter().map(|it| format!(" tr(td(p({it})))"));
        let rows: String = rows.collect();
        let mut it = editor(&format!("table(tr(th(p(|A))){rows})"));
        it.table_act(TableAct::Sort { descending }).unwrap();
        let shown = show(&it);
        let cells = shown.split("td(p(").skip(1);
        let cells: Vec<_> = cells
            .map(|it| it.split(')').next().unwrap().replace('|', ""))
            .collect();
        cells.join("; ")
    };
    let mixed = ["pear", "", "1.200,50", "7", "€ 12", "1.234.567", "Apple"];
    assert_eq!(
        sorted(&mixed, false),
        "7; € 12; 1.200,50; 1.234.567; Apple; pear; "
    );
    assert_eq!(
        sorted(&mixed, true),
        "pear; Apple; 1.234.567; 1.200,50; € 12; 7; "
    );
    // As India writes it.
    let numbers = ["5.000.000", "12,34,567", "7"];
    assert_eq!(sorted(&numbers, false), "7; 12,34,567; 5.000.000");
    // A date or a version isn't one large number.
    let words = ["500", "12.01.2026", "1.2.3"];
    assert_eq!(sorted(&words, false), "500; 1.2.3; 12.01.2026");
}

/// Not one around the whole table, which a quote would take apart.
#[test]
fn quote_two_cells() {
    let mut it = editor("table(tr(td(p(|a)) td(p(b))) tr(td(p(c)) td(p(d))))");
    it.select_lines(key(&it), Lines::Rows(0..1));
    it.act(Act::Wrap(Some(Holder::Quote)), Instant::now());
    let document = it.document().unwrap();
    schema::check(&document);
    let rows = &document["content"][0]["content"];
    let kinds = |row: usize| {
        let cells = rows[row]["content"].as_array().unwrap().iter();
        let kinds = cells.map(|it| it["content"][0]["type"].as_str().unwrap().to_string());
        kinds.collect::<Vec<_>>()
    };
    assert_eq!(
        (kinds(0), kinds(1)),
        (
            vec!["blockquote".to_string(); 2],
            vec!["paragraph".to_string(); 2]
        )
    );
}

/// What a cell can hold in Confluence comes along, and nothing goes without a word.
#[test]
fn paste_a_cell_with_a_macro() {
    let from = editor("table(tr(td(p(1) macro(p(kept))) td(p(3))))");
    let mut it = editor("table(tr(td(p(a|)) td(p(b))))");
    it.act(Act::Paste(from.nodes.clone()), Instant::now());
    let shown = show(&it);
    assert!(shown.contains("macro(p(kept"), "{shown}");

    // One cell in an empty one keeps it too. In a text it comes below the table.
    let one = editor("table(tr(td(p(1) macro(p(kept)))))");
    let mut it = editor("table(tr(td(p(|)) td(p(b))))");
    it.act(Act::Paste(one.nodes.clone()), Instant::now());
    let shown = show(&it);
    let (table, below) = shown.split_once("td(p(b)))").unwrap();
    assert!(table.contains("kept") && !below.contains("kept"), "{shown}");
    // Only words leave the colour of the cell as it is.
    let mut it = editor("table(tr(td(p(|)) td(p(b))))");
    it.table_act(TableAct::Colour(Some("#deebff"))).unwrap();
    let words = editor("table(tr(td(p(x))))").nodes.clone();
    it.act(Act::Paste(words), Instant::now());
    assert!(it.document().unwrap().to_string().contains("#deebff"));
    let mut it = editor("table(tr(td(p(a|b)) td(p(b))))");
    it.act(Act::Paste(one.nodes.clone()), Instant::now());
    assert!(show(&it).contains("kept"), "{}", show(&it));

    // What a cell never has comes below the table.
    let mut nodes = from.nodes.clone();
    if let Node::Holder(table) = &mut nodes[0]
        && let Node::Holder(row) = &mut std::sync::Arc::make_mut(table).children[0]
        && let Node::Holder(cell) = &mut std::sync::Arc::make_mut(row).children[1]
    {
        let whole = json!({"type": "syncBlock", "attrs": {"resourceId": "s", "localId": "l"}});
        std::sync::Arc::make_mut(cell).children = vec![Node::whole(whole)];
    }
    let mut it = editor("table(tr(td(p(a|)) td(p(b))))");
    it.act(Act::Paste(nodes), Instant::now());
    assert_eq!(it.nodes[1].name(), "syncBlock", "{}", show(&it));
}

/// What Excel puts on the clipboard for B2:C3, with a number, a merged heading and a colour.
const EXCEL: &str = r##"<html xmlns:x="urn:schemas-microsoft-com:office:excel" xmlns="http://www.w3.org/TR/REC-html40">
<head><meta name=Generator content="Microsoft Excel 15"><style><!--table {mso-displayed-decimal-separator:"\,";} .xl65 {color:black;}--></style></head>
<body link="#0563C1" vlink="#954F72">
<table border=0 cellpadding=0 cellspacing=0 width=128 style='border-collapse:collapse;width:96pt'>
 <col width=64 span=2 style='width:48pt'>
 <tr height=20 style='height:15.0pt'>
<!--StartFragment-->
  <td height=20 class=xl65 width=64 style='height:15.0pt;width:48pt'>North</td>
  <td class=xl65 align=right width=64 style='width:48pt'>1.200,50</td>
 </tr>
 <tr height=20 style='height:15.0pt'>
  <td height=20 style='height:15.0pt'>South</td>
  <td align=right x:num>7</td>
<!--EndFragment-->
 </tr>
</table>
</body></html>"##;

#[test]
fn paste_from_excel() {
    let paste = |before: &str, after: &str| {
        let nodes = read_paste("North\t1.200,50\r\nSouth\t7\r\n", Some(EXCEL));
        check(before, [Act::Paste(nodes)], after);
    };
    // In the last cell: a row and a column are missing.
    paste(
        "table(tr(th(p(A)) th(p(B))) tr(td(p(1)) td(p(2|))))",
        "table(tr(th(p(A)) th(p(B)) th(p())) tr(td(p(1)) td(p(North)) td(p(1.200,50))) tr(td(p()) td(p(South)) td(p(7|))))",
    );
    // Over cells that are there. What is beside them stays.
    paste(
        "table(tr(th(p(A|)) th(p(B)) th(p(C))) tr(td(p(1)) td(p(2)) td(p(3))) tr(td(p(4)) td(p(5)) td(p(6))))",
        "table(tr(th(p(North)) th(p(1.200,50)) th(p(C))) tr(td(p(South)) td(p(7|)) td(p(3))) tr(td(p(4)) td(p(5)) td(p(6))))",
    );
    // A cell that reaches into it from outside keeps its words.
    paste(
        "table(tr(td2x1(p(a)) td(p(b))) tr(td(p(c)) td(p(d|)) td(p(e))) tr(td(p(f)) td2x1(p(g))))",
        "table(tr(td2x1(p(a)) td(p(b))) tr(td(p(c)) td(p(North)) td(p(1.200,50))) tr(td(p(f)) td(p(South)) td(p(7|))))",
    );
    paste(
        "table(tr(td2x1(p(a)) td(p(b))) tr(td(p(c)) td(p(d)) td(p(e)))) p(|)",
        "table(tr(td2x1(p(a)) td(p(b))) tr(td(p(c)) td(p(d)) td(p(e)))) table(tr(td(p(North)) td(p(1.200,50))) tr(td(p(South)) td(p(7|))))",
    );
    // One cell is only its words, which go where the caret is.
    let one = read_paste("x", Some("<table><tr><td>x</td></tr></table>"));
    check(
        "table(tr(td(p(a|b)) td(p(c))))",
        [Act::Paste(one)],
        "table(tr(td(p(ax|b)) td(p(c))))",
    );
}

/// Every cell says how wide it is, so whichever row comes first has it for Confluence.
#[test]
fn widths_come_back_the_same() {
    let widths = |editor: &Editor| -> Vec<String> {
        let document = editor.document().unwrap();
        let row = &document["content"][0]["content"][0]["content"];
        let cells = row.as_array().unwrap().iter();
        cells
            .map(|it| it["attrs"]["colwidth"].to_string())
            .collect()
    };
    let mut it = editor(THREE);
    assert_eq!(it.set_widths(key(&it), &[100., 200., 300.]), Ok(()));
    let mut again = Editor::new(it.document().as_ref());
    assert_eq!(widths(&again), ["[100]", "[200]", "[300]"]);
    assert!(!again.changed());
    let first = again.nodes[0].key();
    assert_eq!(again.move_lines(first, Lines::Columns(2..3), 0), Ok(()));
    assert_eq!(widths(&again), ["[300]", "[100]", "[200]"]);
    assert_eq!(again.move_lines(first, Lines::Rows(1..2), 0), Ok(()));
    assert_eq!(widths(&again), ["[300]", "[100]", "[200]"]);
    assert_eq!(it.table_act(TableAct::CopyColumn), Ok(()));
    assert_eq!(widths(&it), ["[100]", "[100]", "[200]", "[300]"]);
    let two = editor("table(tr(td(p(x)) td(p(y))) tr(td(p(z)) td(p(w))))").nodes;
    it.select_lines(key(&it), Lines::Columns(3..4));
    it.act(Act::Paste(two), Instant::now());
    assert_eq!(widths(&it), ["[100]", "[100]", "[200]", "[300]", "[0]"]);
}

/// The width of the whole table and those of its columns are one step.
#[test]
fn another_width_for_the_whole_table() {
    let mut it = editor(THREE);
    let table = key(&it);
    let attrs = |it: &Editor| it.document().unwrap()["content"][0]["attrs"].clone();
    let before = attrs(&it);
    let widths = [100., 200., 300.];
    assert_eq!(
        it.size_table(table, &widths, Width::Text, Some(601.)),
        Ok(())
    );
    assert_eq!(attrs(&it)["width"], 601);
    assert_eq!(attrs(&it)["layout"], "align-start");
    assert_eq!(it.size_table(table, &widths, Width::Wide, None), Ok(()));
    assert_eq!(attrs(&it)["width"], Value::Null);
    assert_eq!(attrs(&it)["layout"], "wide");
    // In the middle, only pixels can say it.
    assert_eq!(it.set_table_align(table, Align::Center), Ok(()));
    assert_eq!(it.size_table(table, &widths, Width::Full, None), Ok(()));
    assert_eq!(attrs(&it)["width"], 1800);
    assert_eq!(attrs(&it)["layout"], "center");
    let Node::Holder(node) = &it.nodes[0] else {
        panic!("no table");
    };
    assert_eq!(Grid::of(node).widths(node), widths);
    assert_eq!(it.steps(), 4);
    assert_eq!(
        it.size_table(table, &[1.], Width::Text, None),
        Err(Refused::Nothing)
    );
    for _ in 0..4 {
        it.undo();
    }
    assert_eq!(attrs(&it), before);
}

#[test]
fn a_line_between_two() {
    let mut it = editor(THREE);
    let table = key(&it);
    let rows = |it: &Editor| match &it.nodes[0] {
        Node::Holder(node) => (Grid::of(node).rows, Grid::of(node).columns),
        _ => panic!("no table"),
    };
    let (high, wide) = rows(&it);
    assert_eq!(it.add_line(table, Lines::Columns(1..1)), Ok(()));
    assert_eq!(it.selected_lines(), Some((table, 0..1, 1..2)));
    assert_eq!(it.add_line(table, Lines::Rows(high..high)), Ok(()));
    assert_eq!(it.selected_lines(), Some((table, high..high + 1, 0..1)));
    assert_eq!(rows(&it), (high + 1, wide + 1));
    assert!(it.add_line(table, Lines::Rows(99..99)).is_err());
}

#[test]
fn hundred_columns() {
    let cells = |kind: &str| {
        (0..100)
            .map(|at| format!("{kind}(p({at}))"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let rows = vec![format!("tr({})", cells("td")); 100].join(" ");
    let mut it = editor(&format!("table(tr({}) {rows})", cells("th")));
    let start = Instant::now();
    it.select_lines(key(&it), Lines::Columns(99..100));
    assert_eq!(it.table_act(TableAct::ColumnBack), Ok(()));
    assert_eq!(it.table_act(TableAct::CopyColumn), Ok(()));
    assert_eq!(it.table_act(TableAct::DeleteColumn), Ok(()));
    let took = start.elapsed();
    assert!(
        cfg!(debug_assertions) || took < Duration::from_millis(100),
        "{took:?}"
    );
    let Node::Holder(table) = &it.nodes[0] else {
        panic!()
    };
    assert_eq!((Grid::of(table).columns, Grid::of(table).rows), (100, 101));
}

/// How a table looks as a whole.
#[test]
fn settings_of_a_table() {
    let mut it = editor(THREE);
    let of = |it: &Editor, name: &str| it.document().unwrap()["content"][0]["attrs"][name].clone();
    for (act, name, on, off) in [
        (
            TableAct::Numbered,
            "isNumberColumnEnabled",
            json!(true),
            json!(false),
        ),
        (TableAct::Fixed, "displayMode", json!("fixed"), Value::Null),
    ] {
        assert_eq!(it.table_act(act), Ok(()));
        assert_eq!(of(&it, name), on);
        assert_eq!(it.table_act(act), Ok(()));
        assert_eq!(of(&it, name), off);
    }
    let table = key(&it);
    // A wide one that goes to the left stays as wide.
    assert_eq!(it.set_width(table, Width::Wide, None), Ok(()));
    assert_eq!(it.set_table_align(table, Align::Start), Ok(()));
    assert_eq!(
        (of(&it, "layout"), of(&it, "width")),
        (json!("align-start"), json!(1011))
    );
    assert_eq!(it.set_table_align(table, Align::Center), Ok(()));
    assert_eq!(
        (of(&it, "layout"), of(&it, "width")),
        (json!("center"), json!(1011))
    );
    schema::check(&it.document().unwrap());
}

// Charts.

const SALES: &str = "table(tr(th(p(Region)) th(p(Sales)) th(p(Share))) tr(td(p(North|)) td(p(10)) td(p(4))) tr(td(p(South)) td(p(20)) td(p(6))))";

fn with_chart() -> (Editor, u64) {
    let mut it = editor(SALES);
    let chart = it.make_chart().unwrap();
    (it, chart)
}

fn drawn(editor: &Editor, chart: u64) -> Vec<(String, Vec<Option<f64>>)> {
    let (chart, ..) = editor.read_chart(chart).expect("its table is there");
    chart
        .series
        .into_iter()
        .map(|it| (it.name, it.values))
        .collect()
}

#[test]
fn a_new_chart() {
    let (mut it, chart) = with_chart();
    let document = it.document().unwrap();
    schema::check(&document);
    // Below the table, with a line to go on, and the caret stays.
    assert_eq!(it.nodes.len(), 3);
    assert_eq!(
        (it.nodes[1].key(), it.charts_of(key(&it))),
        (chart, vec![chart])
    );
    let expected = [
        ("Sales".into(), vec![Some(10.), Some(20.)]),
        ("Share".into(), vec![Some(4.), Some(6.)]),
    ];
    assert_eq!(drawn(&it, chart), expected);
    // Confluence would save an empty group as "", and then says that it changed the page.
    assert!(!document["content"][1].to_string().contains("{}"));
    let mark = &document["content"][0]["marks"][0]["attrs"]["localId"];
    assert_eq!(
        &document["content"][1]["marks"][0]["attrs"]["sources"][0],
        mark
    );
    // A second one draws the same table by the same id.
    let second = it.make_chart().unwrap();
    assert_eq!(it.charts_of(key(&it)).len(), 2);
    assert_eq!(it.document().unwrap()["content"][0], document["content"][0]);
    assert!(drawn(&it, second) == drawn(&it, chart));
    assert!(it.undo() && it.undo() && !it.undo());
    assert_eq!(show(&it), SALES);
}

/// Deleting blocks with a table in them tells which charts it leaves.
#[test]
fn charts_of_deleted_blocks() {
    let (mut it, chart) = with_chart();
    let all: Vec<_> = it.nodes.iter().map(Node::key).collect();
    assert_eq!(it.charts_left_by(&all[..1]), [chart]);
    assert_eq!(it.charts_left_by(&all[1..]), [0_u64; 0]);
    assert_eq!(it.charts_left_by(&all), [0_u64; 0], "it goes too");
    let before = show(&it);
    assert_eq!(it.delete_blocks(&all[..1], &[chart]), Ok(()));
    assert!(it.charts().is_empty());
    assert!(it.undo());
    assert_eq!(show(&it), before);
}

#[test]
fn settings_of_a_chart() {
    let (mut it, chart) = with_chart();
    let (_, was, heads) = it.read_chart(chart).unwrap();
    assert_eq!(heads, ["Region", "Sales", "Share"]);
    let mut to = was.clone();
    to.shape = Shape::Line;
    to.series = vec![2, 1];
    to.colours = vec![None, Some("#ae2e24".into())];
    to.adds_up = true;
    // As someone types it, a word at a time.
    to.title = "Per ".into();
    assert_eq!(it.set_chart(chart, &to, false), Ok(()));
    let (shown, now, _) = it.read_chart(chart).unwrap();
    assert_eq!((&*now.title, shown.title.as_deref()), ("Per ", Some("Per")));
    to.title = "Per region".into();
    to.x_label = "Where".into();
    to.legend = Some(LegendAt::Right);
    (to.is_smooth, to.has_points, to.height) = (true, true, 400.);
    assert_eq!(it.set_chart(chart, &to, false), Ok(()));
    schema::check(&it.document().unwrap());
    // As it is after saving and opening it again.
    let again = Editor::new(it.document().as_ref());
    let (shown, now, _) = again.read_chart(again.charts()[0]).unwrap();
    assert_eq!(now, to);
    assert_eq!(
        (&*shown.series[0].name, shown.series[1].colour),
        ("Share", Some([0xae, 0x2e, 0x24]))
    );
    // What Jirst doesn't know stays.
    let Node::Whole(node) = &it.nodes[1] else {
        panic!()
    };
    let mut raw = node.raw.clone();
    raw["attrs"]["parameters"]["chartGroup"]["customizeTab"]["styleField"]["sparkle"] = 1.into();
    let mut document = it.document().unwrap();
    document["content"][1] = raw;
    let mut odd = Editor::new(Some(&document));
    let chart = odd.charts()[0];
    to.legend = None;
    to.title.clear();
    to.x_label.clear();
    assert_eq!(odd.set_chart(chart, &to, false), Ok(()));
    let text = odd.document().unwrap().to_string();
    assert!(text.contains("sparkle") && !text.contains("titlesField"));
    assert_eq!(odd.read_chart(chart).unwrap().1, to);
    assert!(odd.undo() && !odd.changed());
}

/// A chart can be in a cell of another table, and it stays with its own one.
#[test]
fn a_chart_in_a_cell() {
    let (it, chart) = with_chart();
    let mut document = it.document().unwrap();
    let node = document["content"][1].take();
    document["content"][1] = json!({"type": "table", "attrs": {}, "content": [
        {"type": "tableRow", "content": [
            {"type": "tableCell", "attrs": {}, "content": [node]}]}]});
    let before = drawn(&it, chart);
    let mut it = Editor::new(Some(&document));
    let [chart] = it.charts()[..] else {
        panic!("not found")
    };
    let table = key(&it);
    let first = it.nodes[0].children()[0].children()[0].children()[0].key();
    let caret = Spot { text: first, at: 0 };
    it.select(Selection {
        anchor: caret,
        head: caret,
    });
    assert_eq!(it.charts_of(table), [chart]);
    assert_eq!(it.table_act(TableAct::ColumnLeft), Ok(()));
    assert_eq!(drawn(&it, chart), before);
    // A copy of both draws the copy.
    let nodes = it.nodes[..2].to_vec();
    let below = it.nodes[2].key();
    let caret = Spot { text: below, at: 0 };
    it.select(Selection {
        anchor: caret,
        head: caret,
    });
    it.act(Act::Paste(nodes), Instant::now());
    assert_eq!(it.charts().len(), 2);
    let copy = it.charts()[1];
    assert!(it.table_of_chart(copy).unwrap().key() != table);
    assert_eq!(it.charts_of(table), [chart]);
}

/// A macro in a cell can have a table with its chart. Every way to copy it makes a pair of its own.
#[test]
fn copy_a_table_in_a_cell_with_its_chart() {
    let (it, _) = with_chart();
    let inner = it.document().unwrap()["content"].clone();
    let document = json!({"type": "doc", "version": 1, "content": [
        {"type": "table", "attrs": {}, "content": [{"type": "tableRow", "content": [
            {"type": "tableCell", "attrs": {}, "content": [{"type": "paragraph"}]},
            {"type": "tableCell", "attrs": {}, "content": [
                {"type": "bodiedExtension", "attrs": {"extensionType": "a", "extensionKey": "k"},
                    "content": [inner[0], inner[1]]}]}]}]},
        {"type": "paragraph"}]});
    type Copy = fn(&mut Editor);
    let ways: [(&str, Copy); 4] = [
        ("block", |it| {
            let table = key(it);
            it.copy_block(&[table]).unwrap();
        }),
        ("row", |it| it.table_act(TableAct::CopyRow).unwrap()),
        ("column", |it| {
            let table = key(it);
            it.select_lines(table, Lines::Columns(1..2));
            it.table_act(TableAct::CopyColumn).unwrap();
        }),
        ("paste", |it| {
            let nodes = vec![it.nodes[0].clone()];
            let caret = Spot {
                text: it.nodes[1].key(),
                at: 0,
            };
            it.select(Selection {
                anchor: caret,
                head: caret,
            });
            it.act(Act::Paste(nodes), Instant::now());
        }),
    ];
    for (name, copy) in ways {
        let mut it = Editor::new(Some(&document));
        let text = it.nodes[0].children()[0].children()[0].children()[0].key();
        let caret = Spot { text, at: 0 };
        it.select(Selection {
            anchor: caret,
            head: caret,
        });
        copy(&mut it);
        let [first, second] = it.charts()[..] else {
            panic!("{name}: {}", show(&it))
        };
        let of = |it: &Editor, chart| it.table_of_chart(chart).unwrap().key();
        assert_ne!(of(&it, first), of(&it, second), "{name}");
        let before = drawn(&it, first);
        it.select_lines(of(&it, second), Lines::Columns(0..1));
        assert_eq!(it.table_act(TableAct::ColumnLeft), Ok(()), "{name}");
        assert_eq!(drawn(&it, first), before, "{name}");
        assert_eq!(drawn(&it, second), before, "{name}");
    }
}

/// Only its cell is copied, not the table around it, so it goes on with the one that is there.
#[test]
fn copy_a_cell_with_the_chart_of_its_own_table() {
    let (it, _) = with_chart();
    let mut document = it.document().unwrap();
    let chart = document["content"][1].take();
    document["content"][1] = json!({"type": "paragraph"});
    document["content"][0]["content"][1]["content"][0]["content"]
        .as_array_mut()
        .unwrap()
        .push(chart);
    let source = Editor::new(Some(&document));
    for (columns, chart_count) in [(2, 2), (1, 2)] {
        let mut it = Editor::new(Some(&document));
        let mut part = source.nodes[0].clone();
        if let Node::Holder(table) = &mut part {
            let table = std::sync::Arc::make_mut(table);
            table.children = vec![table.children[1].clone()];
            if let Node::Holder(row) = &mut table.children[0] {
                std::sync::Arc::make_mut(row).children.truncate(columns);
            }
        }
        let last = it.nodes[0].children()[2].children()[0].children()[0].key();
        let caret = Spot { text: last, at: 0 };
        it.select(Selection {
            anchor: caret,
            head: caret,
        });
        it.act(Act::Paste(vec![part]), Instant::now());
        let charts = it.charts();
        assert_eq!(charts.len(), chart_count, "{}", show(&it));
        for chart in charts {
            assert_eq!(it.table_of_chart(chart).map(Node::key), Some(key(&it)));
        }
    }
}

/// Without a column for the names, the first one has them, also when another comes before it.
#[test]
fn names_that_nobody_chose() {
    let (it, chart) = with_chart();
    let before = drawn(&it, chart);
    let mut document = it.document().unwrap();
    let data = &mut document["content"][1]["attrs"]["parameters"]["chartGroup"]["dataTab"];
    data.as_object_mut().unwrap().remove("xAxisIdxField");
    let mut it = Editor::new(Some(&document));
    let first = it.nodes[0].children()[0].children()[0].children()[0].key();
    let caret = Spot { text: first, at: 0 };
    it.select(Selection {
        anchor: caret,
        head: caret,
    });
    assert_eq!(it.table_act(TableAct::ColumnLeft), Ok(()));
    let chart = it.charts()[0];
    assert_eq!(drawn(&it, chart), before);
    assert_eq!(it.read_chart(chart).unwrap().1.names, 1);
}

#[test]
fn chart_follows_its_table() {
    let (mut it, chart) = with_chart();
    let sales = |more: &[(&str, [f64; 2])]| -> Vec<(String, Vec<Option<f64>>)> {
        more.iter()
            .map(|(name, all)| (name.to_string(), all.map(Some).to_vec()))
            .collect()
    };
    let both = sales(&[("Sales", [10., 20.]), ("Share", [4., 6.])]);
    // A column in front of it, and one in between.
    for act in [
        TableAct::ColumnLeft,
        TableAct::ColumnRight,
        TableAct::ColumnOn,
        TableAct::CopyColumn,
    ] {
        assert_eq!(it.table_act(act), Ok(()));
        assert_eq!(drawn(&it, chart), both, "{act:?}");
        assert_eq!(
            it.read_chart(chart).unwrap().0.places,
            ["North", "South"],
            "{act:?}"
        );
    }
    let (mut it, chart) = with_chart();
    let mut to = it.read_chart(chart).unwrap().1;
    to.colours = vec![Some("#111111".into()), Some("#222222".into())];
    assert_eq!(it.set_chart(chart, &to, false), Ok(()));
    assert_eq!(it.move_lines(key(&it), Lines::Columns(2..3), 0), Ok(()));
    assert_eq!(drawn(&it, chart), both);
    // The other one keeps its colour when one goes.
    it.select_lines(key(&it), Lines::Columns(2..3));
    assert_eq!(it.table_act(TableAct::DeleteColumn), Ok(()));
    assert_eq!(drawn(&it, chart), sales(&[("Share", [4., 6.])]));
    assert_eq!(
        it.read_chart(chart).unwrap().1.colours,
        [Some("#222222".into())]
    );
    // All of this is undone with the table.
    assert!(it.undo());
    assert_eq!(drawn(&it, chart), both);
    // Typing in a cell.
    it.select_lines(key(&it), Lines::Rows(1..2));
    let Selection { anchor, .. } = it.selection();
    it.select(Selection {
        anchor,
        head: anchor,
    });
    it.act(typed("1"), Instant::now());
    assert_eq!(drawn(&it, chart)[1].1, [Some(14.), Some(6.)]);
    it.act(Act::Table(TableAct::DeleteTable), Instant::now());
    assert!(it.read_chart(chart).is_none() && it.table_of_chart(chart).is_none());
}

#[test]
fn copy_table_with_chart() {
    let (mut it, chart) = with_chart();
    let table = key(&it);
    let ends = [table, chart];
    assert_eq!(it.copy_block(&ends), Ok(()));
    let charts = it.charts();
    assert_eq!(charts.len(), 2);
    let copy = it.nodes[2].key();
    assert_eq!(
        (it.charts_of(table), it.charts_of(copy)),
        (vec![charts[0]], vec![charts[1]])
    );
    // A chart alone is another one of the same table.
    assert_eq!(it.copy_block(&[chart]), Ok(()));
    assert_eq!(it.charts_of(table).len(), 2);
    // Pasted in the same page, and what was cut comes back as it was.
    let (mut it, chart) = with_chart();
    let nodes = it.nodes[..2].to_vec();
    let last = it.nodes[2].key();
    let end = Spot { text: last, at: 0 };
    it.select(Selection {
        anchor: end,
        head: end,
    });
    it.act(Act::Paste(nodes.clone()), Instant::now());
    let charts = it.charts();
    assert_eq!(it.charts_of(key(&it)), [chart]);
    assert!(charts.len() == 2 && it.table_of_chart(charts[1]).unwrap().key() != key(&it));
    let mut gone = editor("p(|)");
    gone.act(Act::Paste(nodes.clone()), Instant::now());
    let id = |node: &Node| node.json()["marks"].clone();
    assert_eq!(id(&gone.nodes[0]), id(&nodes[0]));
    assert_eq!(gone.charts_of(key(&gone)).len(), 1);
}

#[test]
fn a_table_goes_with_its_charts() {
    let (mut it, _) = with_chart();
    assert!(it.removes_table(TableAct::DeleteTable) && !it.removes_table(TableAct::DeleteRow));
    it.select_lines(key(&it), Lines::Rows(0..3));
    assert!(it.removes_table(TableAct::DeleteRow));
    assert_eq!(it.remove_table_and_charts(TableAct::DeleteRow), Ok(()));
    assert!(it.charts().is_empty() && it.nodes.len() == 2);
    assert!(it.undo());
    assert_eq!(it.charts_of(key(&it)).len(), 1);
}

/// Plain cells are read from where they are, and must say what the saved table says.
#[test]
fn a_chart_reads_what_is_saved() {
    let mut it = editor(
        "table(tr(th(p(Region)) th(p(Sales)) th(p(<b:Sh>are))) tr(td(p(North|) p(  and  East)) td(ul(li(p(10)))) td(h2(4))) tr(td2x1(p(South)) td(p(6))))",
    );
    let chart = it.make_chart().unwrap();
    let raw = it.nodes[1].json()["attrs"]["parameters"].clone();
    let saved = crate::wiki::macros::chart::OfTable::new(&it.nodes[0].json()).unwrap();
    let (shown, _, heads) = it.read_chart(chart).unwrap();
    assert_eq!(heads, saved.heads());
    assert_eq!(heads, ["Region", "Sales", "Share"]);
    let saved = saved.chart(&raw);
    assert_eq!(shown.places, saved.places);
    assert_eq!(shown.places[0], "North and East");
    let values = |it: &Chart| -> Vec<_> { it.series.iter().map(|it| it.values.clone()).collect() };
    assert_eq!(values(&shown), values(&saved));
}
