//! Reports about action items and decisions, and synced blocks with their source on another page.
//! "Measured" is what `export_view` made of them on the test site on 2026-12-28, in the space C56.

use std::sync::Arc;

use super::{elsewhere::macros_in, *};
use crate::wiki::{Of, Task};

const ALEX: &str = "70121:alex";

fn task(id: u64, page: u64, words: &str, due: Option<&str>) -> Task {
    Task {
        id,
        page,
        local: format!("t{id}"),
        doc: in_doc(json!([paragraph(words)])),
        done: false,
        assigned: Some(ME.into()),
        due: due.map(|it| format!("{it}T00:00:00Z").parse().unwrap()),
        by: Some(ME.into()),
        at: "2026-12-20T12:00:00Z".parse::<DateTime<Utc>>().unwrap()
            + TimeDelta::minutes(id as i64),
        done_by: None,
        done_at: None,
    }
}

/// Pages 11 and 12 in the space C56, and 21 in HR.
fn site() -> Copy {
    let mut copy = empty();
    let spaces = [
        space(7, "C56", "C56 reports", Some(1)),
        space(8, "HR", "People", None),
    ];
    copy.store.put_spaces(&spaces).unwrap();
    copy.store
        .put_people(&[(ALEX.into(), "Alex".into())])
        .unwrap();
    copy.put(&[page(1, "Home", None)]);
    copy.add(10, "Host", &[], json!([paragraph("Host")]));
    copy.add(11, "Beta", &["c56-x"], json!([paragraph("Beta")]));
    copy.add(12, "Alpha", &[], json!([paragraph("Alpha")]));
    copy.put(&[Content {
        space: 8,
        ..page(21, "Holidays", None)
    }]);
    copy
}

fn answers(all: Vec<(Of, Vec<Task>)>) -> TaskNews {
    TaskNews {
        answers: all.into_iter().map(|it| (it.0, Arc::new(it.1))).collect(),
        ..TaskNews::default()
    }
}

/// The report on page 10.
fn tasks(copy: &Copy, params: &[(&str, &str)], news: &TaskNews) -> TaskTable {
    let around = copy.around(10);
    let report = task_report(&read(&node("tasks-report-macro", params)), &around);
    match report.unwrap().expect("it is a task report") {
        Ok(report) => report.table(news, &around).unwrap(),
        Err(Out::Problem(why)) => panic!("{why}"),
        Err(_) => panic!("only Confluence can say it"),
    }
}

/// The ids, from top to bottom.
fn ids(table: &TaskTable) -> Vec<u64> {
    let rows = table.table.rows.iter();
    let ids = rows.map(|it| match &it.cells[0] {
        Cell::Task { row, .. } => row.task.id,
        _ => panic!("the first column has the task"),
    });
    ids.collect()
}

fn of(copy: &Copy, params: &[(&str, &str)], all: Vec<Task>) -> Vec<u64> {
    let params = [&[("spaces", "C56")], params].concat();
    ids(&tasks(copy, &params, &answers(vec![(Of::Space(7), all)])))
}

#[test]
fn report_over_two_spaces() {
    let copy = site();
    let params = [("spaces", "currentSpace(), HR,NOPE"), ("pages", "11, 12")];
    let first = tasks(&copy, &params, &TaskNews::default());
    assert_eq!(
        first.of,
        [Of::Space(7), Of::Space(8), Of::Page(11), Of::Page(12)]
    );
    let one = task(1, 11, "one", Some("2026-12-30"));
    let news = answers(vec![
        (Of::Space(7), vec![one.clone(), task(2, 12, "two", None)]),
        (Of::Space(8), vec![task(3, 21, "three", Some("2026-12-29"))]),
        // The same one again.
        (Of::Page(11), vec![one]),
        (Of::Page(12), vec![]),
    ]);
    assert_eq!(ids(&tasks(&copy, &params, &news)), [3, 1, 2]);
}

/// Until Confluence answers there are those of this person, of what the report is about.
#[test]
fn before_the_answer() {
    let mut copy = site();
    let mine = [task(1, 11, "here", None), task(2, 21, "elsewhere", None)];
    copy.store.replace_tasks(&mine).unwrap();
    let news = TaskNews::default();
    assert_eq!(ids(&tasks(&copy, &[("spaces", "C56")], &news)), [1]);
    assert_eq!(ids(&tasks(&copy, &[("spaces", "C56,HR")], &news)), [2, 1]);
    assert_eq!(ids(&tasks(&copy, &[("pages", "21")], &news)), [2]);
}

/// Measured.
#[test]
fn choices_of_a_task_report() {
    let copy = site();
    let all = || {
        let done = Task {
            done: true,
            ..task(5, 11, "done", None)
        };
        let of_alex = Task {
            assigned: Some(ALEX.into()),
            by: Some(ALEX.into()),
            ..task(3, 12, "of Alex", Some("2026-12-31"))
        };
        vec![
            task(1, 11, "late", Some("2026-12-24")),
            task(2, 12, "whenever", None),
            of_alex,
            Task {
                assigned: None,
                ..task(4, 11, "of nobody", None)
            },
            done,
        ]
    };
    let sees = |params: &[(&str, &str)]| of(&copy, params, all());
    // Those without a day last, and the newest first.
    assert_eq!(sees(&[]), [1, 3, 4, 2]);
    assert_eq!(sees(&[("reverseSort", "true")]), [3, 1, 4, 2]);
    assert_eq!(sees(&[("status", "complete")]), [5]);
    assert_eq!(sees(&[("status", "all")]), [1, 3, 4, 2]);
    assert_eq!(sees(&[("assignees", ALEX)]), [3]);
    assert_eq!(sees(&[("creators", ME)]), [1, 4, 2]);
    assert_eq!(sees(&[("labels", "c56-x,other")]), [1, 4]);
    assert_eq!(sees(&[("sortBy", "assignee")]), [3, 2, 1, 4]);
    assert_eq!(sees(&[("sortBy", "page title")]), [3, 2, 4, 1]);
    assert_eq!(sees(&[("createddateFrom", "20-12-2026")]).len(), 4);
    assert_eq!(sees(&[("createddateFrom", "21-12-2026")]), [0; 0]);
    let shown = [("spaces", "C56"), ("columns", "labels,nonsense,location")];
    let shown = tasks(&copy, &shown, &TaskNews::default()).table.columns;
    assert_eq!(shown, ["Labels", "Task appears on"]);
}

#[test]
fn what_a_task_report_cannot_say() {
    let copy = site();
    let around = copy.around(10);
    let instead = |params: &[(&str, &str)]| {
        let report = task_report(&read(&node("tasks-report-macro", params)), &around);
        report.unwrap().unwrap().err()
    };
    // All of the site is too much, but not that of one person.
    assert!(matches!(instead(&[]), Some(Out::Ask)));
    assert!(instead(&[("assignees", ME)]).is_none());
    let wrong = instead(&[("spaces", "C56"), ("createddateFrom", "2026-12-20")]);
    assert!(matches!(wrong, Some(Out::Problem(_))));
    let other = task_report(&read(&node("children", &[])), &around);
    assert!(other.unwrap().is_none());
}

/// A tick from this report keeps its row, and what Confluence said before that doesn't undo it.
#[test]
fn ticked_here() {
    let mut copy = site();
    let all = vec![task(1, 11, "one", None), task(2, 11, "two", None)];
    let mut news = answers(vec![(Of::Space(7), all)]);
    let params = [("spaces", "C56")];
    let ticked = copy.store.tick_task(11, "t1", true, copy.now.at);
    assert!(ticked.unwrap().is_ok());
    // Someone else's report leaves it out, and this one keeps it.
    assert_eq!(ids(&tasks(&copy, &params, &news)), [2]);
    news.kept.insert(1);
    let is_done = |table: &TaskTable| {
        let mut rows = table.table.rows.iter();
        rows.any(|it| matches!(&it.cells[0], Cell::Task { row, .. } if row.task.id == 1 && row.task.done))
    };
    let table = tasks(&copy, &params, &news);
    assert_eq!(ids(&table), [2, 1]);
    assert!(is_done(&table));
    assert!(!news.settle(table.waits, copy.now.at));

    // It arrives.
    let sent = copy.store.edits().unwrap()[0].id;
    copy.store.drop_edit(sent).unwrap().unwrap();
    let table = tasks(&copy, &params, &news);
    assert!(is_done(&table));
    assert!(news.settle(table.waits, copy.now.at));
    assert!(is_done(&tasks(&copy, &params, &news)));
}

/// One that Confluence refuses is as it was.
#[test]
fn refused_tick() {
    let copy = site();
    let key = (11, "t1".to_string());
    let mut news = answers(vec![(Of::Space(7), vec![task(1, 11, "one", None)])]);
    news.waited.insert(key.clone(), true);
    assert!(!news.settle([(key, None)].into(), copy.now.at));
    assert_eq!(ids(&tasks(&copy, &[("spaces", "C56")], &news)), [1]);
}

fn decided(all: &[(&str, &str)]) -> Value {
    let items = all.iter().map(|(words, state)| {
        json!({"type": "decisionItem", "attrs": {"localId": "d", "state": state},
            "content": if words.is_empty() { json!([]) } else { paragraph(words)["content"].clone() }})
    });
    json!({"type": "decisionList", "attrs": {"localId": "l"},
        "content": items.collect::<Vec<_>>()})
}

/// Measured: by title, undecided too, an empty one not, and the limit counts pages.
#[test]
fn decisions_as_confluence_does() {
    let mut copy = site();
    copy.write(
        11,
        in_doc(json!([decided(&[
            ("Blue", "DECIDED"),
            ("", "DECIDED"),
            ("Or red", "UNDECIDED")
        ])])),
    );
    copy.write(12, in_doc(json!([decided(&[("Ship it", "DECIDED")])])));
    copy.write(21, in_doc(json!([decided(&[("More days", "DECIDED")])])));
    copy.add(13, "Empty", &[], json!([decided(&[("", "DECIDED")])]));
    // The space of the page itself.
    let out = copy.out(10, "decisionreport", &[]);
    assert_eq!(titles(&out), ["Alpha", "Beta"]);
    let Out::Table(table) = out else { panic!() };
    let Cell::Value { blocks, .. } = &table.rows[1].cells[1] else {
        panic!("a decision is a text");
    };
    let mut all = String::new();
    adf::each_part(blocks, &mut |part| {
        if let adf::Part::Text(_, text) = part {
            all += &adf::words(text);
            all.push(';');
        }
    });
    assert!(all.contains("Blue") && all.contains("Or red"), "{all}");
    let hr = copy.out(10, "decisionreport", &[("cql", "space = HR")]);
    assert_eq!(titles(&hr), ["Holidays"]);
    let one = copy.out(10, "decisionreport", &[("max", "1")]);
    assert_eq!(titles(&one), ["Alpha"]);
    // It goes along with the text.
    copy.write(11, in_doc(json!([paragraph("Nothing decided")])));
    assert_eq!(titles(&copy.out(10, "decisionreport", &[])), ["Alpha"]);
}

fn source(id: &str, inside: Value) -> Value {
    json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": id, "localId": "s"},
        "content": inside})
}

#[test]
fn source_of_a_synced_block() {
    let mut copy = site();
    copy.add(
        30,
        "Terms",
        &[],
        json!([source("abc", json!([paragraph("Thirty days")]))]),
    );
    let around = copy.around(10);
    for id in ["abc", "confluence-page/30/abc"] {
        let found = synced_source(id, &copy.store, &copy.site, Some(&around));
        let found = found.unwrap().expect("it is on page 30");
        assert_eq!((found.page, &*found.title), (30, "Terms"));
        assert_eq!(said(&found.blocks), "Thirty days");
        assert!(found.may_edit && found.address.contains("/pages/30"));
    }
    let none = synced_source("other", &copy.store, &copy.site, Some(&around));
    assert!(none.unwrap().is_none());
    // A copied page has the same source, and a copy says which of the two it is about.
    copy.add(
        50,
        "Newer",
        &[],
        json!([source("abc", json!([paragraph("Sixty days")]))]),
    );
    let titles = |copy: &Copy| {
        ["abc", "confluence-page/30/abc", "confluence-page/50/abc"].map(|id| {
            let found = synced_source(id, &copy.store, &copy.site, None).unwrap();
            found.map(|it| it.title)
        })
    };
    let [terms, newer] = ["Terms", "Newer"].map(|it| Some(it.to_string()));
    assert_eq!(titles(&copy), [terms.clone(), terms.clone(), newer.clone()]);
    copy.put(&[Content {
        status: Life::Archived,
        ..page(30, "Terms", None)
    }]);
    assert_eq!(titles(&copy), [newer.clone(), terms.clone(), newer]);
    copy.store.remove(&[50]).unwrap();
    assert_eq!(titles(&copy), [terms.clone(), terms, None]);
    // Someone who may only look at the page can't change it there.
    copy.put(&[Content {
        operations: Some(vec!["read".into()]),
        ..page(30, "Terms", None)
    }]);
    let found = synced_source("abc", &copy.store, &copy.site, None).unwrap();
    assert!(!found.unwrap().may_edit);
    // And nothing stays of a page that is lost.
    copy.store.remove(&[30]).unwrap();
    let found = synced_source("abc", &copy.store, &copy.site, None).unwrap();
    assert!(found.is_none());
}

/// A source that includes the page with its copy ends, because no macro is left in it.
#[test]
fn source_that_includes_its_copy() {
    let mut copy = site();
    let host = json!([{"type": "syncBlock", "attrs": {"resourceId": "abc"}}]);
    copy.write(10, in_doc(host));
    let inside = json!([paragraph("Before"), node("include", &[("", "Host")])]);
    copy.add(30, "Terms", &[], json!([source("abc", inside)]));
    let around = copy.around(10);
    let found = synced_source("abc", &copy.store, &copy.site, Some(&around)).unwrap();
    let blocks = found.unwrap().blocks;
    assert!(said(&blocks[..1]).contains("Before"));
    assert_eq!(macros_in(&blocks), 0);
}

/// Confluence's own form reads them from there.
#[test]
fn places_of_a_new_task_report() {
    let about = forms::about("tasks-report-macro").unwrap();
    let places = |chosen: &[(&str, &str)]| {
        let attrs = forms::attrs(about, chosen);
        attrs["parameters"]["macroParams"]["spaceAndPage"]["value"].clone()
    };
    assert_eq!(places(&[]), "space:currentSpace()");
    assert_eq!(
        places(&[("spaces", "HR"), ("pages", "1,2")]),
        "space:HR,page:1,page:2"
    );
}
