//! Work items in a page: the list of today, the old macros for a list, a count or a chart, and what
//! is left of gadgets. The answer comes from the local copy of Jira.

use serde_json::{Value, json};
use url::{Url, form_urlencoded};

use super::{About, Around, File, Group, Out, ParamKind as Is, Params, out::paragraph, param};
use crate::{
    adf::{Block, Inline, Macro, Marks},
    dashboards::{Content, Filled, GadgetKind, Here, KINDS, Setup, fill, setup_in},
    jql::{Clause, Names, Op, Query, Value as Said, parse},
    model::RefKind,
    query::run,
    reports::Source,
    site::SiteUrl,
    store::StoreError,
    sync::{chosen_spaces, is_copied},
};

/// Stands in the place of an app for a card with a list, which is no macro in the text.
pub(super) const LIST: &str = "jirst.work-items";
/// What Confluence calls a list out of Jira. Assets and Confluence have others.
const FROM_JIRA: &str = "d8b75300-dfda-4519-b6cd-e49abbd50401";
/// The columns that Confluence shows when nobody chose any.
const COLUMNS: &str =
    "type,key,summary,assignee,reporter,priority,status,resolution,created,updated,due";
/// What its form has to choose from.
const COLUMN_NAMES: &[(&str, &str)] = &[
    ("type", "Work type"),
    ("key", "Key"),
    ("summary", "Summary"),
    ("assignee", "Assignee"),
    ("reporter", "Reporter"),
    ("priority", "Priority"),
    ("status", "Status"),
    ("resolution", "Resolution"),
    ("created", "Created"),
    ("updated", "Updated"),
    ("due", "Due date"),
    ("labels", "Labels"),
    ("component", "Components"),
    ("fixversions", "Fix versions"),
    ("affectsversions", "Affects versions"),
];
/// How many rows Confluence shows, and how many Jirst has on one page of a list.
const ROWS: u16 = 20;
const MOST_ROWS: u16 = 50;

const FIELDS: &[(&str, &str)] = &[
    ("statuses", "Status"),
    ("allFixfor", "Fix version"),
    ("assignees", "Assignee"),
    ("priorities", "Priority"),
    ("components", "Component"),
    ("issuetype", "Work type"),
];

pub(super) const FILE: File = File {
    about: &[
        About {
            key: "jira",
            name: "Work items",
            group: Group::Data,
            params: &[
                param("jqlQuery", "Query", Is::Text)
                    .old(&["jql"])
                    .required(),
                param("key", "Work item", Is::Text),
                param("columns", "Columns", Is::Several(COLUMN_NAMES)).or(COLUMNS),
                param("columnIds", "Columns by id", Is::Text),
                param("maximumIssues", "Rows", Is::Number { most: Some(1000) }).or("20"),
                param("count", "Only how many", Is::Switch).or("false"),
                param("showSummary", "Show summary", Is::Switch).or("true"),
                param("server", "Site", Is::Text),
            ],
            // The list of today took its place in the browser, but Confluence still takes this one
            // and shows it the same. Tried on 2026-12-28.
            can_insert: true,
        },
        About {
            key: "jirachart",
            name: "Chart of work items",
            group: Group::Data,
            params: &[
                param("jql", "Query", Is::Text).required(),
                param(
                    "chartType",
                    "Chart",
                    Is::Choice(&[
                        ("pie", "Pie chart"),
                        ("createdvsresolved", "Created and resolved"),
                        ("twodimensional", "Two fields"),
                    ]),
                )
                .or("pie"),
                param("statType", "Field", Is::Choice(FIELDS)).or("statuses"),
                param("xstattype", "Field across", Is::Choice(FIELDS)).or("statuses"),
                param("ystattype", "Field down", Is::Choice(FIELDS)).or("assignees"),
                param("numberToShow", "Rows", Is::Number { most: None }).or("5"),
                param(
                    "periodName",
                    "Period",
                    Is::Choice(&[
                        ("hourly", "Hour"),
                        ("daily", "Day"),
                        ("weekly", "Week"),
                        ("monthly", "Month"),
                        ("quarterly", "Quarter"),
                        ("yearly", "Year"),
                    ]),
                )
                .or("daily"),
                param("daysprevious", "Days back", Is::Number { most: None }).or("30"),
                param("isCumulative", "Add up", Is::Switch).or("true"),
                param("showUnresolvedTrend", "Show open work items", Is::Switch).or("false"),
                param(
                    "versionLabel",
                    "Versions",
                    Is::Choice(&[
                        ("all", "All"),
                        ("major", "Only major ones"),
                        ("none", "None"),
                    ]),
                )
                .or("major"),
                param("server", "Site", Is::Text),
            ],
            can_insert: true,
        },
        About {
            key: "gadget",
            name: "Gadget",
            group: Group::Data,
            params: &[param("url", "Address", Is::Text)],
            can_insert: false,
        },
    ],
    work_out,
};

/// Work items that a page asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkAsked {
    One {
        key: String,
        with_summary: bool,
    },
    Count {
        jql: String,
    },
    List {
        jql: String,
        /// By name or id, as they are in the page.
        columns: Vec<String>,
        rows: u16,
        /// Confluence can't work this one out either, so a column that nobody knows is left out.
        is_card: bool,
    },
    Chart {
        kind: &'static str,
        /// With Jira's names for the parts of a gadget.
        chosen: Value,
        jql: String,
    },
}

/// The answer.
pub enum Work {
    /// One work item or a number, which fit in a line.
    Text(Vec<Block>),
    Gadget {
        kind: &'static GadgetKind,
        setup: Box<Setup>,
        content: Box<Content>,
    },
}

/// Whether a macro is about work items, so that news from Jira changes it.
pub fn is_about_work(it: &Macro) -> bool {
    it.app == LIST
        || super::links::is_item(it)
        || it.app == super::CORE && matches!(&*it.key, "jira" | "jirachart")
}

/// Whether it is a list of today. Confluence can't say what is in one, only its own page can.
pub fn is_work_list(it: &Macro) -> bool {
    it.app == LIST
}

/// A card with a list of work items as a macro. `None` for any other card.
pub fn list_of(url: Option<&str>, source: &Value) -> Option<Macro> {
    let is_ours = source["id"] == FROM_JIRA && source["parameters"].is_object();
    let attrs = json!({
        "extensionType": LIST,
        "extensionKey": LIST,
        "parameters": {"macroMetadata": {"title": "Work items"}, "url": url, "source": source},
    });
    is_ours.then(|| Macro::of(&attrs))
}

pub(super) fn of_card(it: &Macro, site: &SiteUrl) -> Out {
    let raw = &it.params.raw;
    let url = raw["url"].as_str().and_then(|url| Url::parse(url).ok());
    // Without an address it can only be this one.
    if url
        .as_ref()
        .is_some_and(|url| url.host_str() != Some(site.host()))
    {
        return Out::Ask;
    }
    let of = &raw["source"]["parameters"];
    let by_filter = || {
        let id = of["filter"].as_str().filter(|it| is_number(it))?;
        Some(format!("filter = {id}"))
    };
    let in_url = || {
        let mut pairs = url.as_ref()?.query_pairs();
        pairs.find(|(name, _)| name == "jql").map(|it| it.1.into())
    };
    let jql = of["jql"].as_str().map(String::from);
    let Some(jql) = jql.or_else(by_filter).or_else(in_url) else {
        return Out::Ask;
    };
    let views = raw["source"]["views"].as_array().into_iter().flatten();
    let mut tables = views.filter(|it| it["type"] == "table");
    let columns = tables.next().map(|it| &it["properties"]["columns"]);
    let columns = columns.and_then(Value::as_array).into_iter().flatten();
    let columns: Vec<_> = columns
        .filter_map(|it| it["key"].as_str().map(String::from))
        .collect();
    Out::Work(WorkAsked::List {
        jql,
        columns: match columns.is_empty() {
            true => split(COLUMNS),
            false => columns,
        },
        rows: ROWS,
        is_card: true,
    })
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|it| it.is_ascii_digit())
}

fn split(text: &str) -> Vec<String> {
    let parts = text.split(',').map(str::trim).filter(|it| !it.is_empty());
    parts.map(String::from).collect()
}

/// Older pages have the query as it is in an address, where a space never is itself. With only a
/// plus and quotes, as in `text~"c++"`, it is just short.
fn decoded(jql: &str) -> String {
    let mut parts = jql.as_bytes().windows(3);
    let has_code = parts.any(|it| it[0] == b'%' && it[1..].iter().all(u8::is_ascii_hexdigit));
    let has_plus = jql.contains('+') && !jql.contains(['"', '\'']);
    let is_encoded = !jql.contains(' ') && (has_code || has_plus);
    if !is_encoded {
        return jql.into();
    }
    let pairs = format!("q={}", jql.replace('&', "%26"));
    let mut pairs = form_urlencoded::parse(pairs.as_bytes());
    pairs.next().map_or_else(|| jql.into(), |it| it.1.into())
}

/// The site that Confluence is on is called this, whatever it is called itself.
fn is_other_site(params: &Params) -> bool {
    let server = params.chosen("server");
    server.is_some_and(|it| !it.eq_ignore_ascii_case("system jira"))
}

fn work_out(it: &Macro, params: &Params, _: &Around) -> Result<Out, StoreError> {
    if it.key == "gadget" {
        return Ok(Out::Gadget(gadget(params.get("url")).into()));
    }
    if is_other_site(params) {
        return Ok(Out::Ask);
    }
    Ok(match &*it.key {
        "jira" => list(params),
        _ => chart(it, params),
    })
}

fn list(params: &Params) -> Out {
    if let Some(key) = params.chosen("key") {
        return Out::Work(WorkAsked::One {
            key: key.to_uppercase(),
            with_summary: params.is_on("showSummary"),
        });
    }
    let Some(jql) = params.chosen("jqlQuery").map(decoded) else {
        return Out::Ask;
    };
    if params.is_on("count") {
        return Out::Work(WorkAsked::Count { jql });
    }
    let by_id = params.chosen("columnIds");
    let rows = params.number("maximumIssues").unwrap_or(ROWS.into());
    Out::Work(WorkAsked::List {
        jql,
        columns: split(by_id.unwrap_or_else(|| params.get("columns"))),
        rows: rows.min(MOST_ROWS.into()) as u16,
        is_card: false,
    })
}

fn chart(it: &Macro, params: &Params) -> Out {
    let kind = match params.get("chartType") {
        "pie" => "pie-chart-gadget",
        "createdvsresolved" => "created-vs-resolved-issues-chart-gadget",
        "twodimensional" => "two-dimensional-stats-gadget",
        _ => return Out::Ask,
    };
    let Some(jql) = params.chosen("jql").map(decoded) else {
        return Out::Ask;
    };
    let about = FILE.about.iter().find(|about| about.key == it.key);
    let names = about.into_iter().flat_map(|it| it.params);
    let chosen = names.filter(|it| !["jql", "server", "chartType"].contains(&it.name));
    let chosen = chosen.map(|it| (it.name.to_string(), Value::from(params.get(it.name))));
    Out::Work(WorkAsked::Chart {
        kind,
        chosen: Value::Object(chosen.collect()),
        jql,
    })
}

/// The name of the gadget with this address.
fn gadget(url: &str) -> &'static str {
    let known = KINDS.iter().find(|it| url.contains(it.id));
    known.map_or("Gadget", |it| it.name)
}

impl WorkAsked {
    pub(super) fn name(&self) -> &'static str {
        match self {
            WorkAsked::One { .. } => "Work item",
            WorkAsked::Chart { .. } => "Chart of work items",
            WorkAsked::Count { .. } | WorkAsked::List { .. } => "Work items",
        }
    }

    /// Without the copy of Jira, so nothing about what it finds.
    pub(super) fn plain(&self) -> Block {
        match self {
            WorkAsked::One { key, .. } => paragraph(key),
            WorkAsked::Count { jql }
            | WorkAsked::List { jql, .. }
            | WorkAsked::Chart { jql, .. } => paragraph(&format!("{}: {jql}", self.name())),
        }
    }

    /// Reads the copy of Jira. `None` when only Jira itself can tell, or when this person can't see
    /// what it is about: the copy doesn't know which.
    pub fn answer(&self, here: Here, site: &SiteUrl) -> Result<Option<Work>, StoreError> {
        let (kind, mut setup, jql) = match self {
            WorkAsked::One { key, with_summary } => {
                let Some(item) = here.index.by_key(key) else {
                    return Ok(None);
                };
                let url = format!("{site}/browse/{}", item.key);
                let line = match with_summary {
                    // The screen puts its summary and status in the place of the address.
                    true => Inline::Link { url },
                    false => link(&item.key, url),
                };
                return Ok(Some(Work::Text(vec![Block::paragraph(vec![line])])));
            }
            WorkAsked::Count { jql } => {
                let Some(query) = within_reach(jql, &here)? else {
                    return Ok(None);
                };
                let Ok(found) = run(&query, here.names, here.index, here.now) else {
                    return Ok(None);
                };
                let words = match found.ids.len() {
                    1 => "1 work item".into(),
                    count => format!("{} work items", super::written(count as f64, None)),
                };
                let query: String = form_urlencoded::byte_serialize(jql.as_bytes()).collect();
                let line = link(&words, format!("{site}/issues/?jql={query}"));
                return Ok(Some(Work::Text(vec![Block::paragraph(vec![line])])));
            }
            WorkAsked::List {
                jql,
                columns,
                rows,
                is_card,
            } => {
                let ids = columns.iter().map(|it| column(it, here.names));
                let ids: Vec<_> = ids.collect();
                if !is_card && ids.contains(&None) {
                    return Ok(None);
                }
                let setup = Setup {
                    columns: Some(ids.into_iter().flatten().collect()),
                    number: Some(*rows),
                    ..Setup::default()
                };
                ("filter-results-gadget", setup, jql)
            }
            WorkAsked::Chart { kind, chosen, jql } => {
                let known = kind_of(kind).and_then(|it| setup_in(it, chosen, here.names));
                let Some(setup) = known else {
                    return Ok(None);
                };
                (*kind, setup, jql)
            }
        };
        let is_here = match within_reach(jql, &here)? {
            Some(query) => run(&query, here.names, here.index, here.now).is_ok(),
            None => false,
        };
        let Some(kind) = kind_of(kind).filter(|_| is_here) else {
            return Ok(None);
        };
        setup.source = Some(Source::Jql(jql.clone()));
        let mut content = fill(kind, &setup, here)?;
        // Everything that it is about is here.
        content.only_copied_spaces = false;
        Ok(match content.filled {
            Filled::Problem(_) => None,
            _ => Some(Work::Gadget {
                kind,
                setup: Box::new(setup),
                content: Box::new(content),
            }),
        })
    }
}

fn kind_of(id: &str) -> Option<&'static GadgetKind> {
    KINDS.iter().find(|it| it.id == id)
}

fn link(words: &str, url: String) -> Inline {
    Inline::Text {
        text: words.into(),
        marks: Marks {
            link: Some(url),
            ..Marks::default()
        },
    }
}

/// The id of the field that a macro calls this.
fn column(name: &str, names: &Names) -> Option<String> {
    let id = match &*name.to_lowercase() {
        "key" => "issuekey",
        "type" => "issuetype",
        "due" => "duedate",
        "fixversion" | "fixversions" => "fixVersions",
        "affectsversion" | "affectsversions" => "versions",
        "resolved" => "resolutiondate",
        "component" => "components",
        _ => name,
    };
    if names.thing(RefKind::Field, id).is_some() {
        return Some(id.into());
    }
    names.field_called(name).map(|it| it.to_string())
}

/// The query, when all that it can find is in the copy. When someone copies only some spaces, that
/// is only so for a query about those.
fn within_reach(jql: &str, here: &Here) -> Result<Option<Query>, StoreError> {
    let Ok(query) = parse(jql) else {
        return Ok(None);
    };
    // Until then every count is too low.
    if !is_copied(here.store)? {
        return Ok(None);
    }
    let Some(copied) = chosen_spaces(here.store)? else {
        return Ok(Some(query));
    };
    let clauses = match &query.clause {
        Some(Clause::And(all)) => &all[..],
        Some(one) => std::slice::from_ref(one),
        None => &[],
    };
    let has_space = |value: &Said| {
        let (Said::Word(text) | Said::Quoted(text)) = value else {
            return false;
        };
        let mut spaces = here.names.things(RefKind::Space);
        let space = spaces.find(|(id, json)| {
            let same = |it: &Value| it.as_str().is_some_and(|it| it.eq_ignore_ascii_case(text));
            *id == text || same(&json["key"]) || same(&json["name"])
        });
        space.is_some_and(|(id, _)| copied.iter().any(|it| *it == *id))
    };
    let is_limit = |clause: &Clause| match clause {
        Clause::Term {
            field,
            op: Op::Equal | Op::In,
            value,
        } if ["project", "space"].contains(&&*field.to_lowercase()) => match value {
            Said::List(all) => !all.is_empty() && all.iter().all(has_space),
            one => has_space(one),
        },
        _ => false,
    };
    let is_here = clauses.iter().any(is_limit);
    Ok(is_here.then_some(query))
}

#[cfg(test)]
mod tests {
    use chrono::Weekday;

    use super::*;
    use crate::{dashboards::Shared, jql::tests::Site, reports::Days, sync::choose_spaces};

    const CORE: &str = super::super::CORE;

    fn asks(key: &str, params: &[(&str, &str)]) -> Out {
        let params = params
            .iter()
            .map(|(name, value)| (name.to_string(), json!({"value": value})));
        let params: serde_json::Map<String, Value> = params.collect();
        let it = Macro::of(&json!({"extensionType": CORE, "extensionKey": key,
            "parameters": {"macroParams": params}}));
        let about = FILE.about.iter().find(|it| it.key == key).unwrap();
        let params = Params::new(&it, about);
        match key {
            _ if is_other_site(&params) => Out::Ask,
            "jira" => list(&params),
            "gadget" => Out::Gadget(gadget(params.get("url")).into()),
            _ => chart(&it, &params),
        }
    }

    fn answer(site: &Site, out: &Out) -> Option<Work> {
        let days = Days {
            zone: site.names.zone(),
            off: vec![Weekday::Sat, Weekday::Sun],
        };
        let (refused, shared) = (Default::default(), Shared::default());
        let here = Here {
            store: &site.store,
            index: &site.index,
            names: &site.names,
            days: &days,
            now: site.now,
            refused: &refused,
            shared: &shared,
        };
        let Out::Work(asked) = out else {
            return None;
        };
        asked
            .answer(here, &SiteUrl::parse("example").unwrap())
            .unwrap()
    }

    fn ask(site: &Site, key: &str, params: &[(&str, &str)]) -> Option<Work> {
        answer(site, &asks(key, params))
    }

    fn copied() -> Site {
        let site = Site::new();
        done(site)
    }

    fn done(mut site: Site) -> Site {
        site.store
            .set_setting(crate::sync::FIRST_COPY_DONE, "true")
            .unwrap();
        site
    }

    /// The words of a line, and where it goes.
    fn line(work: Option<Work>) -> (String, String) {
        let Some(Work::Text(blocks)) = work else {
            panic!("no line");
        };
        match &blocks[..] {
            [Block::Paragraph { text, .. }] => match &text[..] {
                [Inline::Text { text, marks }] => (text.clone(), marks.link.clone().unwrap()),
                [Inline::Link { url }] => (String::new(), url.clone()),
                _ => panic!("another line"),
            },
            _ => panic!("another block"),
        }
    }

    /// The keys of a list and its columns.
    fn listed(site: &Site, work: Option<Work>) -> (Vec<String>, Vec<String>, usize) {
        let Some(Work::Gadget { content, .. }) = work else {
            panic!("no list");
        };
        let Filled::Table {
            results,
            rows,
            columns,
        } = content.filled
        else {
            panic!("no table");
        };
        let keys = results.ids.iter();
        let keys = keys.map(|id| site.index.item(*id).unwrap().key.to_string());
        (keys.collect(), columns, rows)
    }

    #[test]
    fn jql_with_current_user() {
        let site = copied();
        let jql = "assignee = currentUser() order by key";
        let work = ask(
            &site,
            "jira",
            &[("jqlQuery", jql), ("columns", "key,due,Status")],
        );
        let (keys, columns, rows) = listed(&site, work);
        assert!(!keys.is_empty());
        let found: std::collections::BTreeSet<_> = keys.into_iter().collect();
        assert_eq!(found, site.keys("assignee = currentUser()"));
        assert_eq!(columns, ["issuekey", "duedate", "status"]);
        assert_eq!(rows, 20);
        // More than Confluence would show is on the next page.
        let all = [
            ("jqlQuery", "order by key"),
            ("columns", "key"),
            ("maximumIssues", "5"),
        ];
        let (keys, _, rows) = listed(&site, ask(&site, "jira", &all));
        assert_eq!((keys.len(), rows), (38, 5));
    }

    #[test]
    fn a_count_and_one() {
        let site = copied();
        let params = [("jqlQuery", "project%20%3D%20BELV"), ("count", "true")];
        let (words, url) = line(ask(&site, "jira", &params));
        assert_eq!(words, "20 work items");
        assert_eq!(
            url,
            "https://example.atlassian.net/issues/?jql=project+%3D+BELV"
        );
        let one = [("key", "belv-1")];
        assert_eq!(
            line(ask(&site, "jira", &one)).1,
            "https://example.atlassian.net/browse/BELV-1"
        );
        let one = [("key", "BELV-1"), ("showSummary", "false")];
        assert_eq!(line(ask(&site, "jira", &one)).0, "BELV-1");
    }

    #[test]
    fn jira_space_you_cant_see() {
        let mut site = done(Site::with(|json| {
            let all = json["references"]["space"].as_array_mut().unwrap();
            all.retain(|it| it["json"]["key"] != "BELV");
            let items = json["items"].as_array_mut().unwrap();
            items.retain(|it| !it["key"].as_str().unwrap().starts_with("BELV-"));
        }));
        let all: [(&str, &[(&str, &str)]); 5] = [
            (
                "jira",
                &[("jqlQuery", "project = BELV"), ("columns", "key")],
            ),
            ("jira", &[("jqlQuery", "project = BELV"), ("count", "true")]),
            ("jira", &[("key", "BELV-1")]),
            ("jirachart", &[("jql", "project = BELV")]),
            (
                "jirachart",
                &[
                    ("jql", "project = BELV"),
                    ("chartType", "createdvsresolved"),
                ],
            ),
        ];
        for (key, params) in all {
            assert!(ask(&site, key, params).is_none(), "{key} {params:?}");
        }
        // It is on the site, and someone doesn't copy it.
        site = copied();
        choose_spaces(&mut site.store, &["BTWO".into()]).unwrap();
        site.reload();
        for (key, params) in all.iter().filter(|it| it.1[0].0 != "key") {
            assert!(ask(&site, key, params).is_none(), "{key} {params:?}");
        }
        let count = |jql: &str| ask(&site, "jira", &[("jqlQuery", jql), ("count", "true")]);
        assert!(count("assignee = currentUser()").is_none());
        assert!(count("project in (BTWO, BELV)").is_none());
        assert!(count("project = BTWO or project = BELV").is_none());
        assert_eq!(
            line(count("project = btwo and type is not empty")).0,
            "11 work items"
        );
    }

    #[test]
    fn charts_of_work() {
        let site = copied();
        let jql = ("jql", "project = BELV");
        let kinds: [(&[(&str, &str)], bool); 6] = [
            (&[jql], true),
            (&[jql, ("statType", "priorities")], true),
            (
                &[
                    jql,
                    ("chartType", "twodimensional"),
                    ("ystattype", "issuetype"),
                ],
                true,
            ),
            (
                &[
                    jql,
                    ("chartType", "createdvsresolved"),
                    ("periodName", "weekly"),
                ],
                true,
            ),
            // Another field than Jirst can count by, and a chart that it doesn't know.
            (&[jql, ("statType", "mood")], false),
            (&[jql, ("chartType", "radar")], false),
        ];
        for (params, is_here) in kinds {
            assert_eq!(
                ask(&site, "jirachart", params).is_some(),
                is_here,
                "{params:?}"
            );
        }
        let Some(Work::Gadget { content, .. }) = ask(&site, "jirachart", &[jql]) else {
            panic!("no chart");
        };
        assert!(matches!(content.filled, Filled::Slices { total: 20, .. }));
    }

    #[test]
    fn goes_to_confluence() {
        let site = copied();
        for params in [
            &[("jqlQuery", "project = BELV"), ("server", "Partner Jira")][..],
            &[("jqlQuery", "project = BELV"), ("server", "Jira")],
            &[("jqlQuery", "assignee in membersOf(a)")],
            &[("jqlQuery", "project = BELV and (")],
            &[("jqlQuery", "project = BELV"), ("columns", "key,mood")],
            &[],
        ] {
            assert!(ask(&site, "jira", params).is_none(), "{params:?}");
        }
        // Halfway through the first copy, a count would be too low.
        assert!(ask(&Site::new(), "jira", &[("jqlQuery", "project = BELV")]).is_none());
        // A filter is known here.
        assert!(ask(&site, "jira", &[("jqlQuery", "filter = 10015")]).is_some());
        assert_eq!(
            gadget("rest/gadgets/1.0/g/a:activitystream-gadget/x.xml"),
            "Activity stream"
        );
        assert_eq!(gadget("https://example.com/own.xml"), "Gadget");
    }

    #[test]
    fn queries_from_an_address() {
        assert_eq!(decoded("project+%3D+AB"), "project = AB");
        assert_eq!(decoded("text%7E%22c%2B%2B%22"), "text~\"c++\"");
        assert_eq!(decoded("project%20%3D%20'AB'"), "project = 'AB'");
        assert_eq!(
            decoded("project=AB+order+by+key"),
            "project=AB order by key"
        );
        for jql in ["text~\"c++\"", "project = AB", "text ~ '50%'", "text~'c++'"] {
            assert_eq!(decoded(jql), jql);
        }
    }

    #[test]
    fn lists_of_today() {
        let site = copied();
        let own = SiteUrl::parse("example").unwrap();
        let source = |id: &str, columns: Value| {
            json!({"id": id, "parameters": {"cloudId": "x", "jql": "project = BTWO order by key"},
                "views": [{"type": "table", "properties": {"columns": columns}}]})
        };
        let columns = json!([{"key": "key"}, {"key": "type"}, {"key": "mood"}]);
        let ours = source(FROM_JIRA, columns.clone());
        let url = "https://example.atlassian.net/issues/?jql=project+%3D+BTWO";
        let card = list_of(Some(url), &ours).unwrap();
        assert!(is_about_work(&card));
        let (keys, columns_of, _) = listed(&site, answer(&site, &of_card(&card, &own)));
        assert_eq!(keys.len(), 11);
        assert_eq!(columns_of, ["issuekey", "issuetype"]);
        // Another site is not in the copy, and another kind of list isn't about work.
        let other = list_of(Some("https://other.atlassian.net/issues/"), &ours).unwrap();
        assert!(matches!(of_card(&other, &own), Out::Ask));
        assert!(list_of(Some(url), &source("assets", columns)).is_none());
    }
}
