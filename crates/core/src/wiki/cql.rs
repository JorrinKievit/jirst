//! Reads CQL and answers it from the local copy, the way Confluence would. What the copy can't
//! know for certain is [`Answer::Ask`], and goes to Confluence.
//!
//! What Confluence really does is measured, and written down in `cql/answers.json`.

mod answer;
mod fields;
mod parse;
mod suggest;
mod words;

pub use answer::{Answer, Area, Hit, Now, Page, Pages, What, answer};
pub use parse::{Cql, parse};
pub use suggest::{Suggested, suggest};
pub use words::{Join, Words, words};
pub(in crate::wiki) use words::{Leaf, is_like, places};

/// Confluence refuses this query. The same as for JQL: where, and why, without a part of it.
pub use crate::jql::JqlError as CqlError;

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet};

    use chrono::{DateTime, Utc, Weekday};
    use serde::Deserialize;

    use super::*;

    /// What Confluence answered on the test site, about pages that were made for it.
    #[derive(Deserialize)]
    struct Recorded {
        now: DateTime<Utc>,
        pages: Vec<Row>,
        answers: Vec<(String, Vec<u64>)>,
        /// The same, for what can't be worked out from a copy.
        for_confluence: Vec<(String, Vec<u64>)>,
        refused: Vec<String>,
    }

    #[derive(Clone, Deserialize)]
    struct Row {
        id: u64,
        #[serde(rename = "type")]
        kind: String,
        title: String,
        parent: Option<u64>,
        made: DateTime<Utc>,
        changed: DateTime<Utc>,
        labels: Vec<String>,
        text: String,
    }

    /// A small site: C01, the personal space of Kim, and what a test puts in it.
    #[derive(Default)]
    struct Site {
        rows: Vec<Row>,
        change: Option<fn(&mut Page)>,
        without: Vec<What>,
        fast: bool,
    }

    const ME: &str = "70121:kim";
    const HOME: u64 = 98495;

    impl Site {
        fn recorded() -> (Site, Recorded) {
            let json = include_str!("cql/answers.json");
            let recorded: Recorded = serde_json::from_str(json).unwrap();
            let mut rows = recorded.pages.clone();
            rows.push(Row {
                id: HOME,
                kind: "page".into(),
                title: "C01 planning Home".into(),
                parent: None,
                made: "2026-12-26T23:44:59Z".parse().unwrap(),
                changed: "2026-12-26T23:48:34Z".parse().unwrap(),
                labels: Vec::new(),
                text: String::new(),
            });
            let site = Site {
                rows,
                ..Site::default()
            };
            (site, recorded)
        }

        fn ask(&self, query: &str, now: &Now) -> Answer {
            let cql = parse(query).unwrap_or_else(|error| panic!("{query}: {error}"));
            assert_eq!(cql.text, query);
            answer(&cql, self, now)
        }

        /// The titles behind `C08 `, and whether Confluence has to say more.
        fn titles(&self, query: &str) -> (Vec<&str>, bool) {
            let (hits, ask) = match self.ask(query, &now()) {
                Answer::Known(hits) => (hits, false),
                Answer::Ask(hits) => (hits, true),
            };
            let row = |hit: &Hit| self.rows.iter().find(|row| row.id == hit.id).unwrap();
            let title = |hit| {
                let title = &row(hit).title;
                title.strip_prefix("C08 ").unwrap_or(title)
            };
            (hits.iter().map(title).collect(), ask)
        }
    }

    impl Pages for Site {
        fn pages(&self) -> Vec<Page<'_>> {
            let rows = self.rows.iter().map(|row| {
                let all = What::ALL.into_iter();
                let mut page = Page {
                    id: row.id,
                    what: all.clone().find(|what| what.name() == row.kind).unwrap(),
                    space: 1,
                    parent: Some(row.parent),
                    title: &row.title,
                    live: false,
                    made: Some(row.made),
                    made_by: Some(ME),
                    changed: Some(row.changed),
                    changed_by: Some(ME),
                    owner: Some(ME),
                    labels: Some(&row.labels),
                    starred: Some(false),
                    watched: Some(true),
                    mentions: Some(&[]),
                    has_text: true,
                };
                if let Some(change) = self.change {
                    change(&mut page);
                }
                page
            });
            rows.collect()
        }

        fn spaces(&self) -> Vec<Area<'_>> {
            let space = Area {
                id: 1,
                key: "C01",
                title: "C01 planning",
                kind: "global",
                categories: Some(&[]),
                starred: Some(true),
            };
            let kim = Area {
                id: 2,
                key: "~kim",
                title: "Kim Sample",
                kind: "personal",
                categories: Some(&[]),
                starred: Some(false),
            };
            vec![space, kim]
        }

        fn has(&self, what: What) -> bool {
            !self.without.contains(&what)
        }

        fn text(&self, page: Hit) -> Option<String> {
            let row = self.rows.iter().find(|row| row.id == page.id)?;
            Some(row.text.clone())
        }

        fn starting(&self, letters: &str) -> Option<HashSet<Hit>> {
            let has = |row: &&Row| {
                let text = format!("{} {} {}", row.title, row.labels.join(" "), row.text);
                let text = crate::search::fold(&text);
                let mut words = text.split(|c: char| !c.is_alphanumeric());
                words.any(|word| word.starts_with(letters))
            };
            let pages = self.pages();
            let mut found = HashSet::new();
            for (row, page) in self.rows.iter().zip(pages).filter(|(row, _)| has(row)) {
                let (id, what) = (row.id, page.what);
                found.insert(Hit { what, id });
            }
            self.fast.then_some(found)
        }
    }

    fn at(time: &str) -> Now {
        Now {
            at: time.parse().unwrap(),
            zone: chrono_tz::Europe::Amsterdam,
            me: ME.into(),
            week_start: Some(Weekday::Mon),
            space: None,
        }
    }

    fn now() -> Now {
        at("2026-12-27T01:08:42Z")
    }

    #[test]
    fn answers_like_confluence() {
        let (mut site, recorded) = Site::recorded();
        let now = Now {
            at: recorded.now,
            ..now()
        };
        for fast in [false, true] {
            site.fast = fast;
            let mut wrong = Vec::new();
            let asked = recorded.for_confluence.iter().map(|it| (it, true));
            let all = recorded.answers.iter().map(|it| (it, false)).chain(asked);
            for ((query, theirs), asked) in all {
                let (cql, sorted) = match parse(query) {
                    Ok(cql) => (cql, query.contains(" order by ")),
                    Err(error) => {
                        wrong.push(format!("{query}: {error}"));
                        continue;
                    }
                };
                let ids = |hits: &[Hit]| hits.iter().map(|hit| hit.id).collect::<Vec<_>>();
                match answer(&cql, &site, &now) {
                    Answer::Known(ours) => {
                        let ours = ids(&ours);
                        // Pages of the same second can be in any order.
                        let by_time = query.ends_with("created") || query.ends_with("modified");
                        let place = |id: &u64| {
                            let row = site.rows.iter().find(|row| row.id == *id).unwrap();
                            match by_time {
                                true if query.ends_with("created") => row.made.timestamp() as u64,
                                true => row.changed.timestamp() as u64,
                                false => *id,
                            }
                        };
                        let set = |all: &[u64]| BTreeSet::from_iter(all.to_vec());
                        let same = match sorted {
                            true if ours.len() != theirs.len() => false,
                            true => ours.iter().map(place).eq(theirs.iter().map(place)),
                            false => set(&ours) == set(theirs),
                        };
                        if !same || asked {
                            wrong.push(format!("{query}: {ours:?}, not {theirs:?}"));
                        }
                    }
                    Answer::Ask(ours) => {
                        let ours = ids(&ours);
                        if !asked || !ours.iter().all(|id| theirs.contains(id)) {
                            wrong.push(format!("ASK {query}: {ours:?} of {theirs:?}"));
                        }
                    }
                }
            }
            assert!(wrong.is_empty(), "{fast}\n{}", wrong.join("\n"));
        }
    }

    #[test]
    fn never_answers_what_confluence_refuses() {
        let (site, recorded) = Site::recorded();
        let ours = |query: &&String| {
            let cql = parse(query);
            cql.is_ok_and(|cql| matches!(answer(&cql, &site, &now()), Answer::Known(_)))
        };
        let wrong: Vec<_> = recorded.refused.iter().filter(ours).collect();
        // Confluence crashes on this one, and it's clear what it means.
        assert_eq!(wrong, ["label = c08 and parent not in (263276)"]);
    }

    #[test]
    fn precedence() {
        let (site, _) = Site::recorded();
        // `a or (b and not c)`, and not `(a or b) and not c`.
        let (found, ask) = site.titles(
            "label = \"c08-a\" or label = \"c08-b\" and not label = \"c08-a\" order by title",
        );
        assert_eq!(
            (found, ask),
            (vec!["alpha", "beta", "blog", "delta"], false)
        );
        let (found, _) = site.titles(
            "(label = \"c08-a\" or label = \"c08-b\") and not label = \"c08-a\" order by title",
        );
        assert_eq!(found, ["beta"]);
        for query in [
            "not label = a",
            "label = a or not label = b",
            "label = a and not not label = b",
        ] {
            let error = parse(query).err().unwrap();
            assert!(query[error.at..].starts_with("not "), "{query}");
            assert!(error.message.starts_with("NOT only works after AND"));
        }
    }

    #[test]
    fn not_equal_and_empty() {
        let (mut site, _) = Site::recorded();
        let without = "type = page and label != \"c08-a\" and title ~ pages";
        assert_eq!(site.titles(without), (vec!["pages"], false));
        let none = "type = folder and label != a";
        assert_eq!(site.titles(none), (vec!["folder"], false));
        // Labels that aren't loaded yet aren't the same as no labels.
        site.change = Some(|page| page.labels = None);
        assert_eq!(site.titles(none), (vec![], true));
        assert_eq!(site.titles("type = folder and label = a"), (vec![], true));
    }

    #[test]
    fn time_zone() {
        let (mut site, _) = Site::recorded();
        site.rows.truncate(3);
        for (row, changed) in site.rows.iter_mut().zip([
            "2026-12-26T14:59:59Z",
            "2026-12-26T15:00:00Z",
            "2026-12-27T14:59:59Z",
        ]) {
            row.changed = changed.parse().unwrap();
        }
        let (first, second, third) = (site.rows[0].id, site.rows[1].id, site.rows[2].id);
        let ids = |query: &str, now: &Now| match site.ask(query, now) {
            Answer::Known(hits) => hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
            Answer::Ask(_) => panic!("{query}"),
        };
        // In Tokyo it's already the 27th.
        let mut tokyo = at("2026-12-26T16:00:00Z");
        tokyo.zone = chrono_tz::Asia::Tokyo;
        let here = "space = C01 and id != 98495 and";
        let today = format!("{here} lastmodified >= startOfDay() order by lastmodified");
        assert_eq!(ids(&today, &tokyo), [second, third]);
        let day = format!("{here} lastmodified = 2026-12-26");
        assert_eq!(ids(&day, &tokyo), [first]);
        let time = format!("{here} lastmodified < \"2026-12-27 00:00\"");
        assert_eq!(ids(&time, &tokyo), [first]);
        let amsterdam = at("2026-12-26T16:00:00Z");
        assert_eq!(ids(&day, &amsterdam), [second, first]);
        // The same minute counts as the same time, also with seconds in between.
        let soon = at("2026-12-27T15:59:01Z");
        let hour = format!("{here} lastmodified = now(\"-1h\")");
        assert_eq!(ids(&hour, &soon), [third]);
    }

    #[test]
    fn dates_that_need_confluence() {
        let (site, _) = Site::recorded();
        let mut now = now();
        let known = |query: &str, now: &Now| matches!(site.ask(query, now), Answer::Known(_));
        assert!(known("type = page and created > startOfWeek()", &now));
        now.week_start = None;
        assert!(!known("type = page and created > startOfWeek()", &now));
        assert!(known("type = page and created > startOfMonth()", &now));
        // The clock goes forward, so this time isn't there.
        assert!(!known(
            "type = page and created > \"2027-03-28 02:30\"",
            &now
        ));
        for arg in ["-1w", "+3M", "2y", "-5d", "10m", "-1h"] {
            assert!(
                known(&format!("type = page and created > now(\"{arg}\")"), &now),
                "{arg}"
            );
        }
        for arg in ["-1", "-4w 2d", "x", "999999999y", "-999999999w", ""] {
            assert!(
                !known(&format!("type = page and created > now(\"{arg}\")"), &now),
                "{arg}"
            );
        }
    }

    #[test]
    fn unknown_field() {
        let (site, _) = Site::recorded();
        for query in [
            "macro = toc",
            "type = page and pageStatus in (\"Rough draft\", b)",
            "type = page and creator.fullname ~ \"kim\"",
            "space in recentlyViewedSpaces(5)",
            "type = page and label = nothing and foo > 3",
            "type = \"com.example:thing\"",
            "type = page and text ~ \"roam~\"",
            "type = page and siteSearch ~ alpha",
            "type = page and space = currentSpace()",
            "type = page and watcher = \"70121:bob\"",
            "type = page and label = \"my:own\"",
            "type = page order by creator",
        ] {
            // The text is checked in `ask`.
            assert!(matches!(site.ask(query, &now()), Answer::Ask(_)), "{query}");
        }
        // What is certain shows first.
        let (found, ask) = site.titles("title = \"C08 alpha\" or macro = toc");
        assert_eq!((found, ask), (vec!["alpha"], true));
        let mut here = now();
        here.space = Some(1);
        let query = "type = page and space = currentSpace()";
        assert!(matches!(site.ask(query, &here), Answer::Known(hits) if hits.len() > 5));
    }

    #[test]
    fn kinds_that_the_copy_does_not_have() {
        let (mut site, _) = Site::recorded();
        site.without = vec![What::Comment, What::File, What::Space];
        let asks = |query: &str| matches!(site.ask(query, &now()), Answer::Ask(_));
        assert!(!asks("type in (page, blogpost, folder) and space = C01"));
        assert!(!asks("type = page"));
        assert!(asks("space = C01"));
        assert!(asks("type != page"));
        assert!(asks("type = comment"));
        // No comment has a parent, a label or a title, and no file has a parent.
        assert!(!asks("ancestor = 98495 and type != space"));
        assert!(asks("label = c08 and type != space"));
        assert!(!asks("label = c08 and type not in (space, attachment)"));
        assert!(!asks("title ~ alpha and type not in (space, attachment)"));
        assert!(asks("id = att263276"));
    }

    #[test]
    fn contributor_before_the_last() {
        let (mut site, _) = Site::recorded();
        site.change = Some(|page| {
            page.made_by = Some("70121:ann");
            page.changed_by = Some("70121:bob");
        });
        let by = |who: &str| {
            site.titles(&format!(
                "title in (\"C08 alpha\", \"C08 beta\") and contributor = {who} order by title"
            ))
        };
        assert_eq!(by("\"70121:ann\""), (vec!["alpha", "beta"], false));
        assert_eq!(by("\"70121:bob\""), (vec!["alpha", "beta"], false));
        // Kim can have come in between.
        assert_eq!(by("currentUser()"), (vec![], true));
        let either = "title = \"C08 beta\" and contributor in (currentUser(), \"70121:bob\")";
        assert_eq!(site.titles(either), (vec!["beta"], false));
    }

    #[test]
    fn a_text_that_is_not_stored() {
        let (mut site, _) = Site::recorded();
        site.change = Some(|page| page.has_text = page.title != "C08 beta");
        for fast in [false, true] {
            site.fast = fast;
            let dev = "type = page and text ~ dev and text ~ prod order by title";
            assert_eq!(site.titles(dev), (vec!["alpha", "gamma"], true));
            // Its title and labels are there.
            let named = "type = page and text ~ beta and text ~ \"c08-b\"";
            assert_eq!(site.titles(named), (vec!["beta"], false));
            // Another part of the query decides.
            let decided = "type = page and label = \"c08-a\" and text ~ alpha";
            assert_eq!(site.titles(decided), (vec!["alpha"], false));
        }
    }

    #[test]
    fn phrase_with_a_slash() {
        let found = |typed: &str| words(typed, Join::All).unwrap().matches("Our Dev & Prod");
        assert!(found("\"Dev/Prod\""));
        assert!(!found("\"Prod/Dev\""));
        let (site, _) = Site::recorded();
        let query = "type = page and text ~ \"\\\"Dev/Prod\\\"\" order by title";
        assert_eq!(site.titles(query), (vec!["alpha", "beta"], false));
    }

    #[test]
    fn a_parent_that_is_not_in_the_copy() {
        let (mut site, _) = Site::recorded();
        let below = "type = page and title = \"C08 zeta\" and ancestor = 98495";
        assert_eq!(site.titles(below), (vec!["zeta"], false));
        // Two pages that are each other's parent, halfway through a move.
        for row in &mut site.rows {
            match &*row.title {
                "C08 pages" => row.parent = Some(99512),
                "C08 delta" => row.parent = Some(263276),
                _ => {}
            }
        }
        assert_eq!(site.titles(below), (vec![], true));
        // A page that this person may not see.
        site.rows.retain(|row| row.title != "C08 delta");
        assert_eq!(site.titles(below), (vec![], true));
    }

    #[test]
    fn orders() {
        let (mut site, _) = Site::recorded();
        site.change = Some(|page| {
            if page.title == "C08 alpha" {
                page.changed = Some("2026-12-28T00:00:00Z".parse().unwrap());
            }
        });
        let some = "title in (\"C08 alpha\", \"C08 beta\", \"C08 gamma\")";
        assert_eq!(site.titles(some).0, ["alpha", "gamma", "beta"]);
        let id = format!("{some} order by id");
        assert_eq!(site.titles(&id).0, ["alpha", "gamma", "beta"]);
        let two = format!("{some} order by type, title desc");
        assert_eq!(site.titles(&two), (vec!["gamma", "beta", "alpha"], true));
        site.change = Some(|page| page.made = None);
        assert!(site.titles(&format!("{some} order by created")).1);
    }

    #[test]
    fn made_in_the_same_second() {
        let (mut site, _) = Site::recorded();
        site.rows.truncate(2);
        site.rows[0].made = "2026-12-27T10:00:00.900Z".parse().unwrap();
        site.rows[0].title = "a".into();
        site.rows[1].made = "2026-12-27T10:00:00.100Z".parse().unwrap();
        site.rows[1].title = "b".into();
        let query = "type = page order by created, title";
        assert_eq!(site.titles(query), (vec!["a", "b"], false));
    }

    #[test]
    fn the_same_number_twice() {
        let (mut site, _) = Site::recorded();
        // A space has the number of the page above this one.
        site.rows.insert(0, site.rows[0].clone());
        site.rows[0].id = 99512;
        site.rows[0].kind = "space".into();
        site.rows[0].parent = None;
        for _ in 0..2 {
            let below = "title = \"C08 zeta\" and ancestor = 263276";
            assert_eq!(site.titles(below), (vec!["zeta"], false));
            site.rows.rotate_left(1);
        }
    }

    /// Measured with the files, pages and folders of the test site.
    #[test]
    fn ids_of_files() {
        let (mut site, _) = Site::recorded();
        site.rows.truncate(4);
        let rows = [
            (131165, "page"),
            (262239, "attachment"),
            (262318, "page"),
            (131170, "folder"),
        ];
        for (row, (id, kind)) in site.rows.iter_mut().zip(rows) {
            (row.id, row.kind) = (id, kind.into());
        }
        let hits = |site: &Site, query: &str| match site.ask(query, &now()) {
            Answer::Known(hits) => hits,
            Answer::Ask(_) => panic!("{query}"),
        };
        let ids = |query: &str| {
            hits(&site, query)
                .iter()
                .map(|hit| hit.id)
                .collect::<Vec<_>>()
        };
        let mut all = vec![131165, 262239, 262318, 131170];
        assert_eq!(ids("space = C01 order by id"), all);
        all.reverse();
        assert_eq!(ids("space = C01 order by id desc"), all);

        site.rows[0].id = 262239;
        for (query, what) in [
            ("id = 262239", What::Page),
            ("id = att262239", What::File),
            ("id != 262239 and type = attachment", What::File),
        ] {
            let id = 262239;
            assert_eq!(hits(&site, query), [Hit { what, id }], "{query}");
        }
        // So it doesn't matter that the copy has no files yet.
        site.without = vec![What::File];
        assert_eq!(hits(&site, "id = 262239").len(), 1);
    }

    #[test]
    fn kinds_of_spaces() {
        let (site, _) = Site::recorded();
        assert!(!site.titles("type = page and space.type = global").1);
        let areas = |kind| Area {
            id: 1,
            kind,
            ..Area::default()
        };
        struct Team<'a>(&'a Site, Area<'a>);
        impl Pages for Team<'_> {
            fn pages(&self) -> Vec<Page<'_>> {
                self.0.pages()
            }
            fn spaces(&self) -> Vec<Area<'_>> {
                vec![self.1.clone()]
            }
            fn has(&self, _: What) -> bool {
                true
            }
            fn text(&self, _: Hit) -> Option<String> {
                None
            }
        }
        let team = Team(&site, areas("collaboration"));
        for query in ["space.type = global", "space.type != personal"] {
            let answer = answer(&parse(query).unwrap(), &team, &now());
            assert_eq!(answer, Answer::Ask(vec![]), "{query}");
        }
    }

    #[test]
    fn error_place() {
        for (query, at, start) in [
            ("label = ", 8, "A value is missing"),
            ("label", 5, "An operator is missing"),
            ("", 0, "A field is missing"),
            ("label = a label = b", 10, "Put AND or OR"),
            ("(label = a", 10, "A ) is missing"),
            ("label = a)", 9, "This doesn't belong here"),
            ("label = \"a", 8, "This quote isn't closed"),
            ("label = a-b", 9, "This needs quotes"),
            ("label = 3a", 8, "This needs quotes"),
            ("label = order", 8, "A value is missing, or needs quotes"),
            ("label ~ a", 6, "This operator doesn't work"),
            ("created > \"yesterday\"", 10, "Write a date as"),
            ("created > \"2026-1-7\"", 10, "Write a date as"),
            ("type = page order by label", 21, "Confluence can't sort"),
            ("label in a", 9, "A ( is missing"),
        ] {
            let error = parse(query).err().unwrap_or_else(|| panic!("{query}"));
            assert_eq!(error.at, at, "{query}: {error}");
            assert!(error.message.starts_with(start), "{query}: {error}");
        }
        let deep = |depth| format!("{}id = 1{}", "(".repeat(depth), ")".repeat(depth));
        assert!(parse(&deep(100)).is_ok());
        assert!(parse(&deep(100_000)).is_err());
        assert!(parse(&vec!["id = 1"; 10_000].join(" or ")).is_ok());
    }

    #[test]
    fn suggests_what_fits() {
        let at_end = |text: &str| suggest(text, text.len());
        let texts = |text: &str| -> Vec<String> {
            at_end(text).now.into_iter().map(|it| it.insert).collect()
        };
        assert_eq!(texts("la"), ["label", "lastmodified"]);
        assert_eq!(texts("label = a and n"), ["not"]);
        assert_eq!(texts("n"), [""; 0]);
        assert_eq!(texts("label "), ["=", "!=", "in", "not in"]);
        assert_eq!(texts("label !"), ["!="]);
        assert_eq!(texts("text "), ["~", "!~"]);
        assert_eq!(texts("label not "), ["in"]);
        assert_eq!(texts("type = bl"), ["blogpost"]);
        assert_eq!(texts("type in (page, \"bl"), ["blogpost"]);
        assert_eq!(texts("created > startofd"), ["startOfDay()"]);
        assert_eq!(texts("creator = "), ["currentUser()"]);
        assert_eq!(texts("label = a "), ["and", "or", "order by"]);
        assert_eq!(texts("label = a"), [""; 0]);
        assert_eq!(texts("label = a order by t"), ["title"]);
        assert_eq!(texts("label = a order by title d"), ["desc"]);
        // The mistake is somewhere else.
        assert_eq!(texts("label ~ a and "), [""; 0]);

        let values = |text: &str| at_end(text).values;
        assert_eq!(values("label = c0"), Some(("label".into(), "c0".into())));
        assert_eq!(
            values("space.key in (C01, \"~k"),
            Some(("space.key".into(), "~k".into()))
        );
        assert_eq!(values("type = p"), None);
        assert_eq!(at_end("label = \"c0").replaces, 8..11);
        // In the middle of a query, and in the middle of a letter.
        assert_eq!(suggest("typ = page", 3).replaces, 0..3);
        assert_eq!(suggest("é", 1).replaces, 0..0);
    }
}
