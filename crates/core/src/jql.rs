//! Reads JQL and answers it from the local copy, the way Jira would. What it can't answer for
//! certain is [`NotLocal`], and goes to Jira.
//!
//! What Jira really does is measured, and written down in `jql/answers.json`.

mod bind;
pub(crate) mod dates;
mod eval;
mod fill;
pub(crate) mod parse;
pub(crate) mod pieces;
mod write;

pub(crate) use bind::{Entry, Kind, category, flat, text};
pub use bind::{Names, NotLocal, WorkType};
pub use eval::Bound;
pub(crate) use eval::split_key;
pub use fill::fill_in;
pub use parse::parse;
pub use pieces::{Piece, PieceKind, pieces};
pub use write::{both, quote, write};

/// Jirst can't read this query. Jira may still be able to.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct JqlError {
    /// Where in the text, in bytes.
    pub at: usize,
    /// Never has a part of the query in it.
    pub message: &'static str,
}

/// How deep a query can be nested, with the saved filters in it.
pub(crate) const DEEPEST: usize = 100;

/// A query as written. Names aren't looked up yet.
#[derive(Clone, PartialEq)]
pub struct Query {
    /// `None` finds everything.
    pub clause: Option<Clause>,
    pub order: Vec<Order>,
}

#[derive(Clone, PartialEq)]
pub enum Clause {
    And(Vec<Clause>),
    Or(Vec<Clause>),
    Not(Box<Clause>),
    Term {
        field: String,
        op: Op,
        value: Value,
    },
    /// `was` or `changed`, such as `status was not in (a, b) by c`. Only Jira has the history.
    History {
        field: String,
        word: &'static str,
        not: bool,
        /// With `in`.
        list: bool,
        /// `None` for `changed`.
        value: Option<Value>,
        /// Such as `after` with a date.
        more: Vec<(&'static str, Value)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Equal,
    NotEqual,
    Less,
    More,
    AtMost,
    AtLeast,
    Like,
    NotLike,
    In,
    NotIn,
    Is,
    IsNot,
}

#[derive(Clone, PartialEq)]
pub enum Value {
    /// Without quotes. A number in quotes can mean something else.
    Word(String),
    Quoted(String),
    Empty,
    List(Vec<Value>),
    Function {
        name: String,
        args: Vec<String>,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Order {
    pub field: String,
    /// `None` leaves the direction to the field.
    pub descending: Option<bool>,
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use chrono::{DateTime, Utc};
    use serde_json::{Value as Json, json};
    use tempfile::TempDir;

    use super::*;
    use crate::{
        facts::{Facts, Index},
        model::{RefKind, Reference, WorkItem},
        store::{DbKey, Store, TIME_ZONE, WEEK_START},
    };

    pub(crate) const ME: &str = "70121:kim";

    /// What Jira answered on the test site, about made-up work items. The person is made up too.
    pub(crate) struct Site {
        pub json: Json,
        pub now: DateTime<Utc>,
        pub store: Store,
        pub index: Index,
        pub names: Names,
        _dir: TempDir,
    }

    impl Site {
        pub fn new() -> Site {
            Site::with(|_| {})
        }

        pub fn with(change: impl FnOnce(&mut Json)) -> Site {
            let mut json: Json = serde_json::from_str(include_str!("jql/answers.json")).unwrap();
            change(&mut json);
            let dir = tempfile::tempdir().unwrap();
            let key = DbKey::random().unwrap();
            let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
            for (name, kind) in [
                ("field", RefKind::Field),
                ("status", RefKind::Status),
                ("work_type", RefKind::WorkType),
                ("priority", RefKind::Priority),
                ("space", RefKind::Space),
                ("filter", RefKind::Filter),
                ("version", RefKind::Version),
                ("component", RefKind::Component),
                ("sprint", RefKind::Sprint),
                ("board", RefKind::Board),
            ] {
                let all = json["references"][name].as_array().into_iter().flatten();
                let all = all.map(|it| Reference {
                    kind,
                    id: it["id"].as_str().unwrap().into(),
                    name: it["name"].as_str().unwrap().into(),
                    json: it["json"].clone(),
                });
                store
                    .replace_references(kind, &all.collect::<Vec<_>>())
                    .unwrap();
            }
            let items = json["items"].as_array().unwrap().iter().map(|it| {
                let key = it["key"].as_str().unwrap();
                WorkItem {
                    id: it["id"].as_u64().unwrap(),
                    key: key.into(),
                    space_key: key.split_once('-').unwrap().0.into(),
                    updated: DateTime::UNIX_EPOCH,
                    fields: it["fields"].clone(),
                }
            });
            store.save_work_items(&items.collect::<Vec<_>>()).unwrap();
            store.set_setting(TIME_ZONE, "Europe/Amsterdam").unwrap();
            store.set_setting(WEEK_START, "Sun").unwrap();
            Site {
                now: json["now"].as_str().unwrap().parse().unwrap(),
                index: Index::load(&store).unwrap(),
                names: Names::load(&store, ME).unwrap(),
                json,
                store,
                _dir: dir,
            }
        }

        pub fn reload(&mut self) {
            self.index = Index::load(&self.store).unwrap();
            self.names = Names::load(&self.store, ME).unwrap();
        }

        pub fn bind(&self, jql: &str) -> Result<Bound, NotLocal> {
            let jql = jql.replace("$ME", ME).replace("$NAME", "Kim Sample");
            let query = parse(&jql).unwrap_or_else(|error| panic!("{jql}: {error}"));
            query.bind(&self.names, &self.index, self.now)
        }

        fn found(&self, jql: &str) -> Vec<&Facts> {
            let bound = self.bind(jql);
            let bound = bound.unwrap_or_else(|error| panic!("{jql}: {}", error.part));
            let mut found: Vec<_> = self.index.iter().filter(|it| bound.matches(it)).collect();
            bound.sort(&mut found, &self.index);
            found
        }

        pub fn keys(&self, jql: &str) -> BTreeSet<String> {
            self.found(jql)
                .iter()
                .map(|it| it.key.to_string())
                .collect()
        }

        /// The part that Jira has to look at.
        fn part(&self, jql: &str) -> String {
            match self.bind(jql) {
                Ok(_) => panic!("{jql} is answered here"),
                Err(error) => error.part,
            }
        }

        pub fn list(&self, name: &str) -> Vec<(String, Vec<String>)> {
            serde_json::from_value(self.json[name].clone()).unwrap()
        }
    }

    fn keys<const N: usize>(keys: [&str; N]) -> BTreeSet<String> {
        keys.map(String::from).into()
    }

    /// Changes the work item with this key.
    pub(crate) fn edit(json: &mut Json, key: &str, change: impl FnOnce(&mut Json)) {
        let mut items = json["items"].as_array_mut().unwrap().iter_mut();
        change(&mut items.find(|it| it["key"] == key).unwrap()["fields"]);
    }

    /// Changes the reference with this id.
    fn edit_reference(json: &mut Json, list: &str, id: &str, change: impl FnOnce(&mut Json)) {
        let mut all = json["references"][list].as_array_mut().unwrap().iter_mut();
        change(all.find(|it| it["id"] == id).unwrap());
    }

    #[test]
    fn answers_like_jira() {
        let site = Site::new();
        let mut wrong = Vec::new();
        for (jql, expected) in site.list("answers") {
            let ours = match site.bind(&jql) {
                Err(error) => format!("goes to Jira for {}", error.part),
                Ok(_) => {
                    let (ours, theirs) = (site.keys(&jql), BTreeSet::from_iter(expected));
                    if ours == theirs {
                        continue;
                    }
                    format!("{ours:?}, and Jira {theirs:?}")
                }
            };
            wrong.push(format!("{jql}: {ours}"));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn goes_to_jira() {
        let site = Site::new();
        let all: Vec<String> = serde_json::from_value(site.json["to_jira"].clone()).unwrap();
        let mut wrong = Vec::new();
        for jql in all {
            if parse(&jql).is_err() {
                continue;
            }
            for jql in [
                format!("type = Bug AND (labels = a OR NOT (type = Epic AND NOT ({jql})))"),
                jql,
            ] {
                if site.bind(&jql).is_ok() {
                    wrong.push(jql);
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn names_the_part_for_jira() {
        let site = Site::new();
        for (jql, part) in [
            ("assignee in membersOf(\"a\")", "membersOf()"),
            ("type = Bug AND summary ~ x", "summary"),
            ("labels ~ x", "~"),
            ("status was Done", "was"),
            ("foo = 1", "foo"),
            ("status = Gereed", "Gereed"),
            ("type = Bug ORDER BY votes", "votes"),
        ] {
            assert_eq!(site.part(jql), part, "{jql}");
        }
    }

    #[test]
    fn sorts_like_jira() {
        let site = Site::new();
        for (jql, expected) in site.list("orders") {
            let ours: Vec<_> = site
                .found(&jql)
                .iter()
                .map(|it| it.key.to_string())
                .collect();
            assert_eq!(ours, expected, "{jql}");
        }
    }

    #[test]
    fn spaces_in_front_do_not_sort() {
        let order = |site: &Site| -> Vec<String> {
            let found = site.found("order by summary");
            found.iter().map(|it| it.key.to_string()).collect()
        };
        let spaced = Site::with(|json| {
            edit(json, "BELV-2", |fields| {
                fields["summary"] = "  apple".into()
            });
        });
        assert_eq!(order(&spaced), order(&Site::new()));
    }

    #[test]
    fn filters_that_order_the_same_in_other_words() {
        let site = Site::with(|json| {
            edit_reference(json, "filter", "10009", |it| {
                it["json"]["jql"] = "labels = quotes order by Summary asc".into();
            });
        });
        let jql = "filter = 10009 or filter = \"B11 by summary\"";
        assert_eq!(site.part(jql), "ORDER BY");
        assert!(site.bind(&format!("{jql} order by key")).is_ok());
    }

    #[test]
    fn translated_status() {
        let site = Site::new();
        let done = keys(["BELV-1"]);
        let site2 = Site::with(|json| {
            edit(json, "BELV-1", |fields| {
                fields["status"] = json!({"id": "10004", "name": "Gereed"});
            });
        });
        assert_eq!(
            &site2.keys("status = Done") - &site.keys("status = Done"),
            done
        );
        assert_eq!(site2.part("status = Gereed"), "Gereed");
    }

    #[test]
    fn a_list_that_is_behind_goes_to_jira() {
        for (field, jql) in [
            ("issuetype", "type = Bug"),
            ("issuetype", "hierarchyLevel > 0"),
            ("issuetype", "order by Rank"),
            ("priority", "priority = High"),
            ("priority", "priority > High"),
            ("priority", "order by priority"),
            ("project", "project = BTWO"),
        ] {
            assert!(Site::new().bind(jql).is_ok(), "{jql}");
            let new = json!({"id": "777", "name": "Brand new"});
            let site = Site::with(|json| edit(json, "BELV-1", |fields| fields[field] = new));
            site.part(jql);
        }
        let mut site = Site::new();
        assert!(site.bind("component = \"Quote editor\"").is_ok());
        let one = site.store.references(RefKind::Component).unwrap();
        let one = one.into_iter().find(|it| it.id == "10000").unwrap();
        site.store
            .replace_references(RefKind::Component, &[one])
            .unwrap();
        site.reload();
        site.part("component = \"Quote editor\"");
    }

    #[test]
    fn unknown_status_goes_to_jira() {
        let site = Site::with(|json| {
            edit(json, "BELV-1", |fields| {
                fields["status"] = json!({"id": "777", "name": "Brand new"});
            });
        });
        // A list that is behind could miss a second status with this name.
        assert_eq!(site.part("status = Done"), "Done");
        assert_eq!(site.part("statusCategory = Done"), "Done");
        assert_eq!(site.part("type = Epic ORDER BY status"), "status");
        assert!(site.bind("type = Epic").is_ok());
    }

    #[test]
    fn saved_filter_inside_a_query() {
        let site = Site::with(|json| {
            for (id, jql) in [
                ("20001", "filter = 20002"),
                ("20002", "type = Bug or filter = Me"),
            ] {
                let filter = json!({"id": id, "name": "x", "json": {"jql": jql}});
                json["references"]["filter"]
                    .as_array_mut()
                    .unwrap()
                    .push(filter);
            }
            edit_reference(json, "filter", "20001", |it| it["name"] = "Me".into());
            // This one doubles at every step.
            for step in 0..20 {
                let jql = format!("filter = {} OR filter = {}", 30_001 + step, 30_001 + step);
                let name = format!("step {step}");
                let filter =
                    json!({"id": (30_000 + step).to_string(), "name": name, "json": {"jql": jql}});
                json["references"]["filter"]
                    .as_array_mut()
                    .unwrap()
                    .push(filter);
            }
            let last = json!({"id": "30020", "name": "last", "json": {"jql": "type = Bug"}});
            json["references"]["filter"]
                .as_array_mut()
                .unwrap()
                .push(last);
        });
        assert_eq!(site.keys("filter = 30017"), site.keys("type = Bug"));
        assert_eq!(site.keys("filter = 10009"), keys(["BTWO-3", "BTWO-6"]));
        assert_eq!(
            site.keys("filter = \"b11 Quotes\""),
            keys(["BTWO-3", "BTWO-6"])
        );
        assert_eq!(site.part("filter = 20001"), "Me");
        assert_eq!(site.part("filter = Me"), "Me");
        assert_eq!(site.part("filter = Nobody"), "Nobody");
        site.part("filter = 30000");
    }

    #[test]
    fn dates_need_the_time_zone_and_the_week() {
        let mut site = Site::new();
        site.store.set_setting(WEEK_START, "").unwrap();
        site.reload();
        assert_eq!(site.part("created > startOfWeek()"), "startOfWeek()");
        assert_eq!(site.part("due < endOfWeek()"), "endOfWeek()");
        assert!(site.bind("created > startOfDay()").is_ok());

        site.store.set_setting(TIME_ZONE, "").unwrap();
        site.reload();
        for jql in [
            "created > startOfDay()",
            "due < now()",
            "due = \"2026-12-24\"",
        ] {
            site.part(jql);
        }
        assert!(site.bind("due is EMPTY").is_ok());
    }

    #[test]
    fn unknown_sprint_or_version() {
        let mut site = Site::new();
        assert!(site.bind("sprint in openSprints()").is_ok());
        assert!(site.bind("fixVersion in unreleasedVersions()").is_ok());
        site.store.replace_references(RefKind::Sprint, &[]).unwrap();
        site.store
            .replace_references(RefKind::Version, &[])
            .unwrap();
        site.reload();
        assert_eq!(site.part("sprint in openSprints()"), "openSprints()");
        let unreleased = "fixVersion in unreleasedVersions()";
        assert_eq!(site.part(unreleased), "unreleasedVersions()");
        assert_eq!(site.part("sprint = 1"), "1");
    }

    #[test]
    fn old_sprints_stay_local() {
        // BELV-3 was in a sprint that is closed now, and is in one that is active.
        let site = Site::new();
        assert!(site.keys("sprint in openSprints()").contains("BELV-3"));
        assert!(site.keys("sprint in closedSprints()").contains("BELV-3"));
        assert!(
            !site
                .keys("sprint not in closedSprints()")
                .contains("BELV-3")
        );
    }

    #[test]
    fn the_lists_win_from_old_work_items() {
        let site = Site::with(|json| {
            edit_reference(json, "version", "10001", |it| {
                it["json"]["released"] = true.into();
            });
        });
        // BTWO-5 still has 2.0 as it was before the release.
        assert!(
            site.keys("fixVersion in releasedVersions()")
                .contains("BTWO-5")
        );
        assert!(
            !site
                .keys("fixVersion in unreleasedVersions()")
                .contains("BTWO-5")
        );
    }

    #[test]
    fn unknown_key() {
        let site = Site::new();
        for jql in [
            "parentEpic = OLD-5",
            "key = OLD-5",
            "key > OLD-5",
            "parent = OLD-5",
        ] {
            assert_eq!(site.part(jql), "OLD-5", "{jql}");
        }
    }

    #[test]
    fn epics_of_epics_go_to_jira() {
        let site = Site::with(|json| {
            edit_reference(json, "work_type", "10000", |it| {
                it["json"]["hierarchyLevel"] = 2.into();
            });
        });
        assert_eq!(site.part("parentEpic = BTWO-1"), "BTWO-1");
        assert!(site.bind("parentEpic = BTWO-3").is_ok());
    }

    #[test]
    fn renamed_component() {
        let site = Site::with(|json| {
            edit_reference(json, "component", "10000", |it| {
                it["name"] = "Offers".into()
            });
            edit_reference(json, "component", "10002", |it| it["name"] = "Other".into());
        });
        assert_eq!(site.keys("component = Offers"), keys(["BTWO-4"]));
        assert_eq!(site.part("component = \"Quote editor\""), "Quote editor");
    }

    #[test]
    fn people_who_share_or_changed_a_name() {
        let person = |id: &str, name: &str| json!({"accountId": id, "displayName": name});
        let site = Site::with(|json| {
            for (key, id, name) in [
                ("BELV-1", "1", "Alex"),
                ("BELV-2", "2", "Alex"),
                ("BELV-3", "3", "Old name"),
                ("BELV-4", "3", "New name"),
                ("BELV-5", "5", "Robin"),
                ("BELV-6", "6", "7"),
                ("BELV-7", "7", "Someone"),
            ] {
                edit(json, key, |fields| fields["assignee"] = person(id, name));
            }
        });
        for name in ["Alex", "Old name", "New name"] {
            assert_eq!(site.part(&format!("assignee = \"{name}\"")), name);
        }
        assert_eq!(site.part("assignee = 7"), "7");
        assert_eq!(site.keys("assignee = robin"), keys(["BELV-5"]));
        // Jira takes an account id in capitals too, so this isn't someone without work items.
        let capitals = "5B10A2844C20165700EDE21A";
        assert_eq!(site.part(&format!("assignee = {capitals}")), capitals);
        // The test site has one person, so we don't know how Jira sorts several.
        assert_eq!(site.part("order by assignee"), "assignee");
        assert_eq!(site.keys("assignee = 3"), keys(["BELV-3", "BELV-4"]));
        assert_eq!(
            site.part("assignee = \"robin@example.com\""),
            "robin@example.com"
        );
    }

    /// Jira's answers, but other work items on the test site can be flagged.
    #[test]
    fn any_option_of_a_field_that_nobody_filled() {
        let site = Site::new();
        for jql in [
            "flagged = Nonsense",
            "NOT flagged = Nonsense",
            "flagged not in (Nonsense, EMPTY)",
        ] {
            assert_eq!(site.keys(jql), keys([]), "{jql}");
        }
        assert_eq!(site.found("flagged in (Nonsense, EMPTY)").len(), 38);

        let site = Site::with(|json| {
            edit(json, "BELV-1", |fields| {
                fields["customfield_10021"] = json!([{"id": "1", "value": "Impediment"}]);
            });
        });
        assert_eq!(site.part("flagged = Nonsense"), "Nonsense");
    }

    #[test]
    fn two_fields_with_one_name() {
        let site = Site::with(|json| {
            edit_reference(json, "field", "customfield_10042", |it| {
                it["json"]["clauseNames"] =
                    json!(["cf[10042]", "Story Points", "Story Points[Other]"]);
            });
        });
        assert_eq!(site.part("\"Story Points\" = 3"), "Story Points");
        assert_eq!(site.keys("\"Story Points[Number]\" = 3"), keys(["BTWS-1"]));
        assert_eq!(site.keys("\"Story Points[Other]\" = 3"), keys(["BELV-3"]));
    }

    #[test]
    fn translated_types_sort_only_when_it_makes_no_difference() {
        let site = Site::with(|json| {
            edit_reference(json, "work_type", "10008", |it| {
                it["name"] = "Aufgabe".into()
            });
        });
        assert_eq!(site.part("order by type"), "type");
    }

    #[test]
    fn subtask_without_its_parent_sorts_by_its_own_rank() {
        let order = |site: &Site| -> Vec<String> {
            let found = site.found("type = Sub-task or key = BTWO-9 order by Rank");
            found.iter().map(|it| it.key.to_string()).collect()
        };
        let mut site = Site::new();
        assert_eq!(order(&site)[..3], ["BTWO-10", "BTWO-11", "BTWO-9"]);
        site.store.remove_work_items(&[10137]).unwrap();
        site.reload();
        assert_eq!(order(&site)[..3], ["BTWO-9", "BTWO-10", "BTWO-11"]);
    }

    #[test]
    fn no_rank_comes_last_going_up() {
        let site = Site::with(|json| {
            edit(json, "BTWO-4", |fields| {
                fields["customfield_10019"] = Json::Null
            });
        });
        let found = site.found("order by Rank");
        assert_eq!(&*found.last().unwrap().key, "BTWO-4");
        assert_eq!(&*site.found("order by Rank desc")[0].key, "BTWO-4");
    }

    #[test]
    fn jira_content_never_in_debug() {
        let site = Site::new();
        let error = site.bind("assignee = Secret").err().unwrap();
        assert!(!format!("{error:?} {error}").contains("Secret"));
    }

    /// Run with `--release -- --ignored`.
    #[test]
    #[ignore = "measures time, so it needs a release build"]
    fn ten_thousand_in_time() {
        let site = Site::with(|json| {
            let some = json["items"].as_array().unwrap().clone();
            let all = (1..=10_000).map(|id: usize| {
                let mut item = some[id % some.len()].clone();
                item["id"] = id.into();
                item["key"] = format!("BTWO-{id}").into();
                item["fields"]["customfield_10019"] =
                    format!("0|i{:05}:", id * 7919 % 10_007).into();
                item
            });
            json["items"] = all.collect();
        });
        let jql = "project = BTWO AND (type != Epic OR labels = B02) AND status in (Done, \"To Do\", Backlog)
                   AND created > -30d AND assignee is not EMPTY ORDER BY Rank";
        let mut times: Vec<_> = (0..20)
            .map(|_| {
                let start = std::time::Instant::now();
                let found = site.found(jql);
                (start.elapsed(), found.len())
            })
            .collect();
        times.sort();
        let (time, found) = times[10];
        println!("found {found} in {time:?}");
        assert!(found > 1_000);
        assert!(time.as_millis() < 5, "{time:?}");
    }
}
