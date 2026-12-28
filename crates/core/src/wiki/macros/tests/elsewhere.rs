//! Macros that show other pages, people and labels. The pages of [`site`] are those of the space
//! C50 on the test site, and "measured" is what `export_view` made of them on 2026-12-28.

use std::sync::Arc;

use super::*;

const SPACE: u64 = 7;
const HOST: u64 = 10;

fn text(words: &str) -> Value {
    paragraph(words)
}

fn body(key: &str, params: &[(&str, &str)], inside: Value) -> Value {
    with_body(node(key, params), inside)
}

fn cell(kind: &str, inside: Value) -> Value {
    json!({"type": kind, "content": [inside]})
}

fn table(rows: &[&[Value]]) -> Value {
    let rows: Vec<Value> = rows
        .iter()
        .map(|cells| json!({"type": "tableRow", "content": cells}))
        .collect();
    json!({"type": "table", "content": rows})
}

fn head(words: &str) -> Value {
    cell("tableHeader", text(words))
}

fn plain(words: &str) -> Value {
    cell("tableCell", text(words))
}

/// Heads at the side.
fn side(all: &[(&str, &str)]) -> Value {
    let rows: Vec<[Value; 2]> = all.iter().map(|it| [head(it.0), plain(it.1)]).collect();
    let rows: Vec<&[Value]> = rows.iter().map(|it| &it[..]).collect();
    table(&rows)
}

impl Copy {
    pub(super) fn add(&mut self, id: u64, title: &str, labels: &[&str], content: Value) {
        self.put(&[labelled(page(id, title, Some(1)), labels)]);
        self.write(id, in_doc(content));
    }

    fn reused(&self, on: u64, key: &str, params: &[(&str, &str)]) -> Arc<Reused> {
        match self.out(on, key, params) {
            Out::Own { value, .. } => value.downcast().ok().unwrap(),
            Out::Problem(why) => panic!("{why}"),
            _ => panic!(),
        }
    }

    fn problem(&self, on: u64, key: &str, params: &[(&str, &str)]) -> String {
        match self.out(on, key, params) {
            Out::Problem(why) => why,
            _ => panic!("{key} {params:?} shows something"),
        }
    }

    fn table(&self, params: &[(&str, &str)]) -> Table {
        let params = [&[("cql", "label = \"c50-r\"")], params].concat();
        match self.out(HOST, "detailssummary", &params) {
            Out::Table(it) => it,
            _ => panic!("{params:?}"),
        }
    }

    fn labels(&self, key: &str, params: &[(&str, &str)]) -> Vec<String> {
        match self.out(HOST, key, params) {
            Out::Labels(it) => it.labels.into_iter().map(|it| it.name).collect(),
            _ => panic!("{params:?}"),
        }
    }
}

fn site() -> Copy {
    let mut copy = empty();
    let spaces = [
        space(SPACE, "C50", "C50 macros", Some(1)),
        space(8, "HR", "People & more", None),
    ];
    copy.store.put_spaces(&spaces).unwrap();
    copy.put(&[page(1, "Home", None)]);
    copy.add(
        HOST,
        "C50 host",
        &["c50-host", "c50-x"],
        json!([text("Host.")]),
    );
    let link = json!({"type": "text", "text": "a link", "marks": [
        {"type": "link", "attrs": {"href": "#Before"}}]});
    copy.add(
        11,
        "C50 source",
        &["c50-x"],
        json!([
            heading(2, "Before"),
            body(
                "excerpt",
                &[],
                json!([{"type": "paragraph", "content": [
                {"type": "text", "text": "First excerpt with "}, link]}, text("Second line.")])
            ),
            body(
                "excerpt",
                &[("name", "terms")],
                json!([text("Terms of payment.")])
            ),
            body(
                "excerpt",
                &[("name", "secret"), ("hidden", "true")],
                json!([text("Hidden words.")])
            ),
            text("After."),
        ]),
    );
    let only = body("excerpt", &[("name", "only")], json!([text("Only named.")]));
    copy.add(12, "C50 only named", &[], json!([only]));
    copy.add(
        13,
        "C50 no excerpt",
        &[],
        json!([text("Nothing marked here.")]),
    );
    copy.add(14, "C50: colon", &[], json!([text("Colon text.")]));
    let to = |title: &str| node("include", &[("", title)]);
    copy.add(
        15,
        "C50 loop A",
        &[],
        json!([text("Text of A."), to("C50 loop B")]),
    );
    copy.add(
        16,
        "C50 loop B",
        &[],
        json!([text("Text of B."), to("C50 loop A")]),
    );
    let post = Content {
        kind: Kind::Blog,
        parent: None,
        // Already the next day where its writer is.
        made: Some("2026-12-27T23:37:16Z".parse().unwrap()),
        ..page(17, "C50 post", None)
    };
    copy.put(&[labelled(post, &["c50-x"])]);
    let excerpt = body("excerpt", &[], json!([text("Excerpt of the post.")]));
    copy.write(17, in_doc(json!([excerpt, text("Rest of the post.")])));
    copy
}

fn with_properties() -> Copy {
    let mut copy = site();
    let details = |params: &[(&str, &str)], inside| body("details", params, inside);
    let r = &["c50-r"][..];
    copy.add(
        21,
        "C50 one",
        &["c50-r", "c50-x"],
        json!([details(
            &[],
            json!([side(&[
                ("Owner", "Kim"),
                ("Cost", "1.200"),
                ("Due", "2026-03-01"),
                ("Red, or blue", "red"),
            ])])
        )]),
    );
    copy.add(
        22,
        "C50 two",
        r,
        json!([
            details(
                &[],
                json!([side(&[("Cost", "90"), ("Owner", "Sam"), ("Extra", "bold")])])
            ),
            text("x"),
        ]),
    );
    // Heads on top: only the first row below them counts.
    let top = table(&[
        &["Owner", "Cost", "Due"].map(head),
        &["Ada", "300", "2025-12-24"].map(plain),
        &["Second", "1", "2020-01-01"].map(plain),
    ]);
    copy.add(23, "C50 three", r, json!([details(&[], json!([top]))]));
    copy.add(
        24,
        "C50 four",
        r,
        json!([
            details(
                &[("id", "plan")],
                json!([side(&[("Owner", "Plan owner"), ("Phase", "Design")])])
            ),
            details(
                &[("id", "other")],
                json!([side(&[("Owner", "Other owner")])])
            ),
        ]),
    );
    copy.add(
        25,
        "C50 five",
        r,
        json!([
            details(&[], json!([side(&[("Owner", "Eve"), ("Cost", "5")])])),
            details(&[], json!([side(&[("Owner", "Mallory"), ("Cost", "6")])])),
        ]),
    );
    // Hidden, and only the first table.
    copy.add(
        26,
        "C50 six",
        r,
        json!([details(
            &[("hidden", "true")],
            json!([
                text("Intro."),
                side(&[("Owner", "Hid")]),
                side(&[("Due", "2027-01-01"), ("Owner", "Again")]),
            ])
        )]),
    );
    copy.add(
        27,
        "C50 seven",
        r,
        json!([details(&[], json!([text("No table at all.")]))]),
    );
    copy.add(28, "C50 eight", r, json!([text("No properties.")]));
    let no_heads = table(&[&["Owner", "Plain"].map(plain), &["Cost", "7"].map(plain)]);
    copy.add(29, "C50 nine", r, json!([details(&[], json!([no_heads]))]));
    let both = table(&[
        &["Key", "Value"].map(head),
        &[head("Owner"), plain("Both")],
        &[head("Cost"), plain("8")],
    ]);
    copy.add(30, "C50 ten", r, json!([details(&[], json!([both]))]));
    copy
}

fn column(table: &Table, name: &str) -> Vec<String> {
    let at = table.columns.iter().position(|it| it == name).unwrap();
    let words = table.rows.iter().map(|row| match &row.cells[at] {
        Cell::Title(title) => title.clone(),
        Cell::Value { blocks, .. } | Cell::Text(blocks) => said(blocks),
        Cell::Number(it) => it.to_string(),
        _ => panic!(),
    });
    words.collect()
}

/// How many macros are left, at any depth.
pub(super) fn macros_in(blocks: &[Block]) -> usize {
    let mut count = 0;
    adf::each_part(blocks, &mut |part| match part {
        adf::Part::Macro(_) => count += 1,
        adf::Part::Text(_, line) => {
            count += line
                .iter()
                .filter(|it| matches!(it, Inline::Macro(_)))
                .count();
        }
        adf::Part::Media(_) => {}
    });
    count
}

fn in_line(node: &Value) -> Value {
    json!({"type": "inlineExtension", "attrs": node["attrs"].clone()})
}

/// What `export_view` gave.
#[test]
fn includes_as_confluence_does() {
    let copy = site();
    let whole = "Before First excerpt with a link Second line. Terms of payment. After.";
    for page in ["C50 source", "C50:C50 source", "c50 SOURCE"] {
        assert_eq!(
            said(&copy.reused(HOST, "include", &[("", page)]).blocks),
            whole
        );
    }
    let excerpts: [(&[(&str, &str)], &str); 6] = [
        (&[], "First excerpt with a link Second line."),
        (&[("name", "terms")], "Terms of payment."),
        (&[("name", "TERMS")], "Terms of payment."),
        (&[("name", "secret")], "Hidden words."),
        (&[("name", "nope")], ""),
        (
            &[("nopanel", "true")],
            "First excerpt with a link Second line.",
        ),
    ];
    for (params, words) in excerpts {
        let params = [&[("", "C50 source")], params].concat();
        let it = copy.reused(HOST, "excerpt-include", &params);
        assert_eq!(said(&it.blocks), words, "{params:?}");
        assert_eq!(it.framed, !params.contains(&("nopanel", "true")));
    }
}

#[test]
fn excerpt_by_name() {
    let copy = site();
    let of = |page: &str, name: &str| {
        copy.reused(HOST, "excerpt-include", &[("", page), ("name", name)])
    };
    // Without a name, one that has a name will do when there is no other.
    assert_eq!(said(&of("C50 only named", "").blocks), "Only named.");
    assert_eq!(of("C50 no excerpt", "").empty, "This page has no excerpt.");
    let none = of("C50 source", "nope");
    assert_eq!(none.empty, "This page has no excerpt called “nope”.");
    assert_eq!(none.name(), "Excerpt from C50 source");
}

#[test]
fn names_of_a_page() {
    let copy = site();
    for (page, words) in [
        ("C50 only named", "Only named."),
        ("c50:C50 only named", "Only named."),
        // A title with a colon isn't in the space C50.
        ("C50: colon", "Colon text."),
        // The day of the writer, and that of the clock of the site.
        (
            "/2026/12/28/C50 post",
            "Excerpt of the post. Rest of the post.",
        ),
        (
            "/2026/12/27/C50 post",
            "Excerpt of the post. Rest of the post.",
        ),
        (
            r#"<ac:link><ri:page ri:space-key="C50" ri:content-title="C50 only named" /></ac:link>"#,
            "Only named.",
        ),
        (r#"<ri:page ri:content-title="C50: colon"/>"#, "Colon text."),
        (
            r#"<ri:blog-post ri:posting-day="2026/12/28" ri:content-title="C50 post"/>"#,
            "Excerpt of the post. Rest of the post.",
        ),
    ] {
        let it = copy.reused(HOST, "include", &[("", page)]);
        assert_eq!(said(&it.blocks), words, "{page}");
    }
    // A blog post needs its day.
    assert!(
        copy.problem(HOST, "include", &[("", "C50 post")])
            .contains("C50 post")
    );
}

#[test]
fn includes_itself() {
    let mut copy = site();
    let itself = "This page includes itself.";
    let on_host = copy.reused(HOST, "include", &[("", "C50 loop A")]);
    assert_eq!(
        said(&on_host.blocks),
        format!("Text of A. Text of B. {itself}")
    );
    // On A itself, B has it.
    let on_a = copy.reused(15, "include", &[("", "C50 loop B")]);
    assert_eq!(said(&on_a.blocks), format!("Text of B. {itself}"));
    assert_eq!(copy.problem(15, "include", &[("", "C50 loop A")]), itself);
    // Also when it is in something that has text of its own.
    let own = |title: &str| node("include", &[("", title)]);
    let synced = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "r", "localId": "l"},
        "content": [own("Zone")]});
    let zone = |inside| body("toc-zone", &[], json!([heading(2, "Zone"), inside]));
    let all = json!([
        zone(own("Zone")),
        body("panel", &[], json!([own("Zone")])),
        synced
    ]);
    copy.add(19, "Zone", &[], all);
    let it = copy.reused(HOST, "include", &[("", "Zone")]);
    assert_eq!(macros_in(&it.blocks), 0);
    copy.add(31, "One", &[], json!([zone(own("Other"))]));
    copy.add(32, "Other", &[], json!([zone(own("One"))]));
    let it = copy.reused(HOST, "include", &[("", "One")]);
    assert_eq!(macros_in(&it.blocks), 0);
    // An excerpt of the page itself is fine, unless it is in that excerpt.
    let own = node("excerpt-include", &[("", "C50 round")]);
    let round = body("excerpt", &[], json!([text("Round."), own]));
    copy.add(18, "C50 round", &[], json!([round]));
    let it = copy.reused(18, "excerpt-include", &[("", "C50 round")]);
    assert_eq!(said(&it.blocks), "Round. This excerpt includes itself.");
}

#[test]
fn five_deep_and_not_too_much() {
    let mut copy = site();
    for at in 0..8 {
        let next = format!("Deep {}", at + 1);
        let inside = json!([
            text(&format!("Text {at}.")),
            node("include", &[("", &next)])
        ]);
        copy.add(40 + at, &format!("Deep {at}"), &[], inside);
    }
    let it = copy.reused(HOST, "include", &[("", "Deep 0")]);
    // What is deeper is a link.
    assert_eq!(
        said(&it.blocks),
        "Text 0. Text 1. Text 2. Text 3. Text 4. Deep 5"
    );
    assert!(!it.is_cut);
    // Ten times ten times a hundred.
    let long: Vec<Value> = (0..100).map(|it| text(&it.to_string())).collect();
    copy.add(60, "Long", &[], json!(long));
    for (id, title, of) in [(61, "Ten", "Long"), (62, "More", "Ten")] {
        copy.add(
            id,
            title,
            &[],
            json!(vec![node("include", &[("", of)]); 10]),
        );
    }
    for _ in 0..2 {
        let it = copy.reused(HOST, "include", &[("", "More")]);
        assert!(it.is_cut && it.blocks.len() > 1500 && it.blocks.len() <= 2000);
    }
    let out = copy.out(HOST, "include", &[("", "More")]);
    assert!(said(&out.plain()).ends_with(CUT));
    // Every macro of the page has that many of its own.
    let around = copy.around(HOST);
    let of = |title| {
        let out = work_out(&read(&node("include", &[("", title)])), &around).unwrap();
        said(&out.plain())
    };
    assert!(of("More").ends_with(CUT));
    assert!(of("C50: colon").ends_with("Colon text."));
}

/// Macros in an included page are about that page.
#[test]
fn macros_of_the_other_page() {
    let mut copy = site();
    copy.put(&[
        page(50, "Parent there", Some(1)),
        page(51, "Child there", Some(50)),
    ]);
    let chart = json!({"type": "extension", "attrs": {"extensionType": "com.atlassian.chart",
        "extensionKey": "chart:default", "parameters": {}}});
    let line = json!({"type": "paragraph", "content": [{"type": "text", "text": "Of "},
        {"type": "inlineExtension", "attrs": node("excerpt-include",
            &[("", "C50 only named"), ("nopanel", "true")])["attrs"].clone()}]});
    let unknown = json!({"type": "extension", "attrs": {"extensionType": "com.example",
        "extensionKey": "poll", "parameters": {"macroMetadata": {"title": "Poll"}}}});
    let hidden = body("details", &[("hidden", "true")], json!([text("Not this")]));
    let panel = json!({"type": "panel", "attrs": {"panelType": "info"},
        "content": [node("children", &[])]});
    let wrapped = json!({"type": "extension", "attrs": {"extensionType": "com.example",
        "extensionKey": "__confluenceADFMigration__", "parameters": {}}});
    copy.write(
        50,
        in_doc(json!([panel, line, chart, unknown, wrapped, hidden])),
    );
    let it = copy.reused(HOST, "include", &[("", "Parent there")]);
    assert_eq!(
        said(&it.blocks),
        "Child there Of Only named. Chart, on Parent there Poll, on Parent there \
            Macro, on Parent there"
    );
    // The same in what has text of its own, and in a task.
    let list = || node("children", &[]);
    let task = json!({"type": "taskList", "attrs": {"localId": "a"}, "content": [
        {"type": "taskItem", "attrs": {"localId": "b", "state": "TODO"},
            "content": [in_line(&node("contributors", &[]))]}]});
    let decision = json!({"type": "decisionList", "attrs": {"localId": "c"}, "content": [
        {"type": "decisionItem", "attrs": {"localId": "d", "state": "DECIDED"},
            "content": [in_line(&node("contributors", &[]))]}]});
    let all = json!([
        body("toc-zone", &[], json!([list()])),
        body("panel", &[], json!([list()])),
        body("expand", &[], json!([list()])),
        task,
        decision,
    ]);
    copy.add(53, "Inside", &[], all);
    copy.put(&[page(54, "Below inside", Some(53))]);
    let it = copy.reused(HOST, "include", &[("", "Inside")]);
    assert_eq!(macros_in(&it.blocks), 0);
    let words = format!("{:?}", it.blocks);
    assert_eq!(words.matches("Below inside").count(), 3);
    assert_eq!(words.matches("Kim Sample").count(), 2);
    copy.add(
        55,
        "With contents",
        &[],
        json!([node("toc", &[]), heading(2, "Costs")]),
    );
    let it = copy.reused(HOST, "include", &[("", "With contents")]);
    let words = format!("{:?}", it.blocks);
    assert!(
        words.contains("/pages/55/") && !words.contains("\"#Costs"),
        "{words}"
    );
    // Links go to where they went there.
    let it = copy.reused(HOST, "excerpt-include", &[("", "C50 source")]);
    let Block::Paragraph { text, .. } = &it.blocks[0] else {
        panic!()
    };
    let Inline::Text { marks, .. } = &text[1] else {
        panic!()
    };
    let link = marks.link.as_deref().unwrap();
    assert!(
        link.contains("/pages/11/") && link.ends_with("#Before"),
        "{link}"
    );
}

#[test]
fn not_allowed() {
    let mut copy = site();
    let of = |copy: &Copy, title: &str| {
        let why = copy.problem(HOST, "include", &[("", title)]);
        why.replace(title, "it")
    };
    let nowhere = of(&copy, "Nowhere");
    assert!(nowhere.contains("you can't see it"));
    // This person loses it.
    copy.store.remove(&[11]).unwrap();
    assert_eq!(of(&copy, "C50 source"), nowhere);
    assert_eq!(of(&copy, "XX:C50 source"), nowhere);
    // That Jirst doesn't have its text yet is something else.
    copy.put(&[page(52, "Late", Some(1))]);
    assert!(of(&copy, "Late").contains("doesn't have the text"));
    let nothing = copy.problem(HOST, "excerpt-include", &[]);
    assert_eq!(nothing, "Choose a page for this macro.");
}

#[test]
fn source_changes() {
    let mut copy = site();
    let now = |copy: &Copy| {
        said(
            &copy
                .reused(HOST, "excerpt-include", &[("", "C50 only named")])
                .blocks,
        )
    };
    assert_eq!(now(&copy), "Only named.");
    let mut newer = page(12, "C50 only named", Some(1));
    newer.version = newer.version.map(|it| Version {
        number: 2,
        at: it.at + TimeDelta::hours(1),
    });
    copy.put(&[newer]);
    let excerpt = body("excerpt", &[("name", "only")], json!([text("New words.")]));
    copy.write(12, in_doc(json!([excerpt])));
    assert_eq!(now(&copy), "New words.");
}

/// Measured, but for the order of two rows of one page, which Confluence changes every time.
#[test]
fn reports_as_confluence_does() {
    let copy = with_properties();
    let all = copy.table(&[]);
    assert_eq!(
        all.columns,
        [
            "Title",
            "Cost",
            "Due",
            "Extra",
            "Owner",
            "Phase",
            "Red, or blue"
        ]
    );
    // The last changed first. A page without a macro isn't in it, one without a table is.
    assert_eq!(
        column(&all, "Title"),
        [
            "ten", "nine", "seven", "six", "five", "five", "four", "four", "three", "two", "one"
        ]
        .map(|it| format!("C50 {it}"))
    );
    let owners = [
        "Both",
        "Plain",
        "",
        "Hid",
        "Eve",
        "Mallory",
        "Plan owner",
        "Other owner",
        "Ada",
        "Sam",
        "Kim",
    ];
    assert_eq!(column(&all, "Owner"), owners);
    let plan = copy.table(&[("id", "plan")]);
    assert_eq!(column(&plan, "Owner"), ["Plan owner"]);
    let some = copy.table(&[
        ("headings", "\"Red, or blue\",Cost,Nope"),
        ("firstcolumn", "Project"),
    ]);
    assert_eq!(some.columns, ["Project", "Red, or blue", "Cost", "Nope"]);
    let counts = [
        ("showCommentsCount", "true"),
        ("showLikesCount", "true"),
        ("showPageLabels", "true"),
    ];
    let counts = copy.table(&counts);
    assert_eq!(counts.columns[7..], ["Comments", "Likes", "Labels"]);
    assert_eq!(column(&counts, "Labels").last().unwrap(), "c50-r, c50-x");
    assert!(all.gaps.is_none());
}

#[test]
fn sorts_a_report() {
    let copy = with_properties();
    let by = |name: &str, reverse: &str, column_of: &str| {
        let params = [("sortBy", name), ("reverseSort", reverse)];
        column(&copy.table(&params), column_of)
    };
    // As numbers, where "300" isn't before "5". Empty ones are last both ways.
    let up = ["5", "6", "7", "8", "90", "300", "1.200"];
    assert_eq!(by("Cost", "false", "Cost")[..7], up);
    let mut down = up;
    down.reverse();
    assert_eq!(by("cost", "true", "Cost")[..7], down);
    assert_eq!(by("Due", "false", "Due")[..2], ["2025-12-24", "2026-03-01"]);
    assert_eq!(by("Title", "false", "Title")[0], "C50 five");
    assert_eq!(by("Modified", "true", "Title")[0], "C50 one");
    // By a column that doesn't show.
    let params = [("sortBy", "Cost"), ("headings", "Owner")];
    let table = copy.table(&params);
    assert_eq!(table.columns, ["Title", "Owner"]);
    assert_eq!(column(&table, "Owner")[..2], ["Eve", "Mallory"]);
    // One word makes it a column of words.
    let words = |all: &[&str]| -> Vec<bool> {
        let mut copy = site();
        for (at, it) in all.iter().enumerate() {
            let details = body("details", &[], json!([side(&[("A", it)])]));
            copy.add(
                70 + at as u64,
                &format!("P{at}"),
                &["c50-r"],
                json!([details]),
            );
        }
        let cells = copy.table(&[]).rows.into_iter();
        let is_number = |it: &Cell| {
            matches!(
                it,
                Cell::Value {
                    key: Key::Number(_),
                    ..
                }
            )
        };
        cells.map(|row| is_number(&row.cells[1])).collect()
    };
    assert_eq!(words(&["€ 10", "9"]), [true, true]);
    assert_eq!(words(&["10", "soon"]), [false, false]);
}

#[test]
fn report() {
    let mut copy = site();
    for at in 0..200 {
        let cost = (at * 7 % 200).to_string();
        let details = body(
            "details",
            &[],
            json!([side(&[("Red, or blue", &cost), ("B", "x")])]),
        );
        let title = format!("Project {at}");
        copy.add(1000 + at, &title, &["c50-r"], json!([details]));
    }
    let params = [("headings", "\"Red, or blue\""), ("sortBy", "Red, or blue")];
    let table = copy.table(&params);
    let wanted: Vec<String> = (0..200).map(|it| it.to_string()).collect();
    assert_eq!(column(&table, "Red, or blue"), wanted);
    assert_eq!((table.page, table.more, table.gaps), (30, false, None));
    // A page whose text isn't here yet is missing, and the report says so.
    copy.put(&[labelled(page(2000, "Late", Some(1)), &["c50-r"])]);
    assert!(copy.table(&[]).gaps.is_some());
    assert!(
        copy.problem(HOST, "detailssummary", &[])
            .contains("Choose a label")
    );
}

#[test]
fn counts_in_a_report() {
    let mut copy = site();
    for (id, likes) in [(70, 2), (71, 11)] {
        let details = body("details", &[], json!([side(&[("A", "x")])]));
        copy.add(id, &format!("P{id}"), &["c50-r"], json!([details]));
        let it = page(id, &format!("P{id}"), Some(1));
        let extras = Extras {
            labels: vec!["c50-r".into()],
            likes,
            ..Extras::default()
        };
        copy.put(&[Content {
            extras: Some(extras),
            ..it
        }]);
    }
    let at = Version {
        number: 1,
        at: copy.now.at,
    };
    let comment = Comment {
        id: 5,
        page: 70,
        parent: None,
        by: Some(ME.into()),
        at: at.at,
        version: at,
        doc: doc(&["A comment"]),
        likes: None,
        liked: None,
        about: None,
    };
    copy.store.put_comments(&[comment]).unwrap();
    let shown = [("showCommentsCount", "true"), ("showLikesCount", "true")];
    let table = copy.table(&[&shown[..], &[("sortBy", "Likes")]].concat());
    assert_eq!(column(&table, "Likes"), ["2", "11"]);
    assert_eq!(column(&table, "Comments"), ["1", "0"]);
    let down = [("sortBy", "Likes"), ("reverseSort", "true")];
    let table = copy.table(&[&shown[..], &down].concat());
    assert_eq!(column(&table, "Likes"), ["11", "2"]);
    // A property with the name of a count wins from that count.
    for (id, value) in [(70, "b"), (71, "a")] {
        let details = body("details", &[], json!([side(&[("Likes", value)])]));
        copy.write(id, in_doc(json!([details])));
    }
    let table = copy.table(&[&shown[..], &[("sortBy", "Likes")]].concat());
    let ids: Vec<_> = table.rows.iter().map(|it| it.id).collect();
    assert_eq!(ids, [71, 70]);
}

#[test]
fn too_much_for_a_report() {
    let mut copy = site();
    let details = |inside: Value| json!([body("details", &[], json!([inside]))]);
    for at in 0..1001 {
        copy.add(
            1000 + at,
            &format!("P{at}"),
            &["c50-r"],
            details(side(&[("A", "x")])),
        );
    }
    let table = copy.table(&[]);
    assert_eq!(table.rows.len(), 1000);
    assert!(table.gaps.unwrap().contains("first 1,000 pages"));
    let mut copy = site();
    let long: Vec<Value> = (0..11_000).map(|_| text("x")).collect();
    let long = json!({"type": "tableCell", "content": long});
    for id in [70, 71] {
        let cells = self::table(&[&[head("A"), long.clone()]]);
        copy.add(id, &format!("P{id}"), &["c50-r"], details(cells));
    }
    assert!(copy.table(&[]).gaps.unwrap().contains("too much"));
}

/// A report with a report in its cells, on a page that is in it.
#[test]
fn report_in_a_report() {
    let mut copy = site();
    let again = node("detailssummary", &[("cql", "label = \"c50-r\"")]);
    let cells = table(&[&[head("Again"), cell("tableCell", again)]]);
    let details = body("details", &[], json!([cells]));
    copy.add(80, "Round", &["c50-r"], json!([details]));
    let table = copy.table(&[]);
    assert_eq!(column(&table, "Again"), ["detailssummary, on Round"]);
}

#[test]
fn labels_as_confluence_does() {
    let mut copy = with_properties();
    let elsewhere = Content {
        space: 8,
        ..page(90, "Rules", None)
    };
    copy.put(&[labelled(elsewhere, &["vat"])]);
    let labels = |key: &str, params: &[(&str, &str)]| copy.labels(key, params);
    assert_eq!(labels("listlabels", &[]), ["c50-host", "c50-r", "c50-x"]);
    assert_eq!(labels("listlabels", &[("spaceKey", "HR")]), ["vat"]);
    assert_eq!(
        labels("listlabels", &[("excludedLabels", "c50-x")]),
        ["c50-host", "c50-r"]
    );
    assert_eq!(labels("listlabels", &[("spaceKey", "@all")]).len(), 4);
    let own = ("spaceKey", "C50");
    assert_eq!(
        labels("popular-labels", &[own]),
        ["c50-r", "c50-x", "c50-host"]
    );
    assert_eq!(
        labels("popular-labels", &[("count", "2")]),
        ["c50-r", "c50-x"]
    );
    assert_eq!(
        labels("popular-labels", &[own, ("style", "heatmap")]),
        ["c50-host", "c50-r", "c50-x"]
    );
    // Also its own, next to its other one.
    let mut related = labels("related-labels", &[]);
    related.sort();
    assert_eq!(related, ["c50-host", "c50-r", "c50-x"]);
    assert_eq!(labels("related-labels", &[("labels", "c50-r")]), ["c50-x"]);
    assert_eq!(
        labels("related-labels", &[("labels", "c50-r,c50-host")]),
        ["c50-x"]
    );
    assert!(labels("related-labels", &[("labels", "nope")]).is_empty());
    let Out::Labels(it) = copy.out(HOST, "listlabels", &[]) else {
        panic!()
    };
    assert_eq!((it.space, it.gaps), (Some(SPACE), None));
    assert!(
        copy.problem(HOST, "listlabels", &[("spaceKey", "NO")])
            .contains("NO")
    );
}

#[test]
fn who_wrote_it() {
    let mut copy = site();
    copy.store
        .put_people(&[("sam".into(), "Sam".into())])
        .unwrap();
    let show = [("showCount", "true")];
    let names = |copy: &Copy, params: &[(&str, &str)]| match copy.out(11, "contributors", params) {
        Out::People(it) => Some(
            it.people
                .iter()
                .map(|it| (it.who.words().to_string(), it.count))
                .collect::<Vec<_>>(),
        ),
        Out::Ask => None,
        _ => panic!(),
    };
    let kim = || "Kim Sample".to_string();
    assert_eq!(names(&copy, &show), Some(vec![(kim(), Some(1))]));
    assert_eq!(names(&copy, &[]), Some(vec![(kim(), None)]));
    let changed = |number, by: &str| {
        let it = page(11, "C50 source", Some(1));
        Content {
            version: it.version.map(|it| Version {
                number,
                at: it.at + TimeDelta::hours(number as i64),
            }),
            changed_by: Some(by.into()),
            ..it
        }
    };
    copy.put(&[changed(2, "sam")]);
    let both = vec![(kim(), Some(1)), ("Sam".into(), Some(1))];
    assert_eq!(names(&copy, &show), Some(both));
    let last = [("order", "update"), ("limit", "1")];
    assert_eq!(names(&copy, &last), Some(vec![("Sam".into(), None)]));
    // Nobody here knows who made the second of three.
    copy.put(&[changed(3, "sam")]);
    assert_eq!(names(&copy, &show), None);
    copy.put(&[changed(2, ME)]);
    for more in [
        ("include", "authors,labels"),
        ("include", "comments"),
        ("scope", "children"),
        ("spaces", "C50"),
    ] {
        assert_eq!(names(&copy, &[more]), None, "{more:?}");
    }
}

#[test]
fn people_and_spaces() {
    let copy = site();
    let Out::People(it) = copy.out(HOST, "profile", &[("user", ME)]) else {
        panic!()
    };
    assert_eq!(it.people[0].who.words(), "Kim Sample");
    // Someone that this copy never saw can still exist.
    let other = copy.out(HOST, "profile-picture", &[("User", "sam")]);
    assert!(matches!(other, Out::Ask));
    assert!(
        copy.problem(HOST, "profile", &[])
            .contains("Choose a person")
    );
    let Out::Table(all) = copy.out(HOST, "spaces", &[]) else {
        panic!()
    };
    assert_eq!(column(&all, "Name"), ["C50 macros", "People & more"]);
    assert!(all.rows[0].address.ends_with("/wiki/spaces/C50/overview"));
    let Out::Table(none) = copy.out(HOST, "spaces", &[("", "favorite")]) else {
        panic!()
    };
    assert!(none.rows.is_empty());
    assert!(matches!(copy.out(HOST, "spaces", &[("", "new")]), Out::Ask));
    let mut copy = copy;
    let team = Space {
        categories: Some(vec!["teams".into()]),
        ..space(9, "FIN", "Finance", None)
    };
    copy.store.put_spaces(&[team]).unwrap();
    let Out::Table(by) = copy.out(HOST, "spaces", &[("", "category")]) else {
        panic!()
    };
    assert_eq!(column(&by, "Name"), ["Finance"]);
    assert_eq!(column(&by, "Categories"), ["teams"]);
    let words = said(&copy.out(HOST, "space-details", &[]).plain());
    assert!(
        words.starts_with("Name C50 macros Key C50 Overview Home"),
        "{words}"
    );
}
