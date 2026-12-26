use chrono_tz::Europe::Amsterdam;

use super::*;
use crate::{
    model::WorkItem,
    rows::{
        rows,
        tests::{
            BLOCKS, END, EPIC, FEATURE, RELATES, SPRINT, START, STORY, SUBTASK, Site, and,
            best_of_ten, item, link, parent, status,
        },
    },
    spans::{spans, sprint_days},
};

const ALL: [From; 4] = [From::Own, From::Sprint, From::Version, From::Children];

fn day(text: &str) -> NaiveDate {
    format!("2027-{text}").parse().unwrap()
}

/// Its start and due date, such as `02-01` in 2027. Empty for none.
fn dates(start: &str, end: &str) -> Value {
    let date = |text: &str| match text {
        "" => Value::Null,
        text => json!(day(text)),
    };
    json!({START: date(start), END: date(end)})
}

fn in_sprints(ids: &[u64]) -> Value {
    let all = ids.iter().map(|id| json!({"id": id, "name": "Old name"}));
    json!({SPRINT: all.collect::<Vec<_>>()})
}

fn links(all: Vec<Value>) -> Value {
    json!({"issuelinks": all})
}

fn rules(from: &[From]) -> DateRules {
    DateRules {
        start: START.into(),
        end: END.into(),
        parents: from.to_vec(),
        others: from.to_vec(),
    }
}

fn ids(site: &Site) -> Vec<u64> {
    let mut ids: Vec<u64> = site.index.iter().map(|it| it.id).collect();
    ids.sort();
    ids
}

fn all_spans(site: &Site, from: &[From]) -> HashMap<u64, Span> {
    spans(
        &ids(site),
        &rules(from),
        &site.index,
        &site.names,
        Amsterdam,
    )
}

fn now() -> DateTime<Utc> {
    "2027-01-10T12:00:00Z".parse().unwrap()
}

fn work_of(site: &Site, view: &TimelineView, business: bool) -> Work {
    work(&ids(site), view, business, &site.index, &site.names, now())
}

fn flat() -> TimelineView {
    let mut view = TimelineView::default();
    view.rows.nested = false;
    view
}

#[test]
fn which_work() {
    let site = Site::new(vec![
        item(1, EPIC, json!({})),
        item(2, STORY, parent(1)),
        item(3, SUBTASK, parent(2)),
        item(4, STORY, json!({})),
        item(5, SUBTASK, parent(4)),
        item(6, FEATURE, json!({})),
        // Its parent isn't on this board.
        item(7, STORY, parent(99)),
    ]);
    let nested = work_of(&site, &TimelineView::default(), false);
    assert_eq!(nested.items, [1, 2, 7]);
    assert_eq!((nested.parentless.len(), nested.no_parents), (1, false));
    let all = work_of(&site, &flat(), false);
    assert_eq!(all.items, [1, 2, 3, 4, 5, 6, 7]);
    assert!(all.parentless.is_empty());
    assert_eq!(work_of(&site, &TimelineView::default(), true), all);
    // In the order of the board, each once, and without what isn't copied.
    let view = TimelineView::default();
    let found = work(
        &[7, 77, 1, 7],
        &view,
        false,
        &site.index,
        &site.names,
        now(),
    );
    assert_eq!(found.items, [7, 1]);
}

#[test]
fn levels_above_epics() {
    let site = Site::new(vec![
        item(1, FEATURE, json!({})),
        item(2, EPIC, parent(1)),
        item(3, STORY, parent(2)),
        item(4, EPIC, json!({})),
    ]);
    let view = TimelineView {
        top_level: Some(2),
        ..TimelineView::default()
    };
    let found = work_of(&site, &view, false);
    assert_eq!((found.items, found.parentless.len()), (vec![1, 2], 1));
}

#[test]
fn finished_parents() {
    let done = |on: &str| {
        let at = format!("{on}T10:00:00.000+0100");
        and(status(2), json!({"statuscategorychangedate": at}))
    };
    let site = Site::new(vec![
        item(1, EPIC, done("2026-12-20")),
        item(2, STORY, parent(1)),
        item(3, EPIC, done("2026-11-20")),
        item(4, STORY, parent(3)),
        item(
            5,
            EPIC,
            json!({"statuscategorychangedate": "2020-01-01T10:00:00.000+0100"}),
        ),
        item(6, STORY, and(parent(5), done("2020-01-01"))),
        // Nobody knows when.
        item(7, EPIC, status(2)),
        item(8, SUBTASK, parent(6)),
        // In a business space this isn't a parent.
        item(9, STORY, done("2020-01-01")),
    ]);
    let show = |done_parents, business| {
        let view = TimelineView {
            done_parents,
            ..TimelineView::default()
        };
        work_of(&site, &view, business).items
    };
    assert_eq!(show(DoneParents::Always, false), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(show(DoneParents::Months(1), false), [1, 2, 5, 6, 7]);
    assert_eq!(show(DoneParents::Months(3), false), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(show(DoneParents::Never, false), [5, 6]);
    assert_eq!(show(DoneParents::Never, true), [5, 6, 8, 9]);
    // There are no parents in a flat list.
    let view = TimelineView {
        done_parents: DoneParents::Never,
        ..flat()
    };
    assert_eq!(work_of(&site, &view, false).items.len(), 9);
}

#[test]
fn finished_parent_with_levels_below() {
    let site = Site::new(vec![
        item(1, STORY, status(2)),
        item(2, SUBTASK, parent(1)),
        item(3, EPIC, status(2)),
        item(4, STORY, parent(3)),
        item(5, SUBTASK, parent(4)),
    ]);
    let view = TimelineView {
        done_parents: DoneParents::Never,
        ..TimelineView::default()
    };
    assert_eq!(work_of(&site, &view, true).items, [0; 0]);
}

#[test]
fn no_epics_on_this_board() {
    let no_parents = |items: Vec<WorkItem>| {
        let site = Site::new(items);
        work_of(&site, &TimelineView::default(), false).no_parents
    };
    let story = || item(2, STORY, parent(99));
    assert!(no_parents(vec![story(), item(3, STORY, json!({}))]));
    assert!(!no_parents(vec![story(), item(1, EPIC, json!({}))]));
    assert!(!no_parents(vec![item(3, STORY, json!({}))]));
    let site = Site::new(vec![story()]);
    assert!(!work_of(&site, &flat(), false).no_parents);
    assert!(!work_of(&site, &TimelineView::default(), true).no_parents);
}

#[test]
fn late() {
    let span = |start: &str, end: &str| {
        let own = |text: &str| (!text.is_empty()).then(|| (day(text), From::Own));
        Span {
            start: own(start),
            end: own(end),
            ..Span::default()
        }
    };
    let first = span("01-04", "01-08");
    assert!(is_late(&first, &span("01-08", "01-12")));
    assert!(!is_late(&first, &span("01-09", "01-12")));
    assert!(!is_late(&first, &span("", "01-05")));
    assert!(!is_late(&span("01-04", ""), &span("01-01", "01-12")));

    // They block each other.
    let site = Site::new(vec![
        item(
            1,
            STORY,
            and(
                dates("01-04", "01-08"),
                links(vec![
                    link("a", BLOCKS, true, 2),
                    link("b", BLOCKS, false, 2),
                ]),
            ),
        ),
        item(
            2,
            STORY,
            and(
                dates("01-04", "01-08"),
                links(vec![
                    link("a", BLOCKS, false, 1),
                    link("b", BLOCKS, true, 1),
                ]),
            ),
        ),
    ]);
    let found = found(&site, &[BLOCKS], false);
    let ends: Vec<_> = found.inside.iter().map(|it| (it.from, it.to)).collect();
    assert_eq!(ends, [(1, 2), (2, 1)]);
    assert!(found.inside.iter().all(|it| it.late));
}

fn found(site: &Site, kinds: &[&str], same_sprint: bool) -> Dependencies {
    let spans = all_spans(site, &ALL);
    let kinds: Vec<String> = kinds.iter().map(|it| it.to_string()).collect();
    dependencies(
        &ids(site),
        &kinds,
        &spans,
        same_sprint,
        &site.index,
        &site.names,
    )
}

#[test]
fn each_link_once() {
    let site = Site::new(vec![
        item(
            1,
            STORY,
            and(
                dates("01-04", "01-08"),
                links(vec![
                    link("a", BLOCKS, true, 2),
                    link("b", BLOCKS, false, 3),
                    link("c", BLOCKS, true, 99),
                    link("d", RELATES, true, 2),
                ]),
            ),
        ),
        item(
            2,
            STORY,
            and(
                dates("01-05", "01-08"),
                links(vec![
                    link("a", BLOCKS, false, 1),
                    link("d", RELATES, false, 1),
                ]),
            ),
        ),
        item(3, STORY, dates("01-01", "01-05")),
    ]);
    let kinds = TimelineView::default().kinds(&site.names);
    assert_eq!(kinds, [BLOCKS]);
    let spans = all_spans(&site, &ALL);
    let some = [1, 2];
    assert_eq!(linked(&some, &kinds, &site.index), [3, 99]);
    let show = |all: &[Dependency]| -> Vec<String> {
        let line = |it: &Dependency| {
            let late = if it.late { " late" } else { "" };
            let arrow = if it.arrow { '>' } else { '-' };
            format!("{}: {} {arrow} {}{late}", it.link, it.from, it.to)
        };
        all.iter().map(line).collect()
    };
    let found = dependencies(&some, &kinds, &spans, false, &site.index, &site.names);
    assert_eq!(show(&found.inside), ["a: 1 > 2 late"]);
    assert_eq!(show(&found.outside), ["b: 3 > 1 late", "c: 1 > 99"]);

    let view = TimelineView {
        link_types: Some(vec![RELATES.into()]),
        ..TimelineView::default()
    };
    let kinds = view.kinds(&site.names);
    let found = dependencies(&some, &kinds, &spans, false, &site.index, &site.names);
    assert_eq!(show(&found.inside), ["d: 1 - 2"]);
    assert_eq!(found.outside, []);
}

#[test]
fn same_sprint() {
    let late = |a: u64, b: u64, same_sprint: bool| {
        let blocks = links(vec![link("a", BLOCKS, true, 2)]);
        let site = Site::new(vec![
            item(1, STORY, and(in_sprints(&[a]), blocks)),
            item(2, STORY, in_sprints(&[b])),
        ]);
        found(&site, &[BLOCKS], same_sprint).inside[0].late
    };
    assert!(late(6, 6, false));
    assert!(!late(6, 6, true));
    // The first ends at the moment at which the second starts.
    assert!(!late(6, 7, false));
    assert!(!late(6, 7, true));
    assert!(late(7, 6, true));
}

/// One side can still have the temporary id of a pending edit, which Jira doesn't know.
#[test]
fn the_id_of_jira_wins() {
    let ids = |first: &str, second: &str| {
        let site = Site::new(vec![
            item(1, STORY, links(vec![link(first, BLOCKS, true, 2)])),
            item(2, STORY, links(vec![link(second, BLOCKS, false, 1)])),
        ]);
        let found = found(&site, &[BLOCKS], false).inside;
        found
            .iter()
            .map(|it| it.link.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("edit-7", "123"), ["123"]);
    assert_eq!(ids("123", "edit-7"), ["123"]);
    assert_eq!(ids("edit-7", "edit-7"), ["edit-7"]);
}

/// The two work items without a sprint aren't in the same one.
#[test]
fn no_sprint_is_not_the_same_sprint() {
    let blocks = links(vec![link("a", BLOCKS, true, 2)]);
    let site = Site::new(vec![
        item(1, STORY, and(dates("01-04", "01-08"), blocks)),
        item(2, STORY, dates("01-04", "01-08")),
    ]);
    assert!(found(&site, &[BLOCKS], true).inside[0].late);
}

/// A site, how its dates are found, and what its timeline follows.
struct Dragging {
    site: Site,
    from: Vec<From>,
    by: By,
}

fn dragging(from: &[From], items: Vec<WorkItem>) -> Dragging {
    Dragging {
        site: Site::new(items),
        from: from.to_vec(),
        by: By::Dates,
    }
}

impl Dragging {
    fn act(&self, act: impl Fn(&DragFrom) -> Vec<Step>) -> Vec<String> {
        let sprints = self.site.names.sprints().into_iter().map(|(it, _)| it);
        let sprints = sprint_days(&sprints.collect::<Vec<Sprint>>(), Amsterdam);
        act(&DragFrom {
            spans: &all_spans(&self.site, &self.from),
            rules: &rules(&self.from),
            index: &self.site.index,
            names: &self.site.names,
            sprints: &sprints,
            by: self.by,
        })
        .iter()
        .map(show)
        .collect()
    }

    fn drag(&self, item: u64, grip: Grip, days: i64) -> Vec<String> {
        self.act(|from| drag(item, grip, days, from))
    }

    fn place(&self, item: u64, on: &str, zoom: Zoom) -> Vec<String> {
        self.act(|from| place(item, day(on), zoom, from))
    }
}

/// Such as `1 start: 02-01 to 02-03`.
fn show(step: &Step) -> String {
    let Change::Field {
        field, from, to, ..
    } = &step.change
    else {
        panic!("another change: {:?}", step.change);
    };
    let field = match &**field {
        START => "start",
        END => "end",
        SPRINT => "sprint",
        other => other,
    };
    let text = |value: &Value| match value {
        Value::Null => "-".to_string(),
        Value::String(text) => text.trim_start_matches("2027-").into(),
        sprint => format!("{} {}", sprint["id"], sprint["state"].as_str().unwrap()),
    };
    format!("{} {field}: {} to {}", step.item, text(from), text(to))
}

#[test]
fn drag_a_bar() {
    use Grip::*;
    let version = json!({"fixVersions": [{"id": "70", "name": "70"}]});
    let it = dragging(
        &ALL,
        vec![
            item(1, STORY, dates("02-01", "02-05")),
            item(2, STORY, dates("02-01", "")),
            item(3, STORY, dates("", "02-05")),
            item(4, STORY, json!({})),
            // From 4 to 16 January.
            item(5, STORY, in_sprints(&[6])),
            // From 1 to 20 March, and its own due date.
            item(6, STORY, and(version, dates("", "03-10"))),
        ],
    );
    let both = ["1 start: 02-01 to 02-04", "1 end: 02-05 to 02-08"];
    assert_eq!(it.drag(1, Whole, 3), both);
    assert_eq!(it.drag(1, Start, -2), ["1 start: 02-01 to 01-30"]);
    assert_eq!(it.drag(1, End, 1), ["1 end: 02-05 to 02-06"]);
    assert_eq!(it.drag(2, Whole, 1), ["2 start: 02-01 to 02-02"]);
    assert_eq!(it.drag(3, Whole, 1), ["3 end: 02-05 to 02-06"]);
    let both = ["5 start: - to 01-05", "5 end: - to 01-17"];
    assert_eq!(it.drag(5, Whole, 1), both);
    assert_eq!(it.drag(5, End, 1), ["5 end: - to 01-17"]);
    let both = ["6 start: - to 03-02", "6 end: 03-10 to 03-11"];
    assert_eq!(it.drag(6, Whole, 1), both);
    // An edge that isn't there is pulled out of the other one.
    assert_eq!(it.drag(3, Start, -2), ["3 start: - to 02-03"]);
    // One edge stops at the other.
    assert_eq!(it.drag(1, Start, 9), ["1 start: 02-01 to 02-05"]);
    assert_eq!(it.drag(1, End, -9), ["1 end: 02-05 to 02-01"]);

    let nothing: [&str; 0] = [];
    for id in [1, 4, 5, 99] {
        for grip in [Whole, Start, End] {
            assert_eq!(it.drag(id, grip, 0), nothing);
        }
    }
    assert_eq!(it.drag(4, Whole, 5), nothing);
    assert_eq!(it.drag(1, Whole, i64::MAX), nothing);
}

/// Sync brings in another date while someone holds the bar.
#[test]
fn drop_after_a_change() {
    let old = Site::new(vec![item(1, STORY, dates("02-01", "02-05"))]);
    let new = Site::new(vec![item(1, STORY, dates("02-03", "02-06"))]);
    let from = DragFrom {
        spans: &all_spans(&old, &ALL),
        rules: &rules(&ALL),
        index: &new.index,
        names: &new.names,
        sprints: &HashMap::new(),
        by: By::Dates,
    };
    let steps = drag(1, Grip::Whole, 1, &from);
    let steps: Vec<_> = steps.iter().map(show).collect();
    // The due date is there already.
    assert_eq!(steps, ["1 start: 02-03 to 02-02"]);
}

#[test]
fn a_field_with_a_time() {
    let it = dragging(
        &ALL,
        vec![item(
            1,
            STORY,
            // Ten in the morning in Amsterdam, the day before the clock changes.
            json!({START: "2027-03-27T09:00:00.000+0000"}),
        )],
    );
    let expected = ["1 start: 03-27T09:00:00.000+0000 to 03-28T08:00:00.000+0000"];
    assert_eq!(it.drag(1, Grip::Whole, 1), expected);
}

#[test]
fn drag_a_parent() {
    let children = |parent_dates: Value| {
        vec![
            item(1, EPIC, parent_dates),
            item(2, STORY, and(parent(1), dates("02-01", "02-05"))),
            item(3, SUBTASK, and(parent(2), dates("", "02-04"))),
            item(4, STORY, and(parent(1), in_sprints(&[6]))),
            // Between them is one without dates.
            item(5, STORY, parent(1)),
            item(6, SUBTASK, and(parent(5), dates("02-02", ""))),
        ]
    };
    let below = [
        "2 start: 02-01 to 02-02",
        "2 end: 02-05 to 02-06",
        "3 end: 02-04 to 02-05",
        "6 start: 02-02 to 02-03",
    ];
    let it = dragging(&ALL, children(json!({})));
    let mut steps = it.drag(1, Grip::Whole, 1);
    steps.sort_by_key(|it| it.split(' ').next().map(String::from));
    assert_eq!(steps, below);

    let it = dragging(&ALL, children(dates("01-20", "")));
    let mut steps = it.drag(1, Grip::Whole, 1);
    assert_eq!(steps.remove(0), "1 start: 01-20 to 01-21");
    steps.sort_by_key(|it| it.split(' ').next().map(String::from));
    assert_eq!(steps, below);
}

/// Moving only the date of its own would turn its bar around.
#[test]
fn child_partly_by_sprint() {
    let half = and(in_sprints(&[6]), dates("01-05", ""));
    let it = dragging(
        &ALL,
        vec![
            item(1, EPIC, dates("01-04", "")),
            item(2, STORY, and(parent(1), half)),
        ],
    );
    let only_epic = ["1 start: 01-04 to 01-18"];
    assert_eq!(it.drag(1, Grip::Whole, 14), only_epic);
}

/// Such as one that the filter of the board leaves out.
#[test]
fn child_that_isnt_on_the_timeline() {
    let site = Site::new(vec![
        item(1, EPIC, dates("02-01", "")),
        item(2, STORY, and(parent(1), dates("02-01", ""))),
    ]);
    let rules = rules(&ALL);
    let from = DragFrom {
        spans: &spans(&[1], &rules, &site.index, &site.names, Amsterdam),
        rules: &rules,
        index: &site.index,
        names: &site.names,
        sprints: &HashMap::new(),
        by: By::Dates,
    };
    let steps = drag(1, Grip::Whole, 1, &from);
    let steps: Vec<_> = steps.iter().map(show).collect();
    assert_eq!(steps, ["1 start: 02-01 to 02-02"]);
}

#[test]
fn stretch_a_parent() {
    let it = dragging(
        &ALL,
        vec![
            item(1, EPIC, json!({})),
            item(2, STORY, and(parent(1), dates("02-01", "02-05"))),
        ],
    );
    assert_eq!(it.drag(1, Grip::Start, -1), ["1 start: - to 01-31"]);
    assert_eq!(it.drag(1, Grip::End, 2), ["1 end: - to 02-07"]);
}

#[test]
fn drag_to_a_sprint() {
    let mut it = dragging(
        &[From::Sprint, From::Own, From::Children],
        vec![
            item(1, EPIC, dates("01-05", "01-20")),
            // Sprint 5 is closed. 6 is from 4 to 16 January, and 7 from 17 to 31.
            item(2, STORY, and(parent(1), in_sprints(&[5, 6]))),
            item(3, SUBTASK, and(parent(2), dates("01-05", "01-06"))),
            item(4, STORY, dates("01-05", "01-06")),
            item(5, STORY, in_sprints(&[5])),
        ],
    );
    it.by = By::Sprints;
    let nothing: [&str; 0] = [];
    let to_next = ["2 sprint: 6 active to 7 future"];
    assert_eq!(it.drag(2, Grip::Whole, 13), to_next);
    assert_eq!(it.drag(2, Grip::Whole, 20), to_next);
    // Still in its own, after every sprint, and in a closed one.
    assert_eq!(it.drag(2, Grip::Whole, 12), nothing);
    assert_eq!(it.drag(2, Grip::Whole, 60), nothing);
    assert_eq!(it.drag(2, Grip::Whole, -10), nothing);
    // Its dates are those of the sprint, so there is nothing to stretch.
    assert_eq!(it.drag(2, Grip::End, 13), nothing);
    // It is always in the sprint of its parent.
    assert_eq!(it.drag(3, Grip::Whole, 20), nothing);
    assert_eq!(it.drag(4, Grip::Whole, 1), ["4 sprint: - to 6 active"]);
    // A closed sprint isn't where it is now. This bar starts on 1 December.
    assert_eq!(it.drag(5, Grip::Whole, 47), ["5 sprint: - to 7 future"]);
    // An epic goes by its dates. What is in a sprint stays, with everything below it.
    let both = ["1 start: 01-05 to 01-06", "1 end: 01-20 to 01-21"];
    assert_eq!(it.drag(1, Grip::Whole, 1), both);
}

#[test]
fn choose_a_sprint_or_no_dates() {
    let site = Site::new(vec![
        item(1, STORY, and(dates("01-20", "01-22"), in_sprints(&[5, 6]))),
        item(2, STORY, dates("", "01-22")),
    ]);
    let from = DragFrom {
        spans: &HashMap::new(),
        rules: &rules(&ALL),
        index: &site.index,
        names: &site.names,
        sprints: &HashMap::new(),
        by: By::Dates,
    };
    let to = |step: Option<Step>| match step?.change {
        Change::Field { from, to, .. } => Some((from["id"].as_u64(), to["id"].as_u64())),
        _ => None,
    };
    assert_eq!(to(into_sprint(1, Some(7), &from)), Some((Some(6), Some(7))));
    assert_eq!(to(into_sprint(1, None, &from)), Some((Some(6), None)));
    assert_eq!(to(into_sprint(2, Some(7), &from)), Some((None, Some(7))));
    // There already, closed, and in none.
    assert!(into_sprint(1, Some(6), &from).is_none());
    assert!(into_sprint(1, Some(5), &from).is_none());
    assert!(into_sprint(2, None, &from).is_none());

    let cleared = |item, start, end| {
        let steps = clear(item, start, end, &from).into_iter();
        let fields = steps.map(|step| match step.change {
            Change::Field { field, to, .. } if to.is_null() => field,
            _ => "other".into(),
        });
        fields.collect::<Vec<_>>()
    };
    assert_eq!(cleared(1, true, true), [START, END]);
    assert_eq!(cleared(1, true, false), [START]);
    assert_eq!(cleared(2, true, true), [END]);
}

#[test]
fn sprints_that_overlap() {
    let site = Site::new(vec![
        item(1, STORY, dates("01-20", "")),
        item(2, STORY, in_sprints(&[7])),
    ]);
    let sprints = HashMap::from([
        (7, (day("01-10"), day("01-31"))),
        (6, (day("01-04"), day("01-25"))),
    ]);
    let from = [From::Sprint, From::Own];
    let from = DragFrom {
        spans: &all_spans(&site, &from),
        rules: &rules(&from),
        index: &site.index,
        names: &site.names,
        sprints: &sprints,
        by: By::Sprints,
    };
    let steps = |id, days| -> Vec<String> {
        let steps = drag(id, Grip::Whole, days, &from);
        steps.iter().map(show).collect()
    };
    assert_eq!(steps(1, 1), ["1 sprint: - to 6 active"]);
    // Sprint 7 is the only one of this board on that day.
    assert_eq!(steps(1, 8), ["1 sprint: - to 7 future"]);
    // It is in one of the two already.
    assert_eq!(steps(2, 1), [""; 0]);

    // One by one, for the keyboard.
    let next = |id, later, from: &DragFrom| next_sprint(id, later, from).map(|it| show(&it.1));
    assert_eq!(
        next(2, false, &from).unwrap(),
        "2 sprint: 7 future to 6 active"
    );
    assert_eq!(next(2, true, &from), None);
    assert_eq!(next(1, true, &from).unwrap(), "1 sprint: - to 6 active");
    assert_eq!(next(1, false, &from).unwrap(), "1 sprint: - to 7 future");
    // Its sprint is of another board, or has no dates.
    let only = HashMap::from([(6, sprints[&6])]);
    let from = DragFrom {
        sprints: &only,
        ..from
    };
    assert_eq!(next(2, true, &from), None);
    assert_eq!(next(2, false, &from), None);
}

#[test]
fn click_an_empty_line() {
    let mut it = dragging(
        &ALL,
        vec![
            item(1, STORY, json!({})),
            item(2, EPIC, json!({})),
            item(3, SUBTASK, parent(1)),
        ],
    );
    let end = |zoom| {
        let steps = it.place(1, "01-20", zoom);
        assert_eq!(steps[0], "1 start: - to 01-20");
        steps[1].clone()
    };
    assert_eq!(end(Zoom::Weeks), "1 end: - to 01-26");
    assert_eq!(end(Zoom::Months), "1 end: - to 02-02");
    assert_eq!(end(Zoom::Quarters), "1 end: - to 02-18");
    assert_eq!(end(Zoom::Years), "1 end: - to 04-19");
    let range = |last| end(Zoom::Range(day("01-01"), day(last)));
    assert_eq!(range("01-05"), "1 end: - to 01-26");
    assert_eq!(range("05-20"), "1 end: - to 02-02");

    it.by = By::Sprints;
    assert_eq!(
        it.place(1, "01-20", Zoom::Weeks),
        ["1 sprint: - to 7 future"]
    );
    assert_eq!(it.place(1, "06-20", Zoom::Weeks), [""; 0]);
    assert_eq!(it.place(3, "01-20", Zoom::Weeks), [""; 0]);
    assert_eq!(it.place(2, "01-20", Zoom::Weeks).len(), 2);
}

#[test]
fn site_without_a_start_date() {
    let site = Site::new(vec![item(1, STORY, dates("", "02-05"))]);
    let rules = DateRules {
        start: String::new(),
        ..rules(&[From::Own])
    };
    let spans = spans(&[1], &rules, &site.index, &site.names, Amsterdam);
    let from = DragFrom {
        spans: &spans,
        rules: &rules,
        index: &site.index,
        names: &site.names,
        sprints: &HashMap::new(),
        by: By::Dates,
    };
    let show_all = |steps: Vec<Step>| steps.iter().map(show).collect::<Vec<_>>();
    assert_eq!(show_all(drag(1, Grip::Start, -1, &from)), [""; 0]);
    // The mark comes where someone clicked.
    let steps = place(1, day("02-08"), Zoom::Weeks, &from);
    assert_eq!(show_all(steps), ["1 end: 02-05 to 02-08"]);
}

#[test]
fn which_one_blocks() {
    let site = Site::new(vec![
        item(1, STORY, dates("02-01", "02-05")),
        item(2, STORY, dates("02-01", "02-03")),
        item(3, STORY, dates("", "02-05")),
        item(4, STORY, json!({})),
    ]);
    let spans = all_spans(&site, &ALL);
    let kind = json!({"id": BLOCKS, "name": "Blocks"});
    let ends = |from, to| {
        let step = connect(from, to, &spans, &kind, &site.index);
        let Change::Link {
            outward: true,
            other,
            ..
        } = step.change
        else {
            panic!("another change");
        };
        assert_eq!(other.shown["key"], format!("AB-{}", other.id));
        assert_eq!(
            other.shown["fields"]["summary"],
            format!("Work item {}", other.id)
        );
        (step.item, other.id)
    };
    assert_eq!(ends(1, 2), (2, 1));
    assert_eq!(ends(2, 1), (2, 1));
    assert_eq!(ends(1, 3), (1, 3));
    assert_eq!(ends(3, 1), (3, 1));
    assert_eq!(ends(4, 1), (4, 1));
    assert_eq!(ends(1, 4), (1, 4));
}

#[test]
fn parents_in_a_circle() {
    let it = dragging(
        &ALL,
        vec![
            item(1, EPIC, and(parent(2), and(status(2), dates("02-01", "")))),
            item(2, EPIC, and(parent(1), dates("02-03", ""))),
        ],
    );
    let view = TimelineView {
        done_parents: DoneParents::Never,
        ..TimelineView::default()
    };
    for business in [true, false] {
        assert_eq!(work_of(&it.site, &view, business).items, [1, 2]);
    }
    let both = ["1 start: 02-01 to 02-02", "2 start: 02-03 to 02-04"];
    assert_eq!(it.drag(1, Grip::Whole, 1), both);
}

#[test]
fn a_view_of_another_version() {
    let view: TimelineView = serde_json::from_str("{}").unwrap();
    assert!(view == TimelineView::default());
    let view = TimelineView {
        zoom: Zoom::Range(day("01-01"), day("02-01")),
        colour: BarColour::Field(
            "priority".into(),
            BTreeMap::from([("1".into(), CardColour::Red)]),
        ),
        done_parents: DoneParents::Months(3),
        ..view
    };
    let json = serde_json::to_string(&view).unwrap();
    assert!(serde_json::from_str::<TimelineView>(&json).unwrap() == view);
}

#[test]
#[ignore = "run in release"]
fn ten_thousand_in_time() {
    let site = Site::large();
    let ids = ids(&site);
    let rules = rules(&ALL);
    let nested = TimelineView {
        done_parents: DoneParents::Never,
        ..TimelineView::default()
    };
    let measure = |view: &TimelineView, at_least: usize| {
        let took = best_of_ten(|| {
            let work = work(&ids, view, false, &site.index, &site.names, now());
            assert!(work.items.len() >= at_least);
            let kinds = view.kinds(&site.names);
            let mut dated = work.items.clone();
            dated.extend(linked(&work.items, &kinds, &site.index));
            let spans = spans(&dated, &rules, &site.index, &site.names, Amsterdam);
            let found = dependencies(&work.items, &kinds, &spans, false, &site.index, &site.names);
            assert!(found.inside.len() > 100);
            let rows = rows(
                &work.items,
                None,
                &view.rows,
                true,
                &site.index,
                &site.names,
            );
            assert_eq!(rows.total, work.items.len());
        });
        println!("{took:?}");
        took
    };
    let slowest = measure(&flat(), 10_000).max(measure(&nested, 4_000));
    assert!(slowest.as_millis() < 40, "{slowest:?}");
}
