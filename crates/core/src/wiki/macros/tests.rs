use std::{
    cmp::Reverse,
    collections::BTreeSet,
    path::PathBuf,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    adf::{self, Block, Inline, PanelKind},
    fake_wiki::{ACCOUNT_ID, FakeWiki, Trouble, doc},
    model::Account,
    store::DbKey,
    wiki::{Asked, Comment, Extras, FileOf, Kind, Life, Space, Text, Version, WikiAsk},
};

const ME: &str = "70121:kim";

/// What the test site made of each macro, and the pages it had.
#[derive(Deserialize)]
struct Recorded {
    now: DateTime<Utc>,
    pages: Vec<OnSite>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct OnSite {
    id: u64,
    kind: String,
    space: String,
    title: String,
    parent: Option<u64>,
    position: Option<i64>,
    made: DateTime<Utc>,
    changed: DateTime<Utc>,
    version: u64,
    labels: Vec<String>,
    starred: bool,
    doc: Option<Value>,
}

#[derive(Deserialize)]
struct Case {
    #[serde(rename = "macro")]
    key: String,
    on: Option<String>,
    params: serde_json::Map<String, Value>,
    titles: Vec<Value>,
    text: String,
}

struct Copy {
    _dir: TempDir,
    path: PathBuf,
    key: DbKey,
    store: Store,
    now: cql::Now,
    site: SiteUrl,
}

const C19: u64 = 264633;
const C01: u64 = 98318;
const HOST: u64 = 362498;

fn empty() -> Copy {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example-wiki.db");
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&path, &key).unwrap();
    store
        .put_people(&[(ME.into(), "Kim Sample".into())])
        .unwrap();
    store.set_copied().unwrap();
    store.set_extras_complete().unwrap();
    store.set_texts_complete().unwrap();
    store.set_comments_complete().unwrap();
    store.set_files_complete().unwrap();
    Copy {
        _dir: dir,
        path,
        key,
        store,
        now: cql::Now {
            at: "2026-12-27T12:00:00Z".parse().unwrap(),
            zone: chrono_tz::Europe::Amsterdam,
            me: ME.into(),
            week_start: None,
            space: None,
        },
        site: SiteUrl::parse("example").unwrap(),
    }
}

fn space(id: u64, key: &str, name: &str, home: Option<u64>) -> Space {
    Space {
        id,
        key: key.into(),
        name: name.into(),
        personal: false,
        archived: false,
        description: String::new(),
        home,
        categories: Some(Vec::new()),
        starred: Some(key == "C01"),
        operations: None,
    }
}

fn page(id: u64, title: &str, parent: Option<u64>) -> Content {
    let at: DateTime<Utc> = "2026-12-01T09:00:00Z".parse().unwrap();
    let at = at + TimeDelta::minutes(id as i64);
    Content {
        id,
        kind: Kind::Page,
        space: 7,
        parent,
        position: Some(id as i64),
        title: title.into(),
        status: Life::Current,
        version: Some(Version { number: 1, at }),
        live: false,
        made: Some(at),
        made_by: Some(ME.into()),
        owner: Some(ME.into()),
        changed_by: Some(ME.into()),
        extras: Some(Extras::default()),
        limits: None,
        contributed: None,
        operations: None,
    }
}

fn labelled(it: Content, labels: &[&str]) -> Content {
    let labels = labels.iter().map(|it| it.to_string()).collect();
    Content {
        extras: Some(Extras {
            labels,
            ..Extras::default()
        }),
        ..it
    }
}

fn recorded() -> (Copy, Recorded) {
    let recorded: Recorded = serde_json::from_str(include_str!("recorded.json")).unwrap();
    let mut copy = empty();
    copy.now.at = recorded.now;
    let store = &mut copy.store;
    let spaces = [
        space(C19, "C19", "C19 macros", Some(264803)),
        space(C01, "C01", "C01 planning", Some(98495)),
    ];
    store.put_spaces(&spaces).unwrap();
    for it in &recorded.pages {
        let version = Version {
            number: it.version,
            at: it.changed,
        };
        let content = Content {
            kind: match &*it.kind {
                "blog" => Kind::Blog,
                "folder" => Kind::Folder,
                _ => Kind::Page,
            },
            live: it.kind == "live",
            space: if it.space == "C19" { C19 } else { C01 },
            position: it.position,
            version: Some(version),
            made: Some(it.made),
            extras: Some(Extras {
                labels: it.labels.clone(),
                starred: it.starred,
                ..Extras::default()
            }),
            ..page(it.id, &it.title, it.parent)
        };
        store.put_content(&[content]).unwrap();
        if let Some(doc) = &it.doc {
            let text = Text {
                title: it.title.clone(),
                doc: doc.clone(),
                version: Some(version),
            };
            assert!(store.put_text(it.id, &text).unwrap());
        }
    }
    let version = |at: &str| Version {
        number: 1,
        at: at.parse().unwrap(),
    };
    // These two aren't in the recording, only what the macros made of them.
    let comment = Comment {
        id: 5,
        page: 264872,
        parent: None,
        by: Some(ME.into()),
        at: version("2026-12-27T03:53:42Z").at,
        version: version("2026-12-27T03:53:42Z"),
        doc: doc(&["A comment"]),
        likes: None,
        liked: None,
        about: None,
    };
    store.put_comments(&[comment]).unwrap();
    let file = FileOf {
        id: "att100804".into(),
        page: 264872,
        name: "c19-notes.txt".into(),
        kind: "text/plain".into(),
        media: "m".into(),
        version: version("2026-12-27T03:54:00Z"),
        about: Default::default(),
    };
    store.put_files(&[file]).unwrap();
    (copy, recorded)
}

fn node(key: &str, params: &[(&str, &str)]) -> Value {
    let params: serde_json::Map<_, _> = params
        .iter()
        .map(|(name, value)| (name.to_string(), json!({"value": value})))
        .collect();
    json!({"type": "extension", "attrs": {"extensionType": CORE, "extensionKey": key,
        "parameters": {"macroParams": params}}})
}

fn with_body(mut node: Value, body: Value) -> Value {
    node["type"] = "bodiedExtension".into();
    node["content"] = body;
    node
}

fn paragraph(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

fn heading(level: u8, words: &str) -> Value {
    json!({"type": "heading", "attrs": {"level": level},
        "content": [{"type": "text", "text": words}]})
}

fn in_doc(content: Value) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

fn read(node: &Value) -> Macro {
    match adf::read(&in_doc(json!([node]))).remove(0) {
        Block::Macro(it) => it,
        _ => panic!("no macro"),
    }
}

impl Copy {
    fn around(&self, page: u64) -> Around<'_> {
        Around::new(page, None, &self.store, &self.now, &self.site)
    }

    fn out(&self, page: u64, key: &str, params: &[(&str, &str)]) -> Out {
        work_out(&read(&node(key, params)), &self.around(page)).unwrap()
    }

    fn pages(&self, page: u64, key: &str, params: &[(&str, &str)]) -> Pages {
        match self.out(page, key, params) {
            Out::Pages(pages) => pages,
            Out::Problem(why) => panic!("{why}"),
            _ => panic!("{key} {params:?} gives no list"),
        }
    }

    fn put(&mut self, all: &[Content]) {
        self.store.put_content(all).unwrap();
    }

    fn write(&mut self, id: u64, doc: Value) {
        let it = self.store.content(id).unwrap().unwrap();
        let text = Text {
            title: it.title,
            doc,
            version: it.version,
        };
        assert!(self.store.put_text(id, &text).unwrap());
    }
}

fn titles(out: &Out) -> Vec<String> {
    match out {
        Out::Pages(it) => it.rows.iter().map(|it| it.title.clone()).collect(),
        Out::Table(it) => it
            .rows
            .iter()
            .map(|it| match &it.cells[0] {
                Cell::Title(title) => title.clone(),
                _ => panic!(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn names(pages: &Pages) -> Vec<&str> {
    pages.rows.iter().map(|it| &*it.title).collect()
}

/// All words of blocks.
fn said(blocks: &[Block]) -> String {
    let mut all = Vec::new();
    for block in blocks {
        all.push(match block {
            Block::Paragraph { text, .. } | Block::Heading { text, .. } => adf::words(text),
            Block::List { items, .. } => {
                let items = items.iter().map(|it| said(it));
                items.collect::<Vec<_>>().join(" ")
            }
            Block::Panel { blocks, .. } | Block::Expand { blocks, .. } => said(blocks),
            Block::Table { rows, .. } => {
                let cells = rows.iter().flatten().map(|it| said(&it.blocks));
                cells.collect::<Vec<_>>().join(" ")
            }
            Block::Layout { columns, .. } => {
                let columns = columns.iter().map(|it| said(&it.blocks));
                columns.collect::<Vec<_>>().join(" ")
            }
            Block::Code { text, .. } => text.clone(),
            _ => String::new(),
        });
    }
    all.join(" ")
}

#[test]
fn as_confluence_does() {
    let (copy, recorded) = recorded();
    let mut wrong = Vec::new();
    for case in &recorded.cases {
        let on = case.on.as_deref().unwrap_or("C19 host");
        let on = recorded.pages.iter().find(|it| it.title == on).unwrap().id;
        let params: Vec<(&str, String)> = case
            .params
            .iter()
            .map(|(name, value)| (&**name, value.as_str().unwrap().replace("{me}", ME)))
            .collect();
        let params: Vec<(&str, &str)> = params.iter().map(|(a, b)| (*a, &**b)).collect();
        let has = |name: &str| params.iter().any(|(it, _)| *it == name);
        let mut out = copy.out(on, &case.key, &params);
        if let ("recently-updated" | "content-by-user", Out::Pages(pages)) = (&*case.key, &mut out)
        {
            // Confluence only looks at the second, and then at the id.
            pages
                .rows
                .sort_by_key(|it| (Reverse(it.at.unwrap().timestamp()), it.id));
        }
        let place = format!("{} {params:?}", case.key);
        let mut ours = titles(&out);
        let mut theirs: Vec<String> = case
            .titles
            .iter()
            .filter_map(|it| it.as_str().map(String::from))
            .collect();
        let failed = case.text.contains("unable-to-render") || case.text.contains("Fout bij");
        match &*case.key {
            "toc" => {
                let contents = match out {
                    Out::Contents(it) => it,
                    // Confluence says itself what is wrong with a pattern.
                    Out::Ask if failed => continue,
                    _ => panic!("{place}"),
                };
                // Without a level 1 or 2 at the start, `outline` gives an error on the site.
                if failed {
                    assert!(contents.headings.len() > 3, "{place}");
                    continue;
                }
                let ours = contents.headings.iter().map(|it| it.words.to_uppercase());
                let theirs = case.titles.iter();
                let theirs = theirs.map(|it| it[2].as_str().unwrap().to_uppercase());
                if !ours.eq(theirs) {
                    wrong.push(format!("{place}: {:?}", contents.headings));
                }
                // The depth in the HTML isn't clear once a level is skipped.
                if params.is_empty() || case.params.contains_key("outline") {
                    for (ours, theirs) in contents.headings.iter().zip(&case.titles) {
                        let skips = ["Deep one"].contains(&&*ours.words);
                        let same =
                            theirs[0] == ours.depth && theirs[1].as_str() == ours.number.as_deref();
                        if !same && !skips {
                            wrong.push(format!("{place}: {ours:?}, not {theirs}"));
                        }
                    }
                }
                continue;
            }
            "cheese" | "loremipsum" => {
                assert_eq!(said(&out.plain()), case.text, "{place}");
                continue;
            }
            // Only Confluence knows who changed something before the last one.
            "search" if has("contributor") => {
                assert!(matches!(out, Out::Ask), "{place}");
                continue;
            }
            "index" => {
                // The site leaves these two out.
                let theirs_too = |it: &String| it != "Élan C19" && it != "#sign C19";
                assert!(!ours.iter().all(theirs_too), "{place}");
                ours.retain(theirs_too);
            }
            // The order is what fits best, or when someone starred it.
            "search" if has("maxLimit") && theirs.len() == 4 => {
                assert_eq!(ours.len(), 4, "{place}");
                continue;
            }
            "search" | "favpages" => {
                ours.sort();
                theirs.sort();
            }
            "contentbylabel" if !has("sort") => {
                ours.sort();
                theirs.sort();
            }
            // Jirst doesn't know who added a file, and says so.
            "recently-updated" | "content-by-user" if has("author") => {
                if case.titles.iter().any(|it| it == "c19-notes.txt") {
                    let Out::Pages(pages) = &out else { panic!() };
                    assert!(pages.gaps.unwrap().contains("who added them"));
                }
                theirs.retain(|it| it != "c19-notes.txt");
                if ours.len() > theirs.len() {
                    assert!(has("max"), "{place}");
                    ours.truncate(theirs.len());
                }
            }
            _ => {}
        }
        let nothing_chosen = case.key == "contentbylabel" && params.is_empty();
        let is_problem = matches!(out, Out::Problem(_));
        if ours != theirs || is_problem != (failed || nothing_chosen) {
            wrong.push(format!("{place}: {ours:?}, not {theirs:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(recorded.cases.len() > 120);
}

#[test]
fn plain_of_every_macro() {
    let (copy, _) = recorded();
    let zone = with_body(node("toc-zone", &[]), json!([heading(2, "Inside")]));
    let mut seen = BTreeSet::new();
    for about in known() {
        assert!(seen.insert(about.key), "{} is there twice", about.key);
        let params: Vec<(&str, &str)> = about
            .params
            .iter()
            .filter(|it| it.required)
            .map(|it| match (it.kind, it.name) {
                (ParamKind::Labels, _) => (it.name, "c19-a"),
                (ParamKind::Page, _) => (it.name, "C19 item 2"),
                (ParamKind::Cql, _) => (it.name, "label = \"c19-a\""),
                (ParamKind::People, _) => (it.name, ME),
                (ParamKind::Choice(all), _) => (it.name, all[0].0),
                (_, "") => ("", "c19-b"),
                (_, "jql") => (it.name, "order by key"),
                _ => (it.name, "quartz"),
            })
            .collect();
        let node = node(about.key, &params);
        if about.key == "tasks-report-macro" {
            // The copy doesn't have the tasks of everyone.
            let out = work_out(&read(&node), &copy.around(HOST)).unwrap();
            assert!(matches!(out, Out::Ask));
            continue;
        }
        let out = match about.key {
            "toc-zone" => {
                let doc = in_doc(json!([zone]));
                let around = Around::new(HOST, Some(&doc), &copy.store, &copy.now, &copy.site);
                work_out(&read(&zone), &around).unwrap()
            }
            "info" | "tip" | "note" | "warning" | "panel" | "section" | "column" | "expand"
            | "excerpt" | "details" => {
                let node = with_body(node, json!([paragraph("Inside")]));
                work_out(&read(&node), &copy.around(HOST)).unwrap()
            }
            "chart" => {
                let node = with_body(node, json!([regions(None)]));
                work_out(&read(&node), &copy.around(HOST)).unwrap()
            }
            "jira" => copy.out(HOST, "jira", &[("key", "BELV-1")]),
            "space-attachments" => copy.out(HOST, "space-attachments", &[]),
            "viewpdf" | "viewdoc" | "viewxls" | "viewppt" | "view-file" | "multimedia" => {
                let params = [("name", "c19-notes.txt")];
                copy.out(264872, about.key, &params)
            }
            // Of a page with one version.
            "contributors" => copy.out(67576, "contributors", &[]),
            _ => work_out(&read(&node), &copy.around(HOST)).unwrap(),
        };
        assert!(!matches!(out, Out::Ask | Out::Problem(_)), "{}", about.key);
        // Nobody sees an anchor.
        assert_eq!(
            out.plain().is_empty(),
            about.key == "anchor",
            "{}",
            about.key
        );
    }
    assert_eq!(seen.len(), 60);
}

/// A table with a mark that has this id, which is how a chart finds it.
fn regions(id: Option<&str>) -> Value {
    let cell = |kind: &str, words: &str| json!({"type": kind, "content": [paragraph(words)]});
    let row = |kind: &str, words: [&str; 3]| json!({"type": "tableRow", "content": words.map(|it| cell(kind, it))});
    let mut table = json!({"type": "table", "attrs": {"localId": "table"}, "content": [
        row("tableHeader", ["Region", "Sales", "Share"]),
        row("tableCell", ["North", "1.200,50", "45%"]),
        row("tableCell", ["South", "€ 1.300", "35%"]),
        row("tableCell", ["North", "10", "soon"]),
        row("tableCell", ["", "", ""]),
    ]});
    if let Some(id) = id {
        table["marks"] = json!([{"type": "fragment", "attrs": {"localId": id}}]);
    }
    table
}

/// As the editor of today writes it.
fn chart(kind: &str, columns: &[&str], more: Value) -> Value {
    let mut group = json!({"dataTab": {"xAxisIdxField": "0", "yAxisIdxField": columns},
        "customizeTab": {
            "styleField": {"height": "400", "orientation": "horizontal",
                "colorLinear1": "var(--ds-chart-red-bold, #F15B50)", "colorLinear2": "#22A06B"},
            "titlesField": {"chartTitle": "Per region", "yLabel": "Euros"},
            "legendField": {"showLegend": true, "legendPosition": "bottom"}}});
    if more["aggregateData"] == true {
        group["dataTab"]["aggregateData"] = true.into();
    }
    json!({"type": "extension",
        "attrs": {"extensionType": "com.atlassian.chart", "extensionKey": "chart:default",
            "localId": "chart", "parameters": {"chartType": kind, "extensionTitle": "Chart",
                "dataConsumerFallback": ["old"], "chartGroup": group}},
        "marks": [{"type": "dataConsumer", "attrs": {"sources": ["data"]}}]})
}

/// What a page with these blocks gives for its last one.
fn drawn(blocks: Vec<Value>) -> Out {
    let copy = empty();
    let it = match adf::read(&in_doc(json!(blocks))).pop() {
        Some(Block::Macro(it) | Block::Chart(it)) => it,
        _ => panic!("no macro"),
    };
    let doc = in_doc(json!(blocks));
    let around = Around::new(HOST, Some(&doc), &copy.store, &copy.now, &copy.site);
    work_out(&it, &around).unwrap()
}

fn as_chart(out: Out) -> Chart {
    match out {
        Out::Chart(chart) => chart,
        Out::Problem(why) => panic!("{why}"),
        _ => panic!("no chart"),
    }
}

#[test]
fn charts_of_a_table() {
    // In something else, as people put them.
    let table = json!({"type": "expand", "attrs": {"title": "Data"},
        "content": [regions(Some("data"))]});
    let it = as_chart(drawn(vec![
        table.clone(),
        chart("BAR", &["1", "2"], json!({})),
    ]));
    assert_eq!(it.places, ["North", "South", "North (2)"]);
    assert_eq!(it.series[0].values, [Some(1200.5), Some(1300.), Some(10.)]);
    assert_eq!(it.series[1].values, [Some(45.), Some(35.), None]);
    assert_eq!(it.series[0].colour, Some([0xf1, 0x5b, 0x50]));
    assert_eq!((it.unread, it.height), (1, 400.));
    assert_eq!(it.unit, None);
    assert_eq!(it.legend, Some(LegendAt::Bottom));
    assert!(it.is_sideways && !it.is_stacked);
    // Rows with one name together.
    let whole = chart("LINE", &["1"], json!({"aggregateData": true}));
    let it = as_chart(drawn(vec![table.clone(), whole]));
    assert_eq!(it.places, ["North", "South"]);
    assert_eq!(it.series[0].values, [Some(1210.5), Some(1300.)]);
    // A pie has one series.
    let it = as_chart(drawn(vec![table, chart("PIE", &["2", "1"], json!({}))]));
    assert_eq!((it.series.len(), it.unit.as_deref()), (1, Some("%")));
}

#[test]
fn chart_without_its_table() {
    let chart = chart("BAR", &["1"], json!({}));
    for table in [None, Some("other")] {
        // Someone copied the chart to another page, or took the table away.
        let out = drawn(vec![regions(table), chart.clone()]);
        assert!(
            matches!(out, Out::Problem(why) if why.contains("isn't on the page any more")),
            "{table:?}"
        );
    }
    let copy = empty();
    let it = match adf::read(&in_doc(json!([chart]))).pop() {
        Some(Block::Macro(it) | Block::Chart(it)) => it,
        _ => panic!("no macro"),
    };
    // Its page isn't copied yet.
    let out = work_out(&it, &copy.around(HOST)).unwrap();
    assert!(matches!(out, Out::Problem(why) if why.contains("isn't here yet")));
}

#[test]
fn spoken() {
    let out = drawn(vec![regions(Some("data")), chart("BAR", &["1"], json!({}))]);
    assert_eq!(out.spoken().unwrap(), "Bar chart, Per region");
    assert_eq!(
        said(&out.plain()),
        "Region Sales North 1,200.5 South 1,300 North (2) 10"
    );
}

#[test]
fn old_charts() {
    let old = |params: &[(&str, &str)]| {
        drawn(vec![with_body(
            node("chart", params),
            json!([regions(None)]),
        )])
    };
    // The series are rows, and a pie takes the last one.
    let it = as_chart(old(&[("type", "bar")]));
    assert_eq!(it.places, ["Sales", "Share"]);
    assert_eq!(it.series.len(), 4);
    assert_eq!(it.series[0].values, [Some(1200.5), Some(0.45)]);
    let upright = [
        ("type", "area"),
        ("dataOrientation", "vertical"),
        ("stacked", "true"),
        ("dataDisplay", "before"),
        ("legend", "false"),
    ];
    let it = as_chart(old(&upright));
    assert_eq!(it.places[..2], ["North", "South"]);
    assert_eq!(it.shape, Shape::Area);
    assert!(it.is_stacked && it.legend.is_none());
    assert_eq!(it.shown.unwrap().0, Side::Above);
    let it = as_chart(old(&[("dataOrientation", "vertical")]));
    assert_eq!((it.shape, it.series.len()), (Shape::Pie, 1));
    assert_eq!(it.series[0].name, "Sales");
    // Only the rows with a number to go across.
    let cell = |it: &str| json!({"type": "tableCell", "content": [paragraph(it)]});
    let rows = [
        ["Year", "Cost"],
        ["2024", "5"],
        ["x", "6"],
        ["2025", "7"],
        ["", ""],
    ];
    let rows = rows.map(|row| json!({"type": "tableRow", "content": row.map(cell)}));
    let numbers = json!([{"type": "table", "content": rows}]);
    let scatter = [("type", "scatter"), ("dataOrientation", "vertical")];
    let it = as_chart(drawn(vec![with_body(node("chart", &scatter), numbers)]));
    assert_eq!(it.xs, [2024., 2025.]);
    assert_eq!(it.series[0].values, [Some(5.), Some(7.)]);
    assert_eq!(it.unread, 1);

    assert!(matches!(old(&[("type", "gantt")]), Out::Ask));
    assert!(matches!(old(&[("columns", "1,2")]), Out::Ask));
    let empty = drawn(vec![with_body(
        node("chart", &[]),
        json!([paragraph("Later")]),
    )]);
    assert!(matches!(empty, Out::Problem(_)));
    // A table that only Confluence sees.
    let list = node("jira", &[("jqlQuery", "project = AB")]);
    let mut in_line = list.clone();
    in_line["type"] = "inlineExtension".into();
    for body in [
        json!([list]),
        json!([regions(None), list]),
        json!([{"type": "somethingNew"}]),
        json!([{"type": "paragraph", "content": [in_line]}]),
        json!([{"type": "expand", "attrs": {"title": "More"}, "content": [regions(None)]}]),
    ] {
        let out = drawn(vec![with_body(node("chart", &[]), body.clone())]);
        assert!(matches!(out, Out::Ask), "{body}");
    }
    // A place to go to is no table.
    let anchor = json!({"type": "inlineExtension", "attrs": {"extensionKey": "anchor",
        "extensionType": "com.atlassian.confluence.macro.core",
        "parameters": {"macroParams": {"": {"value": "here"}}}}});
    let body = json!([{"type": "paragraph", "content": [anchor]}, regions(None)]);
    as_chart(drawn(vec![with_body(node("chart", &[]), body)]));
}

#[test]
fn plain_of_the_other_results() {
    let kim = Person {
        id: ME.into(),
        name: Some("Kim".into()),
    };
    let unknown = Person {
        id: "x".into(),
        name: None,
    };
    let label = Label {
        name: "vat".into(),
        count: Some(3),
    };
    let own = Out::Own {
        name: "Chart",
        value: std::sync::Arc::new(3),
        plain: adf::read(&doc(&["1 2 3"])),
    };
    let people = |people: Vec<Person>| {
        let someone = |who| Someone {
            who,
            count: None,
            at: None,
        };
        Out::People(People {
            name: "People".into(),
            people: people.into_iter().map(someone).collect(),
            in_line: false,
            of: Vec::new(),
        })
    };
    let labels = |labels| {
        Out::Labels(LabelList {
            name: "Labels".into(),
            space: None,
            labels,
            by_size: false,
            gaps: None,
            empty: "There are no labels.",
        })
    };
    for (out, words, spoken) in [
        (people(vec![kim, unknown]), "Kim Someone", "People, 2 items"),
        (labels(vec![label]), "vat (3)", "Labels, 1 item"),
        (people(vec![]), "There is nobody to show.", "People, empty"),
        (labels(vec![]), "There are no labels.", "Labels, empty"),
        (own, "1 2 3", "Chart"),
        (Out::Problem("No.".into()), "No.", "No."),
    ] {
        assert_eq!(said(&out.plain()), words);
        assert_eq!(out.spoken().unwrap(), spoken);
    }
    assert!(Out::Ask.plain().is_empty() && Out::Ask.spoken().is_none());
}

#[test]
fn plain_keeps_levels_links_and_tables() {
    let (copy, _) = recorded();
    let blocks = copy.out(HOST, "children", &[("all", "true")]).plain();
    let [Block::List { first: None, items }] = &blocks[..] else {
        panic!()
    };
    assert_eq!(items.len(), 3);
    // "C19 deep" is in the item above it.
    let [
        Block::Paragraph { text, .. },
        Block::List { items: below, .. },
    ] = &items[2][..]
    else {
        panic!()
    };
    let Inline::Text { text, marks } = &text[0] else {
        panic!()
    };
    assert_eq!(text, "C19 item 1");
    let address = "https://example.atlassian.net/wiki/spaces/C19/pages/264850/C19+item+1";
    assert_eq!(marks.link.as_deref(), Some(address));
    assert_eq!(said(&below[0]), "C19 deep");

    let table = [
        ("labels", "c19-a,c19-c"),
        ("showLikesCount", "true"),
        ("maxResults", "1"),
    ];
    let out = copy.out(HOST, "content-report-table", &table);
    assert_eq!(
        said(&out.plain()),
        "Title Creator Modified Likes C19 gamma Kim Sample 27 Dec 2026 0 There are more."
    );
    let spoken = "Content with the labels c19-a, c19-c, 1 item, and there are more";
    assert_eq!(out.spoken().unwrap(), spoken);

    let list = [("cql", "label = \"c19-c\" and space = C19")];
    let out = copy.out(HOST, "contentbylabel", &list);
    assert_eq!(
        out.spoken().unwrap(),
        "Content with the label c19-c, 1 item"
    );
    assert!(said(&out.plain()).starts_with("C19 gamma (C19 macros, c19-c)"));
    let none = copy.out(
        HOST,
        "contentbylabel",
        &[("cql", "label = \"none\" and type = page")],
    );
    assert_eq!(said(&none.plain()), "Nothing fits this filter.");
    assert_eq!(none.spoken().unwrap(), "Content with the label none, empty");
}

#[test]
fn labels_with_signs() {
    let labels = params::Labels::read("+a -b c, D", false);
    let fits = |own: &[&str]| labels.fit(&labelled(page(1, "x", None), own)).unwrap();
    assert!(fits(&["a", "c"]));
    assert!(fits(&["A", "d", "e"]));
    assert!(!fits(&["a"]));
    assert!(!fits(&["c"]));
    assert!(!fits(&["a", "b", "c"]));
    let only_without = params::Labels::read("-b", false);
    let unknown = Content {
        extras: None,
        ..page(1, "x", None)
    };
    assert_eq!(only_without.fit(&unknown), None);
    assert_eq!(params::Labels::default().fit(&unknown), Some(true));
}

/// Unknown labels are never the same as no labels.
#[test]
fn what_the_copy_does_not_know_goes_to_confluence() {
    let mut copy = empty();
    copy.store
        .put_spaces(&[space(7, "AB", "Team", None)])
        .unwrap();
    let blog = |id, extras| Content {
        kind: Kind::Blog,
        extras,
        ..page(id, "Post", None)
    };
    copy.put(&[blog(1, None), page(2, "Page", None)]);
    let ask =
        |copy: &Copy, key, params: &[(&str, &str)]| matches!(copy.out(2, key, params), Out::Ask);
    let label = [("labels", "vat")];
    assert!(ask(&copy, "blog-posts", &label));
    assert!(ask(&copy, "contentbylabel", &label));
    assert!(ask(&copy, "content-report-table", &label));
    assert!(ask(&copy, "recently-updated", &label));
    assert!(ask(&copy, "navmap", &[("", "vat")]));
    assert!(ask(&copy, "contentbylabel", &[("cql", "label = vat")]));
    // Nobody looks at the labels here.
    assert_eq!(names(&copy.pages(2, "blog-posts", &[])), ["Post"]);
    // The post can't be in this list, whatever its labels are.
    assert!(!ask(
        &copy,
        "contentbylabel",
        &[("cql", "label = vat and type = page")]
    ));
    copy.put(&[blog(1, Some(Extras::default()))]);
    assert!(!ask(&copy, "blog-posts", &label));
    for (key, params) in [
        ("contentbylabel", [("cql", "label = vat and foo = 3")]),
        (
            "contentbylabel",
            [("cql", "type = page and mention = currentUser()")],
        ),
        ("contentbylabel", [("labels", "my:own")]),
        ("search", [("query", "a AND b")]),
        ("global-reports", [("width", "50%")]),
        ("highlight", [("color", "red")]),
    ] {
        assert!(ask(&copy, key, &params), "{key}");
    }
    let mut other = node("toc", &[]);
    other["attrs"]["extensionType"] = "com.example.app".into();
    let out = work_out(&read(&other), &copy.around(2)).unwrap();
    assert!(
        matches!(out, Out::Ask),
        "a macro of an app with the same name"
    );
}

#[test]
fn says_what_can_be_missing() {
    let (mut copy, _) = recorded();
    let gaps = |copy: &Copy, key, params: &[(&str, &str)]| copy.pages(HOST, key, params).gaps;
    assert_eq!(gaps(&copy, "children", &[]), None);
    // A file can have the label too, unless the filter says that it's about pages.
    let files = |copy: &Copy, cql| {
        let gaps = gaps(copy, "contentbylabel", &[("cql", cql)]);
        gaps.is_some_and(|it| it.starts_with("Files"))
    };
    assert!(files(&copy, "label = \"c19-a\""));
    assert!(!files(
        &copy,
        "label = \"c19-a\" and type in (page, blogpost)"
    ));
    let search = [("query", "C19")];
    assert!(gaps(&copy, "search", &search).unwrap().contains("Comments"));
    copy.store.drop_setting("sync.texts_done").unwrap();
    assert!(
        gaps(&copy, "search", &search)
            .unwrap()
            .contains("still copying")
    );
    assert_eq!(gaps(&copy, "recently-updated", &[]), None);
    // Nobody knows yet whether this one is starred.
    let starred = [("spaces", "@favorite")];
    assert_eq!(gaps(&copy, "blog-posts", &starred), None);
    let late = Space {
        starred: None,
        ..space(9, "LATE", "Late", None)
    };
    copy.store.put_spaces(&[late]).unwrap();
    assert!(gaps(&copy, "blog-posts", &starred).is_some());
    assert_eq!(gaps(&copy, "blog-posts", &[]), None);
    let counted = |copy: &Copy, shows| {
        let params = [("labels", "c19-a"), ("showCommentsCount", shows)];
        match copy.out(HOST, "content-report-table", &params) {
            Out::Table(it) => it.gaps.is_none(),
            _ => panic!(),
        }
    };
    assert!(counted(&copy, "true"));
    // Files and comments come later than the pages.
    copy.store.drop_setting("sync.files_done").unwrap();
    assert!(
        gaps(&copy, "recently-updated", &[])
            .unwrap()
            .contains("still copying")
    );
    assert_eq!(
        gaps(&copy, "recently-updated", &[("types", "comment")]),
        None
    );
    copy.store.drop_setting("sync.comments_done").unwrap();
    assert!(gaps(&copy, "recently-updated", &[("types", "comment")]).is_some());
    assert_eq!(gaps(&copy, "recently-updated", &[("types", "page")]), None);
    assert!(!counted(&copy, "true") && counted(&copy, "false"));
    copy.store.drop_setting("sync.lists_done").unwrap();
    for key in [
        "children",
        "pagetree",
        "recently-updated",
        "index",
        "blog-posts",
    ] {
        assert!(
            gaps(&copy, key, &[]).unwrap().contains("still copying"),
            "{key}"
        );
    }
    // The answer to a filter isn't certain before everything is here.
    let list = copy.out(HOST, "contentbylabel", &[("cql", "label = \"c19-a\"")]);
    assert!(matches!(list, Out::Ask));
}

#[test]
fn someone_loses_a_page() {
    let (mut copy, _) = recorded();
    let all = [("all", "true")];
    assert!(names(&copy.pages(HOST, "children", &all)).contains(&"C19 deep"));
    let list = [("cql", "label = \"c19-a\"")];
    let lists: [(&str, &[(&str, &str)]); 6] = [
        ("children", &all),
        ("pagetree", &[]),
        ("contentbylabel", &list),
        ("recently-updated", &[("max", "200")]),
        ("index", &[]),
        ("search", &[("query", "deep")]),
    ];
    let names_it = |copy: &Copy, (key, params)| {
        titles(&copy.out(HOST, key, params)).contains(&"C19 deep".to_string())
    };
    assert!(lists.iter().all(|it| names_it(&copy, *it)));
    copy.store.remove(&[100730]).unwrap();
    assert!(!lists.iter().any(|it| names_it(&copy, *it)));
    let gone = copy.out(HOST, "children", &[("page", "C19 deep")]);
    let never = copy.out(HOST, "children", &[("page", "C19 none")]);
    let why = |out: &Out| said(&out.plain()).replace("deep", "none");
    assert_eq!(why(&gone), why(&never));
}

#[test]
fn trash_drafts_and_archived_spaces_are_not_listed() {
    let mut copy = empty();
    let old = Space {
        archived: true,
        ..space(8, "OLD", "Old", None)
    };
    copy.store
        .put_spaces(&[space(7, "AB", "Team", None), old])
        .unwrap();
    let with = |id, status| Content {
        status,
        ..labelled(page(id, &format!("p{id}"), Some(1)), &["vat"])
    };
    let elsewhere = Content {
        space: 8,
        ..with(6, Life::Current)
    };
    copy.put(&[
        page(1, "Top", None),
        with(2, Life::Current),
        with(3, Life::Trashed),
        with(4, Life::Archived),
        with(5, Life::Draft),
        elsewhere,
    ]);
    assert_eq!(names(&copy.pages(1, "children", &[])), ["p2"]);
    let list = copy.pages(1, "contentbylabel", &[("labels", "vat")]);
    assert_eq!(names(&list), ["p2"]);
}

#[test]
fn previews() {
    let (copy, _) = recorded();
    let home = ("page", "C19 macros Home");
    let shown = |key, params: &[(&str, &str)], title: &str| {
        let pages = copy.pages(HOST, key, params);
        let row = pages.rows.iter().find(|it| it.title == title).unwrap();
        said(row.preview.as_deref().unwrap())
    };
    let simple = ("excerptType", "simple");
    let rich = ("excerptType", "rich content");
    // The list of children has the first line only.
    assert_eq!(
        shown("children", &[home, simple], "C19 alpha"),
        "The excerpt of alpha."
    );
    let whole = "The excerpt of alpha. Its second line.";
    let list = ("cql", "label = \"c19-b\"");
    assert_eq!(shown("contentbylabel", &[list, simple], "C19 alpha"), whole);
    assert_eq!(shown("contentbylabel", &[list, rich], "C19 alpha"), whole);
    assert_eq!(shown("children", &[home, simple], "C19 beta"), "");
    let beta = shown("children", &[home, rich], "C19 beta");
    assert!(beta.starts_with("Heading of beta Sentence number 1 "));
    assert!(!beta.contains("Second paragraph"));
    assert_eq!(shown("children", &[home], "C19 alpha"), "");
    assert_eq!(shown("children", &[home, rich], "C19 folder"), "");

    let posts = |content| shown("blog-posts", &[("content", content)], "C19 news two");
    assert_eq!(posts("titles"), "");
    assert_eq!(posts("excerpts"), "News in short.");
    assert_eq!(posts("entire"), "News in short. The second news.");
    assert!(shown("index", &[], "C19 alpha").starts_with("Before the excerpt of alpha."));
    // The text of a page that isn't here yet isn't an empty one.
    let c01 = copy.pages(HOST, "blog-posts", &[("spaces", "C01")]);
    assert!(c01.rows.iter().all(|it| it.preview.is_none()));
}

#[test]
fn a_post_that_lists_itself() {
    let mut copy = empty();
    copy.store
        .put_spaces(&[space(7, "AB", "Team", None)])
        .unwrap();
    let post = Content {
        kind: Kind::Blog,
        ..page(1, "Post", None)
    };
    copy.put(&[post]);
    let inside = with_body(
        node("panel", &[]),
        json!([paragraph("in a panel"), node("blog-posts", &[])]),
    );
    let column =
        |content| json!({"type": "layoutColumn", "attrs": {"width": 50}, "content": content});
    let layout = json!({"type": "layoutSection", "content": [column(json!([inside])),
        column(json!([node("blog-posts", &[]), paragraph("right")]))]});
    copy.write(
        1,
        in_doc(json!([paragraph("words"), node("blog-posts", &[]), layout])),
    );
    let pages = copy.pages(1, "blog-posts", &[]);
    let preview = pages.rows[0].preview.as_ref().unwrap();
    assert_eq!(said(preview), "words in a panel right");
    fn has_macro(blocks: &[Block]) -> bool {
        blocks.iter().any(|block| match block {
            Block::Macro(_) => true,
            Block::Layout { columns, .. } => columns.iter().any(|it| has_macro(&it.blocks)),
            _ => false,
        })
    }
    assert!(!has_macro(preview));
}

#[test]
fn content_tree() {
    let (copy, _) = recorded();
    let levels = |params: &[(&str, &str)]| {
        let pages = copy.pages(HOST, "pagetree", params);
        let row = |it: &Row| format!("{}{}", " ".repeat(it.level), it.title.replace("C19 ", ""));
        pages.rows.iter().map(row).collect::<Vec<_>>()
    };
    let host = ["host", " item 10", " item 2", " item 1", "  deep"];
    assert_eq!(levels(&[])[..5], host);
    assert_eq!(levels(&[("root", "@home")]), levels(&[]));
    // Also what the page is below, and the home page itself.
    assert_eq!(levels(&[("root", "@none")])[..2], ["macros Home", " host"]);
    assert_eq!(levels(&[("root", "@parent")]), levels(&[]));
    let own = ["item 10", "item 2", "item 1", " deep"];
    assert_eq!(levels(&[("root", "@self")]), own);
    assert_eq!(levels(&[("root", "C19 host")]), own);
    let natural = [("root", "@self"), ("sort", "natural")];
    assert_eq!(levels(&natural), ["item 1", " deep", "item 2", "item 10"]);
    let back = [natural[0], natural[1], ("reverse", "true")];
    assert_eq!(levels(&back), ["item 10", "item 2", "item 1", " deep"]);
    let bitwise = [("root", "@self"), ("sort", "bitwise")];
    assert_eq!(levels(&bitwise), ["item 1", " deep", "item 10", "item 2"]);
    assert_eq!(levels(&[("spaces", "C01")])[0], "C01 copy");

    let choices = [
        ("startDepth", "3"),
        ("searchBox", "true"),
        ("excerpt", "true"),
    ];
    let pages = copy.pages(HOST, "pagetree", &choices);
    let listing = Listing::Tree {
        open: 3,
        search: true,
        all: false,
    };
    assert_eq!(pages.listing, listing);
    let alpha = pages
        .rows
        .iter()
        .find(|it| it.title == "C19 alpha")
        .unwrap();
    assert!(said(alpha.preview.as_ref().unwrap()).starts_with("The excerpt"));
    for params in [("root", "Nothing"), ("spaces", "NOPE")] {
        assert!(matches!(
            copy.out(HOST, "pagetree", &[params]),
            Out::Problem(_)
        ));
    }
}

/// While a move is halfway, two pages can be each other's parent. And a tree can be very deep.
#[test]
fn loops_and_depth() {
    let mut copy = empty();
    copy.store
        .put_spaces(&[space(7, "AB", "Team", None)])
        .unwrap();
    copy.put(&[page(1, "one", Some(2)), page(2, "two", Some(1))]);
    let all = [("all", "true")];
    assert_eq!(names(&copy.pages(1, "children", &all)), ["two", "one"]);
    let deep: Vec<Content> = (10..5_010)
        .map(|id| page(id, "deep", (id > 10).then(|| id - 1)))
        .collect();
    copy.put(&deep);
    let pages = copy.pages(10, "children", &all);
    assert_eq!(pages.rows.last().unwrap().level, 4_998);
    // As blocks nothing is so deep that a thread runs out of stack.
    let plain = Out::Pages(pages).plain();
    assert_eq!(said(&plain).matches("deep").count(), 4_999);
}

#[test]
fn contents() {
    let (copy, recorded) = recorded();
    let nests = recorded
        .pages
        .iter()
        .find(|it| it.title == "C19 nests")
        .unwrap();
    let text = nests.doc.as_ref().unwrap();
    let blocks = adf::read(text);
    let find = |key: &str| {
        let mut all = blocks.iter().filter_map(|it| match it {
            Block::Macro(it) if it.key == key => Some(it),
            _ => None,
        });
        all.next().unwrap()
    };
    let contents = |it: &Macro| match work_out(it, &copy.around(nests.id)).unwrap() {
        Out::Contents(it) => it,
        _ => panic!(),
    };
    let named = |it: &Contents| -> Vec<(usize, String)> {
        it.headings
            .iter()
            .map(|it| (it.depth, it.name.clone()))
            .collect()
    };
    let pair = |depth: usize, name: &str| (depth, name.to_string());
    // Below the second "Above" is the one in the zone, so that has a number.
    let zone = contents(find("toc-zone"));
    assert_eq!(named(&zone), [pair(1, "In-zone"), pair(1, "Above.1")]);
    let (place, body) = zone.zone.as_ref().unwrap();
    assert_eq!((*place, said(body)), (Place::Top, "In zone Above".into()));
    let plain = Out::Contents(zone.clone()).plain();
    assert_eq!(said(&plain), "In zone Above In zone Above");

    // One in a macro is about the whole page, without what is in a zone.
    let inside = match &find("excerpt").bodies[0][1] {
        Block::Macro(it) => contents(it),
        _ => panic!(),
    };
    let all = [
        "Above",
        "In-excerpt",
        "In-info",
        "In-column",
        "In-a-panel",
        "Below",
    ];
    assert_eq!(named(&inside), all.map(|name| pair(1, name)));
}

#[test]
fn how_contents_look() {
    let (copy, _) = recorded();
    let contents = |params: &[(&str, &str)]| match copy.out(HOST, "toc", params) {
        Out::Contents(it) => it,
        _ => panic!("{params:?}"),
    };
    let own = contents(&[]);
    assert_eq!(
        (own.bullet, own.indent, own.printable),
        (Bullet::Disc, None, true)
    );
    assert!(own.flat.is_none() && own.zone.is_none());
    let other = contents(&[
        ("style", "upper-roman"),
        ("indent", "1em"),
        ("printable", "false"),
    ]);
    assert_eq!(
        (other.bullet, other.indent, other.printable),
        (Bullet::Roman, Some(16.), false)
    );
    let only = ("include", "F.*");
    for (separator, words) in [
        (
            "brackets",
            "[ First ] [ Four ] [ Favourite last ] [ First ]",
        ),
        ("braces", "{ First } { Four } { Favourite last } { First }"),
        ("parens", "( First ) ( Four ) ( Favourite last ) ( First )"),
        ("pipe", "First | Four | Favourite last | First"),
        ("***", "First***Four***Favourite last***First"),
    ] {
        let flat = contents(&[only, ("type", "flat"), ("separator", separator)]);
        assert_eq!(said(&Out::Contents(flat).plain()), words);
    }
    // A draft on the screen counts, not the text of the copy.
    let draft = in_doc(json!([heading(1, "New")]));
    let around = Around::new(HOST, Some(&draft), &copy.store, &copy.now, &copy.site);
    let Out::Contents(it) = work_out(&read(&node("toc", &[])), &around).unwrap() else {
        panic!()
    };
    assert_eq!((it.headings.len(), &*it.headings[0].name), (1, "New"));
    // Without a text there is nothing to say yet.
    assert!(matches!(copy.out(66419, "toc", &[]), Out::Problem(_)));
}

#[test]
fn formatting() {
    let copy = empty();
    let body = json!([paragraph("Inside")]);
    let one = |node: Value| match work_out(&read(&node), &copy.around(1)).unwrap() {
        Out::Doc(mut blocks) => {
            assert_eq!(blocks.len(), 1);
            blocks.remove(0)
        }
        _ => panic!(),
    };
    let boxed = |key, params: &[(&str, &str)]| {
        let Block::Panel { kind, blocks } = one(with_body(node(key, params), body.clone())) else {
            panic!("{key}")
        };
        (kind, said(&blocks))
    };
    assert_eq!(
        boxed("note", &[("title", "T")]),
        (PanelKind::Note, "T Inside".into())
    );
    let (kind, _) = boxed("tip", &[("icon", "false")]);
    assert!(matches!(
        kind,
        PanelKind::Custom {
            icon: None,
            colour: Some(_)
        }
    ));
    let (kind, words) = boxed("panel", &[("bgColor", "#72bc72"), ("title", "T")]);
    let colour = Some("#72bc72".to_string());
    assert_eq!(
        (kind, &*words),
        (PanelKind::Custom { icon: None, colour }, "T Inside")
    );

    let status = |params: &[(&str, &str)]| {
        let Block::Paragraph { text, .. } = one(node("status", params)) else {
            panic!()
        };
        let Inline::Status { text, colour } = &text[0] else {
            panic!()
        };
        format!("{text} {colour}")
    };
    assert_eq!(status(&[]), "GREY neutral");
    assert_eq!(
        status(&[("title", "On track"), ("colour", "Green")]),
        "ON TRACK green"
    );
    assert_eq!(status(&[("color", "Purple")]), "PURPLE purple");
    assert_eq!(
        status(&[("title", "ok"), ("mixedCase", "true")]),
        "ok neutral"
    );

    let code = |params: &[(&str, &str)]| {
        one(node(
            "code",
            &[&[("__bodyContent", "a = 1\n  b")], params].concat(),
        ))
    };
    let Block::Code { language, text, .. } = code(&[("language", "sql")]) else {
        panic!()
    };
    assert_eq!((language.as_deref(), &*text), (Some("sql"), "a = 1\n  b"));
    for (chosen, expected) in [("true", true), ("false", false)] {
        let found = code(&[("linenumbers", chosen)]);
        assert!(matches!(found, Block::Code { numbered, .. } if numbered == expected));
    }
    let Block::Expand { title, blocks, .. } = code(&[("collapse", "true"), ("title", "T")]) else {
        panic!()
    };
    assert_eq!((&*title, said(&blocks)), ("T", "a = 1\n  b".into()));
    let expand = with_body(node("expand", &[]), body.clone());
    assert!(
        matches!(one(expand), Block::Expand { title, .. } if title == "Click here to expand...")
    );

    let column = |width: &[(&str, &str)]| with_body(node("column", width), body.clone());
    let all = json!([column(&[("width", "30%")]), {"type": "paragraph"}, column(&[]),
        column(&[("width", "76px")]), paragraph("loose")]);
    let Block::Layout { columns, .. } = one(with_body(node("section", &[]), all)) else {
        panic!()
    };
    let widths: Vec<_> = columns.iter().map(|it| it.width.round()).collect();
    assert_eq!(widths, [30., 60., 10.]);
    assert_eq!(said(&columns[2].blocks), "Inside loose");
    let count = |params: &[(&str, &str)]| copy.out(1, "loremipsum", params).plain().len();
    assert_eq!(
        [count(&[]), count(&[("", "99")]), count(&[("", "x")])],
        [3, 30, 3]
    );
}

#[test]
fn spaces_and_times() {
    let mut mine = space(3, "~kim", "Kim", None);
    mine.personal = true;
    let all = [
        space(1, "C01", "One", None),
        space(2, "AB", "Two", None),
        mine,
    ];
    let found = |text: &str| {
        let found: BTreeSet<u64> = params::spaces(text, &all, Some(2)).into_iter().collect();
        found.into_iter().collect::<Vec<_>>()
    };
    for (text, ids) in [
        ("", &[1, 2, 3][..]),
        ("@self", &[2]),
        ("c01, ~KIM", &[1, 3]),
        ("@all -AB", &[1, 3]),
        ("-AB", &[1, 3]),
        ("*", &[1, 2, 3]),
        ("+AB,C01", &[2]),
        ("+AB +C01", &[]),
        ("@personal", &[3]),
        ("@global", &[1, 2]),
        ("@favourite", &[1]),
        // One that nobody has must not widen the list to everything.
        ("NOPE", &[]),
    ] {
        assert_eq!(found(text), ids, "{text}");
    }
    let now: DateTime<Utc> = "2026-12-27T12:00:00Z".parse().unwrap();
    for (text, minutes) in [
        ("5", Some(5)),
        ("2h 35m", Some(155)),
        ("30M 3D", Some(3 * 1440 + 30)),
        ("1w", Some(7 * 1440)),
        ("bad", None),
        ("3y", None),
        ("99999999999w", None),
        ("4294967295w 4294967295w", None),
    ] {
        let at = params::since(text, now);
        let ago = at.map(|at| (now - at).num_minutes());
        assert_eq!(ago.filter(|_| minutes.is_some()), minutes, "{text}");
    }
}

#[test]
fn search_boxes() {
    let (copy, _) = recorded();
    let search = |key, params: &[(&str, &str)]| match copy.out(HOST, key, params) {
        Out::Search(it) => it,
        _ => panic!("{key} {params:?}"),
    };
    let it = search("livesearch", &[]);
    assert_eq!(
        (&*it.placeholder, it.large, &it.space),
        ("Search", false, &None)
    );
    assert_eq!((it.kind, it.shows), (None, Shows::Space));
    let it = search(
        "livesearch",
        &[
            ("spaceKey", "@self"),
            ("labels", "a,b"),
            ("size", "large"),
            ("type", "page"),
            ("additional", "page excerpt"),
        ],
    );
    assert_eq!(it.space, Some((C19, "C19 macros".into())));
    assert_eq!(
        (it.labels, it.large),
        (vec!["a".to_string(), "b".into()], true)
    );
    assert_eq!(
        (it.kind.as_deref(), it.shows),
        (Some("page"), Shows::Excerpt)
    );
    assert_eq!(
        search("pagetreesearch", &[]).under,
        Some((HOST, "C19 host".into()))
    );
    let under = search("pagetreesearch", &[("root", "C19 beta")]).under;
    assert_eq!(under.unwrap().1, "C19 beta");
    let gone = copy.out(HOST, "livesearch", &[("spaceKey", "NOPE")]);
    assert!(matches!(gone, Out::Problem(_)));
}

#[test]
fn searches_the_copy() {
    let (mut copy, _) = recorded();
    let mut all = [
        labelled(page(9001, "Quokka of prices", Some(HOST)), &["vat"]),
        page(9002, "Quokka elsewhere", None),
        page(9003, "Quokka post", None),
    ];
    all.iter_mut().for_each(|it| it.space = C19);
    all[2].kind = Kind::Blog;
    copy.put(&all);
    copy.write(9001, in_doc(json!([paragraph("How we round")])));
    let find = |params: &[(&str, &str)], key, typed| {
        let Out::Search(it) = copy.out(HOST, key, params) else {
            panic!("{key}");
        };
        let found = search(&Within::Box(&it), typed, &copy.around(HOST)).unwrap();
        (titles(&found), found)
    };
    // Half of a word, wherever it is.
    let (all, _) = find(&[], "livesearch", "quok");
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(
        find(&[("labels", "vat")], "livesearch", "quok").0,
        ["Quokka of prices"]
    );
    assert_eq!(
        find(&[("type", "blogpost")], "livesearch", "quok").0,
        ["Quokka post"]
    );
    assert_eq!(find(&[], "pagetreesearch", "quok").0, ["Quokka of prices"]);
    let (_, found) = find(&[("additional", "page excerpt")], "livesearch", "prices");
    assert!(said(&found.plain()).contains("How we round"));
    let (_, refused) = find(&[("type", "comment")], "livesearch", "quok");
    assert!(matches!(refused, Out::Problem(_)));
    assert!(find(&[], "livesearch", "\"*(").0.is_empty());
    let some = HashSet::from([9002]);
    let found = search(&Within::These(&some), "quokka", &copy.around(HOST)).unwrap();
    assert_eq!(titles(&found), ["Quokka elsewhere"]);
}

#[test]
fn more_updates() {
    let macro_of = |key, params: &[(&str, &str)]| read(&node(key, params));
    let most = |it: &Macro| it.params.get("max").map(String::from);
    let old = macro_of("recently-updated", &[("maxResults", "150")]);
    let more = with_more(&old).unwrap();
    assert_eq!(most(&more).as_deref(), Some("200"));
    assert!(with_more(&more).is_none());
    assert_eq!(
        most(&with_more(&macro_of("content-by-user", &[])).unwrap()).as_deref(),
        Some("30")
    );
    assert!(with_more(&macro_of("contentbylabel", &[])).is_none());
    // Only C01 is starred.
    let (copy, _) = recorded();
    let dashboard = macro_of("recently-updated-dashboard", &[]);
    let starred = of_starred_spaces(&dashboard).unwrap();
    let all = work_out(&dashboard, &copy.around(HOST)).unwrap();
    let starred = work_out(&starred, &copy.around(HOST)).unwrap();
    let of_c19 = |out: &Out| titles(out).iter().any(|it| it.contains("C19"));
    assert!(of_c19(&all));
    assert!(!titles(&starred).is_empty() && !of_c19(&starred));
}

#[test]
fn how_updates_look() {
    let (copy, _) = recorded();
    let pages = copy.pages(HOST, "recently-updated", &[("max", "5")]);
    assert_eq!(pages.title.as_deref(), Some("Recent updates"));
    assert!(pages.more);
    let rows: Vec<_> = pages
        .rows
        .iter()
        .map(|it| {
            (
                &*it.title,
                it.happened.unwrap().words(),
                it.by.as_ref().map(Person::words),
            )
        })
        .collect();
    let kim = Some("Kim Sample");
    assert_eq!(
        rows,
        [
            ("C19 nests", "created", kim),
            ("C19 host", "updated", kim),
            ("c19-notes.txt", "attached", None),
            ("C19 gamma", "updated", kim),
            ("C19 beta", "commented on", kim),
        ]
    );
    assert_eq!(pages.rows[2].entry, Entry::File("att100804".into()));
    let sidebar = copy.pages(
        HOST,
        "recently-updated",
        &[("theme", "sidebar"), ("hideHeading", "true")],
    );
    assert_eq!((sidebar.title, sidebar.listing), (None, Listing::Narrow));
    // Labels that nothing has don't count for the dashboard.
    let with = |labels| copy.pages(HOST, "recently-updated-dashboard", &[("labels", labels)]);
    assert_eq!(names(&with("c19-c")), ["C19 gamma"]);
    assert!(with("nothing").rows.len() > 10);
}

struct Asking {
    wiki: FakeWiki,
    copy: Copy,
    page: u64,
    other: u64,
    converter: Converter,
}

/// A page on the fake site, and in the copy, next to one that a result can name.
fn asking() -> Asking {
    let wiki = FakeWiki::start();
    let on = wiki.space("AB", "Team");
    let id = wiki.page(on, "Here", doc(&["words"]));
    let other = wiki.page(on, "Secret plan", doc(&["words"]));
    let mut copy = empty();
    copy.store
        .put_spaces(&[space(7, "AB", "Team", None)])
        .unwrap();
    copy.put(&[page(id, "Here", None), page(other, "Secret plan", None)]);
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam".into(),
    };
    let converter = Converter::new(WikiAsk::new(wiki.client(), &account));
    Asking {
        wiki,
        copy,
        page: id,
        other,
        converter,
    }
}

impl Asking {
    fn convert(&mut self, node: &Value) -> Result<Kept, NoResult> {
        let text = in_doc(json!([paragraph("Private words"), node]));
        let (at, store) = (self.copy.now.at, &mut self.copy.store);
        self.converter
            .convert(&read(node), self.page, &text, store, at)
    }

    fn kept(&self, node: &Value) -> Option<Kept> {
        let text = in_doc(json!([paragraph("Private words"), node]));
        kept(
            &read(node),
            self.page,
            &text,
            &self.copy.store,
            self.copy.now.at,
        )
        .unwrap()
    }
}

#[test]
fn confluence_works_it_out() {
    let mut it = asking();
    it.wiki.converts(
        "global-reports",
        "<style>x</style><h2>Rapport</h2><p>Zie <a href=\"/wiki/spaces/AB/pages/1\">&Eacute;lan</a>\
         <a href='https://example.com/x'>there</a></p><script>x</script>",
    );
    let node = node("global-reports", &[("width", "50%")]);
    assert!(it.kept(&node).is_none());
    let done = it.convert(&node).unwrap();
    assert!(done.is_fresh);
    assert_eq!(said(&done.blocks), "Rapport Zie Élanthere");
    let Block::Paragraph { text, .. } = &done.blocks[1] else {
        panic!()
    };
    let links: Vec<_> = text
        .iter()
        .filter_map(|it| match it {
            Inline::Text { marks, .. } => marks.link.clone(),
            _ => None,
        })
        .collect();
    let site = it.wiki.client().address("");
    assert_eq!(
        links,
        [
            format!("{site}/wiki/spaces/AB/pages/1"),
            "https://example.com/x".into()
        ]
    );
    // Nothing of the page around it went along.
    assert!(
        !it.wiki
            .requests()
            .iter()
            .any(|line| line.contains("Private"))
    );
    let kept = it.kept(&node).unwrap();
    assert_eq!((kept.is_fresh, kept.at), (true, it.copy.now.at));
    assert_eq!(kept.blocks, done.blocks);
    // Another choice is another macro.
    assert!(
        it.kept(&self::node("global-reports", &[("width", "60%")]))
            .is_none()
    );
}

#[test]
fn sends_only_the_macro() {
    let text = in_doc(
        json!([paragraph("Private words"), {"type": "panel", "content": [
        paragraph("Also private"), with_body(node("align", &[("align", "center")]),
            json!([paragraph("Body")]))]}]),
    );
    let mut it = asking();
    let one = with_body(
        node("align", &[("align", "center")]),
        json!([paragraph("Body")]),
    );
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let store = seen.clone();
    it.wiki
        .on_convert(move |doc| store.lock().unwrap().push(doc.clone()));
    let (at, copy) = (it.copy.now.at, &mut it.copy.store);
    it.converter
        .convert(&read(&one), it.page, &text, copy, at)
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), [in_doc(json!([one]))]);
}

#[test]
fn how_long_a_result_is_new() {
    let mut it = asking();
    let node = node("global-reports", &[]);
    it.convert(&node).unwrap();
    it.copy.now.at += TimeDelta::minutes(59);
    assert!(it.kept(&node).unwrap().is_fresh);
    it.copy.now.at += TimeDelta::minutes(1);
    assert!(!it.kept(&node).unwrap().is_fresh);
    it.convert(&node).unwrap();
    assert!(it.kept(&node).unwrap().is_fresh);
    // A new version of the page: the old result shows until there is a new one.
    let mut changed = it.copy.store.content(it.page).unwrap().unwrap();
    let version = changed.version.as_mut().unwrap();
    (version.number, version.at) = (2, version.at + TimeDelta::seconds(5));
    it.copy.put(&[changed]);
    assert!(!it.kept(&node).unwrap().is_fresh);
}

#[test]
fn kept_result_names_a_lost_page() {
    let mut it = asking();
    it.wiki.converts("global-reports", "<p>Secret plan</p>");
    let node = node("global-reports", &[]);
    it.convert(&node).unwrap();
    let rows = |it: &Asking| -> i64 {
        let sql = "SELECT count(*) FROM macro_result";
        it.copy
            .store
            .db
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(rows(&it), 1);
    it.copy.store.remove(&[it.other]).unwrap();
    assert_eq!(rows(&it), 0);
    assert!(it.kept(&node).is_none());
    // The same for a whole space.
    it.convert(&node).unwrap();
    it.copy.store.remove_spaces(&[99]).unwrap();
    assert_eq!(rows(&it), 0);
}

/// Confluence answers after this person lost the page, with what it was asked before.
#[test]
fn a_late_answer_names_a_lost_page() {
    let mut it = asking();
    it.wiki.converts("global-reports", "<p>Secret plan</p>");
    let node = node("global-reports", &[]);
    it.convert(&node).unwrap();
    let (path, key, other) = (it.copy.path.clone(), it.copy.key.clone(), it.other);
    it.wiki
        .before(1, "GET /wiki/rest/api/contentbody", move |_| {
            Store::open(&path, &key).unwrap().remove(&[other]).unwrap();
        });
    assert!(matches!(it.convert(&node), Err(NoResult::Changed)));
    assert!(it.kept(&node).is_none());
}

#[test]
fn a_macro_of_an_app_that_is_gone() {
    let mut it = asking();
    let node = node("old-app-chart", &[]);
    // Recorded on the test site.
    let picture = r#"<img class="wysiwyg-unknown-macro" src="https://example.atlassian.net/x" />"#;
    it.wiki.converts("old-app-chart", picture);
    assert!(it.convert(&node).unwrap().is_unknown);
    assert!(it.kept(&node).unwrap().is_unknown);
    it.wiki.converts("old-app-chart", "<p>Here again</p>");
    assert!(!it.convert(&node).unwrap().is_unknown);
}

#[test]
fn no_answer_keeps_the_old_one() {
    let mut it = asking();
    let node = node("global-reports", &[]);
    it.convert(&node).unwrap();
    it.wiki.trouble_at("contentbody", Trouble::LoseBefore);
    let failed = it.convert(&node);
    assert!(matches!(failed, Err(NoResult::Asked(Asked::Offline))));
    assert!(it.kept(&node).is_some());
    it.wiki.sign_out();
    let failed = it.convert(&node);
    assert!(matches!(failed, Err(NoResult::Asked(Asked::SignIn))));
    assert!(it.kept(&node).is_some());
    it.wiki.sign_in();
    // Halfway, while Confluence works on it.
    it.wiki
        .trouble_at("contentbody/convert/async/", Trouble::SlowDown(3));
    let failed = it.convert(&node);
    assert!(matches!(
        failed,
        Err(NoResult::Asked(Asked::SlowDown { .. }))
    ));
    assert!(it.kept(&node).is_some());
}

#[test]
fn a_page_that_confluence_does_not_have() {
    let mut it = asking();
    it.page = crate::edits::new_id();
    let node = node("global-reports", &[]);
    assert!(matches!(it.convert(&node), Err(NoResult::NotPublished)));
    assert!(it.wiki.requests().is_empty());
}

/// A copy for one of several that ask at once. Each waits after its first look in it, so all of them
/// looked before one can ask Confluence.
struct Together<'a> {
    store: Store,
    /// How many still have to look, until this one did.
    to_look: Option<&'a (Mutex<usize>, Condvar)>,
}

impl Reach for Together<'_> {
    fn with<T>(
        &mut self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError>,
    ) -> Result<T, NoResult> {
        let result = act(&mut self.store);
        if let Some((count, changed)) = self.to_look.take() {
            let mut count = count.lock().unwrap();
            *count -= 1;
            changed.notify_all();
            // Only to end a test that would never end.
            let long = Duration::from_secs(5 * 60);
            let waited = changed.wait_timeout_while(count, long, |count| *count > 0);
            assert!(!waited.unwrap().1.timed_out(), "not everyone looked first");
        }
        Ok(result?)
    }
}

impl Asking {
    /// Converts all of these at the same time.
    fn at_once(&self, nodes: &[Value]) {
        let to_look = (Mutex::new(nodes.len()), Condvar::new());
        let open = |_| Together {
            store: Store::open(&self.copy.path, &self.copy.key).unwrap(),
            to_look: Some(&to_look),
        };
        let copies: Vec<Together> = nodes.iter().map(open).collect();
        let (converter, page, at) = (&self.converter, self.page, self.copy.now.at);
        std::thread::scope(|scope| {
            for (node, mut copy) in nodes.iter().zip(copies) {
                scope.spawn(move || {
                    let (it, text) = (read(node), in_doc(json!([node])));
                    converter.convert(&it, page, &text, &mut copy, at).unwrap();
                });
            }
        });
    }

    fn posts(&self) -> usize {
        let all = self.wiki.requests();
        all.iter().filter(|it| it.starts_with("POST")).count()
    }
}

/// Two of the same macro at once get each other's choices from Confluence.
// ponytail: on a busy computer this can miss a second one that comes after the first is done, some
// 300 ms later. It never fails without a reason.
#[test]
fn one_of_a_kind_at_a_time() {
    let it = asking();
    let report = |width| node("global-reports", &[("width", width)]);
    it.at_once(&["10%", "20%", "30%"].map(report));
    assert_eq!((it.posts(), it.wiki.most_converts()), (3, 1));
}

/// Also not when one of them is in the body of another macro.
#[test]
fn one_of_a_kind_in_a_body() {
    let it = asking();
    let report = |width| node("global-reports", &[("width", width)]);
    let excerpt = with_body(node("excerpt", &[]), json!([paragraph("x"), report("20%")]));
    let align = with_body(node("align", &[]), json!([excerpt]));
    it.at_once(&[align, report("10%")]);
    assert_eq!((it.posts(), it.wiki.most_converts()), (2, 1));
}

#[test]
fn four_at_once() {
    let it = asking();
    // With fewer at once nothing gets done, and it ends with `TooLong`.
    it.wiki.converts_after(4);
    let nodes: Vec<Value> = (0..6).map(|at| node(&format!("macro-{at}"), &[])).collect();
    it.at_once(&nodes);
    assert_eq!((it.posts(), it.wiki.most_converts()), (6, 4));
}

/// Who waited for the same macro gets its answer. Who asks later gets a new one.
#[test]
fn the_same_twice() {
    let mut it = asking();
    let node = node("global-reports", &[]);
    it.at_once(&[node.clone(), node.clone(), node.clone()]);
    assert_eq!(it.posts(), 1);
    it.convert(&node).unwrap();
    assert_eq!(it.posts(), 2);
}

/// A result that can't be read is as good as none, and a new one takes its place.
#[test]
fn a_damaged_result() {
    let mut it = asking();
    let node = node("global-reports", &[]);
    it.convert(&node).unwrap();
    let sql = "UPDATE macro_result SET doc = x'00'";
    it.copy.store.db.execute(sql, []).unwrap();
    assert!(it.kept(&node).is_none());
    it.convert(&node).unwrap();
    assert!(it.kept(&node).is_some());
}

/// What comes in is kept, however deep it is.
#[test]
fn a_very_deep_result() {
    let mut it = asking();
    let html = format!("{}deep{}", "<ul><li>".repeat(45), "</li></ul>".repeat(45));
    it.wiki.converts("global-reports", &html);
    let node = node("global-reports", &[]);
    for _ in 0..2 {
        it.convert(&node).unwrap();
        assert!(said(&it.kept(&node).unwrap().blocks).contains("deep"));
    }
}

#[test]
fn confluence_takes_too_long() {
    let mut it = asking();
    let node = node("global-reports", &[]);
    it.convert(&node).unwrap();
    let hurried = it.converter.clone().with_patience(Duration::ZERO);
    let calm = std::mem::replace(&mut it.converter, hurried);
    assert!(matches!(it.convert(&node), Err(NoResult::TooLong)));
    assert!(it.kept(&node).is_some());
    it.converter = calm;
    it.convert(&node).unwrap();
}

#[test]
fn why_a_list_is_empty_or_short() {
    let (mut copy, _) = recorded();
    let gaps = |copy: &Copy, key, params: &[(&str, &str)]| copy.pages(HOST, key, params).gaps;
    // Confluence shows a file with the label too.
    let label = ("labels", "c19-b");
    for key in ["recently-updated", "recently-updated-dashboard"] {
        assert!(
            gaps(&copy, key, &[label]).unwrap().starts_with("Files"),
            "{key}"
        );
        assert_eq!(gaps(&copy, key, &[label, ("types", "page")]), None, "{key}");
        assert_eq!(gaps(&copy, key, &[]), None, "{key}");
    }
    // Then it shows everything, with files.
    let nobody = ("labels", "nothing");
    let all = copy.pages(HOST, "recently-updated-dashboard", &[nobody]);
    assert!(names(&all).contains(&"c19-notes.txt"));
    assert!(
        all.gaps
            .unwrap()
            .starts_with("Jirst doesn't know the labels")
    );

    let empty = |key, params: &[(&str, &str)]| {
        let pages = copy.pages(HOST, key, params);
        assert!(pages.rows.is_empty(), "{key} {params:?}");
        pages.empty
    };
    let gone = [("query", "alpha"), ("spacekey", "NOPE")];
    assert!(empty("search", &gone).starts_with("No space fits"));
    let filter = [("cql", "type = page and title = \"none\"")];
    assert_eq!(
        empty("contentbylabel", &filter),
        "Nothing fits this filter."
    );
    let other = [("page", "C19 beta")];
    assert_eq!(
        empty("children", &other),
        "There are no pages below that one."
    );
    let nowhere = ("spaces", "NOPE");
    for key in ["blog-posts", "recently-updated"] {
        assert!(empty(key, &[nowhere]).starts_with("No space fits"), "{key}");
    }
    assert!(empty("contentbylabel", &[nowhere, label]).starts_with("No space fits"));
    for query in [
        "alpha -beta",
        "+alpha",
        "!alpha",
        "alpha && beta",
        "alpha||beta",
    ] {
        let out = copy.out(HOST, "search", &[("query", query)]);
        assert!(matches!(out, Out::Ask), "{query}");
    }

    let more: Vec<Content> = (1_000_000..1_000_501)
        .map(|id| Content {
            space: C19,
            ..page(id, "More", None)
        })
        .collect();
    copy.put(&more);
    let texts: Vec<_> = more
        .iter()
        .map(|it| {
            let text = Text {
                title: it.title.clone(),
                doc: doc(&["words"]),
                version: it.version,
            };
            (it.id, text)
        })
        .collect();
    copy.store.put_texts(&texts).unwrap();
    let index = copy.pages(HOST, "index", &[]);
    assert!(index.rows[499].preview.is_some() && index.rows[500].preview.is_none());
    assert!(index.gaps.unwrap().starts_with("Only the first 500"));
    copy.store.drop_setting("sync.lists_done").unwrap();
    let both = copy.pages(HOST, "index", &[]).gaps.unwrap();
    assert!(both.contains("still copying") && both.contains("first 500"));
    copy.store.set_copied().unwrap();
    let stars = [("space", "@favorite"), label];
    assert!(
        gaps(&copy, "contentbylabel", &stars)
            .unwrap()
            .starts_with("Files")
    );
    let late = Space {
        starred: None,
        ..space(9, "LATE", "Late", None)
    };
    copy.store.put_spaces(&[late]).unwrap();
    assert!(
        gaps(&copy, "contentbylabel", &stars)
            .unwrap()
            .contains("still copying")
    );
}

/// Run it in a release build: `scripts/cargo.sh test --release -p jirst-core --lib -- macros::tests::speed
/// --ignored --nocapture`.
#[test]
#[ignore = "measures time"]
fn speed() {
    let mut copy = empty();
    copy.store
        .put_spaces(&[space(7, "AB", "Team", Some(1))])
        .unwrap();
    let all: Vec<Content> = (1..=20_000)
        .map(|id| {
            let parent = (id > 1).then(|| id / 20 + 1).filter(|it| *it < id);
            let label = format!("label-{}", id % 500);
            labelled(
                page(id, &format!("Page {id} about rounding"), parent),
                &[&label, "vat"],
            )
        })
        .collect();
    copy.put(&all);
    let long = "Words about marble and rounding. ".repeat(100);
    let texts: Vec<(u64, Text)> = all
        .iter()
        .map(|it| {
            let text = Text {
                title: it.title.clone(),
                doc: doc(&[
                    &long,
                    if it.id % 100 == 0 {
                        "quartz"
                    } else {
                        "granite"
                    },
                ]),
                version: it.version,
            };
            (it.id, text)
        })
        .collect();
    copy.store.put_texts(&texts).unwrap();
    let macros: [(&str, &[(&str, &str)]); 10] = [
        ("children", &[("all", "true"), ("excerptType", "simple")]),
        (
            "contentbylabel",
            &[("cql", "label = \"label-7\" and type = page")],
        ),
        (
            "contentbylabel",
            &[("cql", "label = \"label-9\""), ("sort", "title")],
        ),
        ("recently-updated", &[]),
        ("content-report-table", &[("labels", "label-8")]),
        ("blog-posts", &[]),
        ("pagetree", &[("root", "@self")]),
        ("search", &[("query", "quartz")]),
        ("favpages", &[]),
        ("content-by-user", &[("author", ME)]),
    ];
    for _ in 0..5 {
        let store = Store::read_only(&copy.path, &copy.key).unwrap();
        let start = Instant::now();
        let around = Around::new(100, None, &store, &copy.now, &copy.site);
        let mut parts = Vec::new();
        for (key, params) in macros.iter().cycle().take(20) {
            let from = Instant::now();
            let out = work_out(&read(&node(key, params)), &around).unwrap();
            assert!(!matches!(out, Out::Ask | Out::Problem(_)), "{key}");
            parts.push(format!("{key} {:?}", from.elapsed()));
        }
        println!("{:?} {parts:?}", start.elapsed());
    }
}

#[test]
fn database_in_a_page() {
    use crate::wiki::{Content, databases::link_in};

    let mut copy = empty();
    let site = copy.site.clone();
    let card = |entry, view| {
        let url = format!("{site}/wiki/spaces/HR/database/9");
        let url = link_in(&url.parse().unwrap(), entry, view);
        database_of(url.as_str(), &site).unwrap()
    };
    assert!(database_of("https://elsewhere.nl/wiki/spaces/HR/database/9", &site).is_none());
    assert!(database_of(&format!("{site}/wiki/spaces/HR/pages/9"), &site).is_none());

    let inside = |copy: &Copy, it: &Macro| -> Option<std::sync::Arc<Inside>> {
        let around = Around::new(HOST, None, &copy.store, &copy.now, &copy.site);
        match work_out(it, &around).unwrap() {
            Out::Own { value, .. } => value.downcast().ok(),
            Out::Ask => None,
            _ => panic!("something else"),
        }
    };
    // Someone who can't see it only gets the link.
    assert!(inside(&copy, &card(None, None)).is_none());

    let content = Content {
        id: 9,
        kind: Kind::Database,
        space: 7,
        parent: None,
        position: None,
        title: "Quotes".into(),
        status: Life::Current,
        version: None,
        live: false,
        made: None,
        made_by: None,
        owner: None,
        changed_by: None,
        extras: None,
        limits: None,
        contributed: None,
        operations: None,
    };
    copy.store.put_content(&[content]).unwrap();
    let part = |copy: &Copy, it: &Macro| match &inside(copy, it).unwrap().part {
        DatabasePart::NotAsked => "not asked".to_string(),
        DatabasePart::NeverOpened => "never opened".into(),
        DatabasePart::NoEntry => "no entry".into(),
        DatabasePart::Rows { shown, count, .. } => {
            let ids = shown.entries.iter().map(|it| &*it.id);
            format!("{} of {count}", ids.collect::<Vec<_>>().join(" "))
        }
    };
    assert_eq!(part(&copy, &card(None, None)), "not asked");
    let now = copy.now.at;
    copy.store
        .put_database(9, None, None, Vec::new(), now)
        .unwrap();
    assert_eq!(part(&copy, &card(None, None)), "never opened");

    let fields = vec![json!({"id": "f", "name": "Customer", "type": "text"})];
    let entry = |at: usize| {
        let cell = json!({"type": "text", "plain": format!("Customer {at}"), "rich": null});
        json!({"id": format!("e{at}"), "values": {"f": cell}})
    };
    let views = vec![json!({"id": "v1", "name": "Open quotes", "type": "table"})];
    let entries = Some((0..12).map(entry).collect());
    copy.store
        .put_database(9, Some(fields), entries, views, now)
        .unwrap();
    assert_eq!(
        part(&copy, &card(None, None)),
        "e0 e1 e2 e3 e4 e5 e6 e7 e8 e9 of 12"
    );
    assert_eq!(part(&copy, &card(Some("e11"), None)), "e11 of 1");
    assert_eq!(part(&copy, &card(Some("gone"), None)), "no entry");
    let of_view = inside(&copy, &card(None, Some("v1"))).unwrap();
    assert_eq!(of_view.view.as_deref(), Some("Open quotes"));
}

mod elsewhere;
mod files;
mod reports;
