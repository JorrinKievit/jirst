//! When each work item starts and ends, and where those dates came from.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;

use crate::{
    board::Sprint,
    details::type_of,
    facts::{Fact, Facts, Index, Named},
    jql::Names,
    model::Reference,
};

/// Where a date came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Own,
    Sprint,
    Version,
    Children,
}

/// The start can be after the end, because Jira takes that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: Option<(NaiveDate, From)>,
    pub end: Option<(NaiveDate, From)>,
    /// The start goes by the children, and one of them has none.
    pub open_start: bool,
    /// The same for the end.
    pub open_end: bool,
}

/// Which dates count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateRules {
    /// The ids of the fields.
    pub start: String,
    pub end: String,
    /// What to try for epics and above. The first that has a date counts, for each side.
    pub parents: Vec<From>,
    /// The same for the rest.
    pub others: Vec<From>,
}

/// Where someone holds a bar on a timeline, or an entry of a calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Whole,
    Start,
    End,
}

/// The dates of the children of one work item.
#[derive(Clone, Default)]
struct Below {
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    open_start: bool,
    open_end: bool,
}

impl Below {
    fn add(&mut self, child: &Span) {
        let (start, end) = (child.start.map(|it| it.0), child.end.map(|it| it.0));
        self.start = self.start.into_iter().chain(start).min();
        self.end = self.end.into_iter().chain(end).max();
        self.open_start |= start.is_none();
        self.open_end |= end.is_none();
    }
}

/// The dates of every work item in `items`. Give it everything in scope, before any filter, so
/// filtering never changes a date.
pub fn spans(
    items: &[u64],
    rules: &DateRules,
    index: &Index,
    names: &Names,
    zone: Tz,
) -> HashMap<u64, Span> {
    let dates = Dates::new(rules, names, zone);
    let fields = [
        &rules.start,
        &rules.end,
        "issuetype",
        names.sprint_field().unwrap_or_default(),
        "fixVersions",
        "parent",
    ];
    let fields = fields.map(|field| index.shared(field));
    let mut places = HashMap::with_capacity(items.len());
    // The id, parent and other fields of each, read in one go.
    let mut all: Vec<(u64, Option<u64>, Fields)> = Vec::with_capacity(items.len());
    for item in items.iter().filter_map(|id| index.item(*id)) {
        if let Entry::Vacant(place) = places.entry(item.id) {
            place.insert(all.len());
            let [start, end, kind, sprints, versions, parent] = item.look_up(&fields);
            let parent = named(parent).first().and_then(|it| it.id.parse().ok());
            let fields = Fields {
                start,
                end,
                kind: named(kind).first(),
                sprints: named(sprints),
                versions: named(versions),
            };
            all.push((item.id, parent, fields));
        }
    }
    let parents = all
        .iter()
        .map(|(_, parent, _)| places.get(&(*parent)?).copied());
    let parents: Vec<Option<usize>> = parents.collect();

    // From the bottom up, so the children of a work item are always done before it.
    let mut waits_for = vec![0; all.len()];
    for parent in parents.iter().flatten() {
        waits_for[*parent] += 1;
    }
    let mut below = vec![Below::default(); all.len()];
    let mut ready: Vec<usize> = (0..all.len()).filter(|at| waits_for[*at] == 0).collect();
    let mut found = HashMap::with_capacity(all.len());
    while let Some(at) = ready.pop() {
        let span = dates.of(&all[at].2, &below[at]);
        if let Some(parent) = parents[at] {
            below[parent].add(&span);
            waits_for[parent] -= 1;
            if waits_for[parent] == 0 {
                ready.push(parent);
            }
        }
        found.insert(all[at].0, span);
    }
    // These are above each other in a circle, so nothing says whose dates come first.
    for (id, _, item) in &all {
        let own = || dates.of(item, &Below::default());
        found.entry(*id).or_insert_with(own);
    }
    found
}

struct Fields<'a> {
    start: Option<&'a Fact>,
    end: Option<&'a Fact>,
    kind: Option<&'a Named>,
    sprints: &'a [Named],
    versions: &'a [Named],
}

pub(crate) struct Dates<'a> {
    rules: &'a DateRules,
    names: &'a Names,
    levels: HashMap<&'a str, i64>,
    zone: Tz,
    order: SprintOrder,
    sprints: HashMap<u64, (NaiveDate, NaiveDate)>,
}

impl<'a> Dates<'a> {
    pub(crate) fn new(rules: &'a DateRules, names: &'a Names, zone: Tz) -> Dates<'a> {
        let sprints: Vec<Sprint> = names.sprints().into_iter().map(|(it, _)| it).collect();
        Dates {
            rules,
            names,
            levels: names.levels(),
            zone,
            order: SprintOrder::new(names),
            sprints: sprint_days(&sprints, zone),
        }
    }

    /// Those of one work item with these sprints, without looking at its children.
    pub(crate) fn alone(&self, item: &Facts, sprints: &[Named]) -> Span {
        let fields = Fields {
            start: item.get(&self.rules.start),
            end: item.get(&self.rules.end),
            kind: item.first("issuetype"),
            sprints,
            versions: item.items("fixVersions"),
        };
        self.of(&fields, &Below::default())
    }

    fn of(&self, item: &Fields, below: &Below) -> Span {
        let level = item.kind.and_then(|kind| self.levels.get(&*kind.id));
        let rules = match level.is_some_and(|level| *level > 0) {
            true => &self.rules.parents,
            false => &self.rules.others,
        };
        let sprint = || {
            let sprint = self.order.current(item.sprints)?;
            self.sprints.get(&sprint.id.parse().ok()?).copied()
        };
        let version = || self.version(item.versions);

        let mut span = Span::default();
        for from in rules {
            let (its_start, its_end) = match from {
                From::Own => (self.day(item.start), self.day(item.end)),
                From::Sprint => sprint().unzip(),
                From::Version => version(),
                From::Children => (below.start, below.end),
            };
            let by_children = *from == From::Children;
            if span.start.is_none() {
                span.start = its_start.map(|day| (day, *from));
                span.open_start = by_children && below.open_start;
            }
            if span.end.is_none() {
                span.end = its_end.map(|day| (day, *from));
                span.open_end = by_children && below.open_end;
            }
        }
        span
    }

    fn day(&self, fact: Option<&Fact>) -> Option<NaiveDate> {
        match fact? {
            Fact::Date(day) => Some(*day),
            Fact::Time(at) => Some(at.with_timezone(&self.zone).date_naive()),
            _ => None,
        }
    }

    /// The dates of the version that comes out first.
    fn version(&self, versions: &[Named]) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let dates = versions.iter().map(|it| self.names.version_dates(&it.id));
        let first = dates.min_by_key(|(start, release)| (release.is_none(), *release, *start));
        first.unwrap_or_default()
    }
}

pub(crate) fn named(fact: Option<&Fact>) -> &[Named] {
    match fact {
        Some(Fact::Items(items)) => items,
        _ => &[],
    }
}

/// Which of its sprints a work item is in now. Jira keeps the closed ones in the same field.
pub(crate) struct SprintOrder(HashMap<u64, (u8, i64)>);

impl SprintOrder {
    pub fn new(names: &Names) -> SprintOrder {
        let places = names
            .sprints()
            .into_iter()
            .zip(0..)
            .map(|((sprint, is_closed), place)| {
                let end = sprint.end.unwrap_or(DateTime::<Utc>::MIN_UTC);
                let place = match (sprint.active, is_closed) {
                    (true, _) => (0, place),
                    (_, false) => (1, place),
                    // The one that ended last comes first.
                    (_, true) => (2, -end.timestamp()),
                };
                (sprint.id, place)
            });
        SprintOrder(places.collect())
    }

    /// The active one, else the first future one, else the last closed one.
    pub fn current<'n>(&self, sprints: &'n [Named]) -> Option<&'n Named> {
        let place = |it: &&Named| {
            let id = it.id.parse().ok();
            let place = id.and_then(|id: u64| self.0.get(&id));
            place.copied().unwrap_or((3, 0))
        };
        sprints.iter().min_by_key(place)
    }
}

/// The first and last day of each sprint that has both. One that ends on the day on which another
/// sprint of its board starts ends the day before.
pub fn sprint_days(sprints: &[Sprint], zone: Tz) -> HashMap<u64, (NaiveDate, NaiveDate)> {
    let day = |at: DateTime<Utc>| at.with_timezone(&zone).date_naive();
    let known = sprints.iter().filter(|it| it.board != 0);
    let starts = known.filter_map(|it| Some((it.board, day(it.start?))));
    let starts: HashSet<(u64, NaiveDate)> = starts.collect();
    let days = sprints.iter().filter_map(|it| {
        let start = day(it.start?);
        let mut end = day(it.end?).max(start);
        if end > start && starts.contains(&(it.board, end)) {
            end = end.pred_opt()?;
        }
        Some((it.id, (start, end)))
    });
    days.collect()
}

/// The id of the field "Start date", whatever this site calls it.
pub fn start_field(fields: &[Reference]) -> Option<String> {
    let is_start = |field: &&Reference| {
        let name = field.json["untranslatedName"].as_str();
        name.unwrap_or(&field.name) == "Start date"
            && type_of(&field.json["schema"]) == "datepicker"
    };
    let number = |field: &&Reference| {
        let number = field.id.rsplit('_').next();
        number.and_then(|it| it.parse().ok()).unwrap_or(u64::MAX)
    };
    let found = fields.iter().filter(is_start).min_by_key(number);
    found.map(|field| field.id.clone())
}

#[cfg(test)]
mod tests {
    use chrono_tz::Europe::Amsterdam;
    use serde_json::json;

    use super::*;
    use crate::rows::tests::{END, EPIC, SPRINT, START, STORY, SUBTASK, Site, and, item, parent};

    fn dates(start: &str, end: &str) -> serde_json::Value {
        let or_null = |text: &str| match text {
            "" => json!(null),
            text => json!(text),
        };
        json!({START: or_null(start), END: or_null(end)})
    }

    fn rules(from: &[From]) -> DateRules {
        DateRules {
            start: START.into(),
            end: END.into(),
            parents: from.to_vec(),
            others: from.to_vec(),
        }
    }

    fn all(site: &Site, from: &[From]) -> HashMap<u64, Span> {
        let mut ids: Vec<u64> = site.index.iter().map(|it| it.id).collect();
        ids.sort();
        spans(&ids, &rules(from), &site.index, &site.names, Amsterdam)
    }

    /// Such as `02-01 Own > 02-05 Children..`, with dots at an open side.
    fn show(span: &Span) -> String {
        let side = |side: Option<(NaiveDate, From)>| {
            side.map_or("-".into(), |(day, from)| {
                format!("{} {from:?}", day.format("%m-%d"))
            })
        };
        let dots = |is_open| if is_open { ".." } else { "" };
        let (start, end) = (side(span.start), side(span.end));
        let (before, after) = (dots(span.open_start), dots(span.open_end));
        format!("{before}{start} > {end}{after}")
    }

    #[test]
    fn own_dates() {
        let site = Site::new(vec![
            item(1, STORY, dates("2027-02-01", "2027-02-05")),
            item(2, STORY, dates("2027-02-01", "")),
            item(3, STORY, dates("", "2027-02-05")),
            item(4, STORY, json!({})),
            item(5, STORY, dates("2027-02-09", "2027-02-05")),
            // Half past eleven at night in UTC is the next day in Amsterdam.
            item(6, STORY, json!({START: "2027-02-01T23:30:00.000+0000"})),
        ]);
        let spans = all(&site, &[From::Own]);
        assert_eq!(show(&spans[&1]), "02-01 Own > 02-05 Own");
        assert_eq!(show(&spans[&2]), "02-01 Own > -");
        assert_eq!(show(&spans[&3]), "- > 02-05 Own");
        assert_eq!(spans[&4], Span::default());
        assert_eq!(show(&spans[&5]), "02-09 Own > 02-05 Own");
        assert_eq!(show(&spans[&6]), "02-02 Own > -");
    }

    #[test]
    fn dates_of_children() {
        let site = Site::new(vec![
            item(1, EPIC, json!({})),
            item(2, STORY, and(parent(1), dates("2027-02-03", "2027-02-10"))),
            item(
                3,
                SUBTASK,
                and(parent(2), dates("2027-02-01", "2027-02-20")),
            ),
            item(4, STORY, parent(1)),
            item(
                5,
                SUBTASK,
                and(parent(4), dates("2027-02-02", "2027-02-04")),
            ),
            item(6, EPIC, dates("2027-01-01", "")),
            item(7, STORY, and(parent(6), dates("2027-02-03", ""))),
            item(8, STORY, and(parent(6), dates("", "2027-02-06"))),
            item(9, EPIC, json!({})),
            item(10, STORY, parent(9)),
        ]);
        let spans_now = all(&site, &[From::Own, From::Children]);
        let show_one = |id: u64| show(&spans_now[&id]);
        assert_eq!(show_one(4), "02-02 Children > 02-04 Children");
        // The sub-task that ends on the 20th doesn't count, because its story has a date.
        assert_eq!(show_one(1), "02-02 Children > 02-10 Children");
        assert_eq!(show_one(6), "01-01 Own > 02-06 Children..");
        assert_eq!(show_one(9), "..- > -..");

        let some = [1, 2, 3];
        let rules = rules(&[From::Own, From::Children]);
        let spans = spans(&some, &rules, &site.index, &site.names, Amsterdam);
        assert_eq!(show(&spans[&1]), "02-03 Children > 02-10 Children");
        assert_eq!(spans.len(), 3);
    }

    #[test]
    fn parent_loop() {
        let site = Site::new(vec![
            item(1, STORY, and(parent(2), dates("2027-02-01", ""))),
            item(2, STORY, and(parent(1), dates("", "2027-02-05"))),
            item(3, STORY, and(parent(3), dates("2027-02-03", ""))),
            // Below the circle everything is as always.
            item(4, STORY, parent(1)),
            item(
                5,
                SUBTASK,
                and(parent(4), dates("2027-01-01", "2027-03-01")),
            ),
        ]);
        let spans = all(&site, &[From::Own, From::Children]);
        assert_eq!(show(&spans[&1]), "02-01 Own > -");
        assert_eq!(show(&spans[&2]), "- > 02-05 Own");
        assert_eq!(show(&spans[&3]), "02-03 Own > -");
        assert_eq!(show(&spans[&4]), "01-01 Children > 03-01 Children");
    }

    fn sprint(id: u64, board: u64, start: &str, end: &str) -> Sprint {
        let json = json!({"state": "future", "originBoardId": board, "startDate": start,
            "endDate": end});
        Sprint::of(&id.to_string(), "Sprint", &json).unwrap()
    }

    #[test]
    fn dates_of_a_sprint() {
        let (morning, evening) = ("T08:00:00.000Z", "T16:00:00.000Z");
        let of = |id, board, start: &str, end: &str| {
            sprint(
                id,
                board,
                &format!("2027-{start}{morning}"),
                &format!("2027-{end}{evening}"),
            )
        };
        let all_days = sprint_days(
            &[
                of(12, 1, "01-04", "01-17"),
                of(13, 1, "01-17", "01-31"),
                // On another board.
                of(14, 2, "01-10", "01-31"),
                of(15, 3, "01-31", "02-01"),
                // One day, on which the next one starts.
                of(16, 3, "02-01", "02-01"),
                of(17, 3, "02-01", "02-14"),
                sprint(18, 1, "2027-03-01T08:00:00.000Z", ""),
                // Nobody knows their boards.
                of(19, 0, "04-01", "04-10"),
                of(20, 0, "04-10", "04-20"),
                // After midnight in Amsterdam.
                sprint(
                    21,
                    4,
                    "2027-05-01T23:00:00.000Z",
                    "2027-05-08T23:00:00.000Z",
                ),
            ],
            Amsterdam,
        );
        let days = |id: u64| {
            let (start, end) = all_days[&id];
            format!("{} {}", start.format("%m-%d"), end.format("%m-%d"))
        };
        assert_eq!(days(12), "01-04 01-16");
        assert_eq!(days(13), "01-17 01-31");
        assert_eq!(days(14), "01-10 01-31");
        assert_eq!(days(15), "01-31 01-31");
        assert_eq!(days(16), "02-01 02-01");
        assert_eq!(days(19), "04-01 04-10");
        assert_eq!(days(21), "05-02 05-09");
        assert!(!all_days.contains_key(&18));

        // The site has sprint 5 closed, 6 active, 7 and 8 future and 9 closed. 8 has no dates.
        let sprints = |ids: &[u64]| {
            let all = ids.iter().map(|id| json!({"id": id, "name": "Sprint"}));
            json!({SPRINT: all.collect::<Vec<_>>()})
        };
        let site = Site::new(vec![
            item(1, STORY, sprints(&[5, 7, 6])),
            item(2, STORY, sprints(&[5, 8, 7])),
            item(3, STORY, sprints(&[5, 9])),
            item(4, STORY, sprints(&[8])),
            item(5, STORY, and(sprints(&[6]), dates("", "2027-01-20"))),
        ]);
        let spans = all(&site, &[From::Own, From::Sprint]);
        assert_eq!(show(&spans[&1]), "01-04 Sprint > 01-16 Sprint");
        assert_eq!(show(&spans[&2]), "01-17 Sprint > 01-31 Sprint");
        assert_eq!(show(&spans[&3]), "12-20 Sprint > 01-03 Sprint");
        assert_eq!(spans[&4], Span::default());
        assert_eq!(show(&spans[&5]), "01-04 Sprint > 01-20 Own");
    }

    #[test]
    fn dates_of_a_version() {
        let versions = |ids: &[&str]| {
            let all = ids.iter().map(|id| json!({"id": id, "name": id}));
            json!({"fixVersions": all.collect::<Vec<_>>()})
        };
        // The site has 70 from 1 to 20 March, 71 with only a release on 10 March, 72 without
        // dates and 73 with only a start.
        let site = Site::new(vec![
            item(1, STORY, versions(&["70"])),
            item(2, STORY, versions(&["70", "71", "72"])),
            item(3, STORY, versions(&["72"])),
            item(4, STORY, versions(&["73"])),
        ]);
        let spans = all(&site, &[From::Version]);
        assert_eq!(show(&spans[&1]), "03-01 Version > 03-20 Version");
        assert_eq!(show(&spans[&2]), "- > 03-10 Version");
        assert_eq!(spans[&3], Span::default());
        assert_eq!(show(&spans[&4]), "03-05 Version > -");
    }

    #[test]
    fn order_of_the_rules() {
        let in_sprint = json!({SPRINT: [{"id": 6, "name": "Sprint 6"}]});
        let child = |id| and(parent(id), dates("2027-02-01", "2027-02-20"));
        let site = Site::new(vec![
            item(1, EPIC, and(in_sprint.clone(), dates("", "2027-01-10"))),
            item(2, STORY, child(1)),
            item(3, EPIC, dates("2027-01-02", "")),
            item(4, STORY, child(3)),
            item(5, STORY, in_sprint),
        ]);
        let spans_now = all(&site, &[From::Own, From::Sprint, From::Children]);
        assert_eq!(show(&spans_now[&1]), "01-04 Sprint > 01-10 Own");
        assert_eq!(show(&spans_now[&3]), "01-02 Own > 02-20 Children");
        // Epics and the rest each have rules of their own.
        let rules = DateRules {
            others: vec![From::Own],
            ..rules(&[From::Children])
        };
        let ids = [1, 2, 3, 4, 5];
        let spans = spans(&ids, &rules, &site.index, &site.names, Amsterdam);
        assert_eq!(show(&spans[&1]), "02-01 Children > 02-20 Children");
        assert_eq!(spans[&5], Span::default());
    }

    #[test]
    fn start_date_field() {
        let field = |id: &str, name: &str, english: Option<&str>, kind: &str| {
            let custom = format!("com.atlassian.jira.plugin.system.customfieldtypes:{kind}");
            let mut json = json!({"id": id, "schema": {"custom": custom}});
            if let Some(english) = english {
                json["untranslatedName"] = json!(english);
            }
            Reference {
                kind: crate::model::RefKind::Field,
                id: id.into(),
                name: name.into(),
                json,
            }
        };
        let translated = field(
            "customfield_10015",
            "Startdatum",
            Some("Start date"),
            "datepicker",
        );
        let others = [
            field("customfield_1", "Target start", None, "datepicker"),
            field("customfield_2", "Start date", None, "datetime"),
        ];
        assert_eq!(start_field(&others), None);
        assert_eq!(start_field(&[]), None);
        let mut fields = others.to_vec();
        fields.push(field("customfield_10100", "Start date", None, "datepicker"));
        assert_eq!(start_field(&fields).as_deref(), Some("customfield_10100"));
        fields.push(translated);
        // By number, not by text.
        fields.push(field("customfield_9000", "Start date", None, "datepicker"));
        assert_eq!(start_field(&fields).as_deref(), Some("customfield_9000"));
        fields.pop();
        assert_eq!(start_field(&fields).as_deref(), Some("customfield_10015"));
    }

    #[test]
    #[ignore = "run in release"]
    fn ten_thousand_spans_in_time() {
        let site = Site::large();
        let mut ids: Vec<u64> = site.index.iter().map(|it| it.id).collect();
        ids.sort();
        let rules = rules(&[From::Own, From::Sprint, From::Children]);
        let took = crate::rows::tests::best_of_ten(|| {
            let spans = spans(&ids, &rules, &site.index, &site.names, Amsterdam);
            assert_eq!(spans.len(), 10_000);
        });
        println!("{took:?}");
        assert!(took.as_millis() < 20, "{took:?}");
    }
}
