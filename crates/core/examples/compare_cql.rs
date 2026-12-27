//! Asks the test site and a copy of it the same CQL, and prints where the answers differ.
//! Only reads, through `scripts/test-jira.sh`. Prints the queries below and numbers, no content.
//!
//!     scripts/cargo.sh run -p jirst-core --example compare_cql

use std::{
    collections::{HashMap, HashSet},
    error::Error,
    process::Command,
    thread,
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc, Weekday};
use jirst_core::wiki::cql::{Answer, Area, Hit, Now, Page, Pages, What, answer, parse};
use serde_json::Value;

type Failed = Box<dyn Error + Send + Sync>;

/// How long Confluence's search can lag behind, with some to spare.
const LAG: i64 = 30;
/// What Confluence gives at most when texts come along.
const LIMIT: usize = 50;

const QUERIES: [&str; 60] = [
    "type = page",
    "type = page and space = C01",
    "space = C01",
    "space != C01",
    "space.type = personal",
    "space.type = global and type = page",
    "space.title ~ planning",
    "space.title ~ \"plan*\" and type = blogpost",
    "space in favouriteSpaces()",
    "space not in favouriteSpaces() and type = page",
    "space in (C01, B37) and type != page",
    "type = blogpost",
    "type = folder",
    "type in (folder, whiteboard, database, embed)",
    "type not in (page, comment, attachment, space)",
    "type = comment",
    "type = comment and space = C01",
    "type = attachment",
    "type = space",
    "subtype = live",
    "subtype != live and type = page",
    "label = c08",
    "label != c08 and type = page",
    "label in (c08, c01) and type = page",
    "type = page and label not in (c08, c01)",
    "creator = currentUser()",
    "creator != currentUser()",
    "owner = currentUser() and type = page",
    "contributor = currentUser() and type = page",
    "mention = currentUser()",
    "ancestor = 98495",
    "ancestor = 98495 and type = page",
    "ancestor != 98495 and type = page",
    "parent = 98495",
    "parent = 98495 and type = folder",
    "parent != 98495 and type = page",
    "id = 262340",
    "id != 262340 and type = page",
    "title = \"C01 many\"",
    "title in (\"C01 many\", \"c01 NODES\")",
    "title != \"C01 many\" and type = page",
    "title ~ many",
    "title ~ \"man*\"",
    "title !~ many and type = page",
    "title ~ \"c01 NOT many\" and type = page",
    "text ~ many",
    "text ~ \"many OR copy\" and type = page",
    "text ~ \"\\\"C01 many\\\"\"",
    "created = 2026-12-26",
    "created < 2026-12-26",
    "created >= \"2026-12-27 01:00\" and type = page",
    "created >= startOfWeek() and type = page",
    "created < startOfDay(\"-1d\")",
    "lastmodified > created",
    "lastmodified >= startOfMonth()",
    "lastmodified < now(\"-1d\") and type = page",
    "type = page order by title",
    "type = page order by created",
    "type = page order by id desc",
    "space = B37 or type = page and space = C01 and not title ~ many order by title desc",
];

fn get(path: &str) -> Result<Value, Failed> {
    let mut command = Command::new("scripts/test-jira.sh");
    let answer = command.args(["GET", path]).output()?;
    let answer: Value = serde_json::from_slice(&answer.stdout)?;
    Ok(answer)
}

/// Everything that a query finds, or `None` when Confluence refuses it.
fn ask(cql: &str, expand: &str) -> Result<Option<Vec<Value>>, Failed> {
    let query: String = url::form_urlencoded::byte_serialize(cql.as_bytes()).collect();
    let mut path = format!("/rest/api/search?limit={LIMIT}&expand={expand}&cql={query}");
    let mut all = Vec::new();
    loop {
        let mut answer = get(&format!("/wiki{path}"))?;
        let Some(results) = answer["results"].as_array_mut() else {
            // Anything else, such as too many requests, says nothing about the query.
            return match answer["statusCode"].as_u64() {
                Some(400) => Ok(None),
                code => Err(format!("no answer: {code:?}").into()),
            };
        };
        all.append(results);
        match answer["_links"]["next"].as_str() {
            Some(next) => path = next.trim_start_matches("/wiki").into(),
            None => return Ok(Some(all)),
        }
    }
}

struct Row {
    hit: Hit,
    space: u64,
    parent: Option<Option<u64>>,
    title: String,
    live: bool,
    made: Option<DateTime<Utc>>,
    made_by: Option<String>,
    changed: Option<DateTime<Utc>>,
    changed_by: Option<String>,
    owner: Option<String>,
    labels: Option<Vec<String>>,
    text: Option<String>,
    mentions: Option<Vec<String>>,
}

struct Copy {
    rows: Vec<Row>,
    spaces: Vec<Value>,
    starred: Vec<bool>,
    ids: HashMap<String, u64>,
}

fn number(value: &Value) -> Option<u64> {
    let text = value.as_str().map(|it| it.trim_start_matches("att"));
    value.as_u64().or_else(|| text?.parse().ok())
}

/// `spaces`: the ids of all spaces by their key, because the search leaves those out.
fn hit(result: &Value, spaces: &HashMap<String, u64>) -> Option<Hit> {
    let content = &result["content"];
    if let Some(kind) = content["type"].as_str() {
        let what = What::ALL.into_iter().find(|what| what.name() == kind)?;
        let id = number(&content["id"])?;
        return Some(Hit { what, id });
    }
    let id = *spaces.get(result["space"]["key"].as_str()?)?;
    let what = What::Space;
    Some(Hit { what, id })
}

fn row(result: &Value, spaces: &HashMap<String, u64>) -> Option<Row> {
    let hit = hit(result, spaces)?;
    let content = &result["content"];
    let text = |value: &Value| value.as_str().map(String::from);
    let time = |value: &Value| value.as_str()?.parse().ok();
    let (mut words, mut people) = (String::new(), Vec::new());
    let body = content["body"]["atlas_doc_format"]["value"].as_str();
    let body: Option<Value> = body.and_then(|body| serde_json::from_str(body).ok());
    if let Some(body) = &body {
        read(body, &mut words, &mut people);
    }
    let history = &content["history"];
    let is_space = hit.what == What::Space;
    let space = match is_space {
        true => hit.id,
        false => number(&content["space"]["id"])?,
    };
    let labels = content["metadata"]["labels"]["results"].as_array();
    Some(Row {
        hit,
        space,
        parent: content["ancestors"]
            .as_array()
            .map(|all| number(&all.last()?["id"])),
        title: text(&content["title"]).or(text(&result["space"]["name"]))?,
        live: content["subType"] == "live" || content["subtype"] == "live",
        made: time(&history["createdDate"]),
        made_by: text(&history["createdBy"]["accountId"]),
        changed: time(&content["version"]["when"]),
        changed_by: text(&content["version"]["by"]["accountId"]),
        owner: text(&history["ownedBy"]["accountId"]),
        labels: labels.map(|all| all.iter().filter_map(|it| text(&it["name"])).collect()),
        text: body.is_some().then_some(words),
        mentions: body.is_some().then_some(people),
    })
}

fn read(node: &Value, words: &mut String, people: &mut Vec<String>) {
    let attrs = &node["attrs"];
    match node["type"].as_str() {
        Some("text") => words.push_str(node["text"].as_str().unwrap_or_default()),
        Some("mention") => people.extend(attrs["id"].as_str().map(String::from)),
        Some("status") => words.push_str(attrs["text"].as_str().unwrap_or_default()),
        _ => {}
    }
    for child in node["content"].as_array().into_iter().flatten() {
        read(child, words, people);
    }
    if node["content"].is_array() {
        words.push('\n');
    }
}

impl Pages for Copy {
    fn pages(&self) -> Vec<Page<'_>> {
        self.rows
            .iter()
            .map(|row| Page {
                id: row.hit.id,
                what: row.hit.what,
                space: row.space,
                parent: row.parent,
                title: &row.title,
                live: row.live,
                made: row.made,
                made_by: row.made_by.as_deref(),
                changed: row.changed,
                changed_by: row.changed_by.as_deref(),
                owner: row.owner.as_deref(),
                labels: row.labels.as_deref(),
                starred: None,
                watched: None,
                mentions: row.mentions.as_deref(),
                has_text: row.text.is_some(),
            })
            .collect()
    }

    fn spaces(&self) -> Vec<Area<'_>> {
        let all = self.spaces.iter().zip(&self.starred);
        all.map(|(space, starred)| Area {
            id: number(&space["id"]).unwrap_or_default(),
            key: space["key"].as_str().unwrap_or_default(),
            title: space["name"].as_str().unwrap_or_default(),
            kind: space["type"].as_str().unwrap_or_default(),
            categories: None,
            starred: Some(*starred),
        })
        .collect()
    }

    fn has(&self, _: What) -> bool {
        true
    }

    fn text(&self, page: Hit) -> Option<String> {
        self.rows.iter().find(|row| row.hit == page)?.text.clone()
    }
}

fn copy(me: &str) -> Result<Copy, Failed> {
    let expand = "content.version,content.history.ownedBy,content.space,content.ancestors,\
                  content.metadata.labels,content.body.atlas_doc_format";
    let mut spaces = get("/wiki/api/v2/spaces?limit=250&status=current")?;
    let mine = get(&format!("/wiki/api/v2/spaces?limit=250&favorited-by={me}"))?;
    let mine: HashSet<_> = mine["results"]
        .as_array()
        .ok_or("no spaces")?
        .iter()
        .collect();
    let mine: HashSet<_> = mine
        .iter()
        .filter_map(|space| number(&space["id"]))
        .collect();
    let spaces: Vec<Value> = spaces["results"]
        .as_array_mut()
        .ok_or("no spaces")?
        .split_off(0);
    let starred = spaces
        .iter()
        .map(|it| number(&it["id"]).is_some_and(|id| mine.contains(&id)));
    let starred = starred.collect();
    let key = |it: &Value| Some((it["key"].as_str()?.to_string(), number(&it["id"])?));
    let ids: HashMap<_, _> = spaces.iter().filter_map(key).collect();
    let mut rows = Vec::new();
    for what in What::ALL {
        let found = ask(&format!("type = {}", what.name()), expand)?;
        rows.extend(
            found
                .ok_or("Confluence refuses a kind")?
                .iter()
                .filter_map(|it| row(it, &ids)),
        );
    }
    Ok(Copy {
        rows,
        spaces,
        starred,
        ids,
    })
}

fn main() -> Result<(), Failed> {
    let me = get("/rest/api/3/myself")?;
    let zone = me["timeZone"].as_str().ok_or("no time zone")?.parse()?;
    let me = me["accountId"].as_str().ok_or("no account")?.to_string();
    let mut copy_now = copy(&me)?;
    let newest = copy_now.rows.iter().filter_map(|row| row.changed).max();
    let quiet = newest
        .map_or(TimeDelta::MAX, |at| Utc::now() - at)
        .num_seconds();
    if quiet < LAG {
        println!("waiting for Confluence's search");
        thread::sleep(Duration::from_secs((LAG - quiet) as u64));
        copy_now = copy(&me)?;
    }
    let now = Now {
        at: Utc::now(),
        zone,
        me,
        week_start: Some(Weekday::Mon),
        space: None,
    };

    // Four at once stays below what Confluence allows.
    let part = QUERIES.len().div_ceil(4);
    let theirs: Vec<_> = thread::scope(|scope| {
        let parts = QUERIES.chunks(part).map(|queries| {
            scope.spawn(|| {
                queries
                    .iter()
                    .map(|query| ask(query, ""))
                    .collect::<Vec<_>>()
            })
        });
        let parts: Vec<_> = parts.collect();
        let answers = parts
            .into_iter()
            .flat_map(|part| part.join().expect("a thread"));
        answers.collect()
    });

    let (mut same, mut asked, mut wrong) = (0, 0, 0);
    for (query, theirs) in QUERIES.iter().zip(theirs) {
        let theirs: Option<Vec<Hit>> = theirs?.map(|all| {
            let hits = all.iter().filter_map(|it| hit(it, &copy_now.ids));
            hits.collect()
        });
        let ours = parse(query).ok().map(|cql| answer(&cql, &copy_now, &now));
        let set = |hits: &[Hit]| hits.iter().copied().collect::<HashSet<_>>();
        let result = match (ours, theirs) {
            (None, None) => Ok("refused by both".into()),
            (Some(Answer::Known(ours)), Some(theirs)) => {
                let right = if query.ends_with("by created") {
                    // Confluence sorts by whole seconds.
                    let second = |hit: &Hit| {
                        let row = copy_now.rows.iter().find(|row| row.hit == *hit)?;
                        row.made.map(|at| at.timestamp())
                    };
                    set(&ours) == set(&theirs)
                        && ours.iter().map(second).eq(theirs.iter().map(second))
                } else if query.contains(" order by ") {
                    ours == theirs
                } else {
                    set(&ours) == set(&theirs)
                };
                let (ours, theirs) = (ours.len(), theirs.len());
                match right {
                    true => Ok(format!("same, {ours}")),
                    false => Err(format!("DIFFERENT, {ours} here and {theirs} there")),
                }
            }
            (Some(Answer::Ask(ours)), Some(theirs)) => {
                asked += 1;
                let theirs = set(&theirs);
                let extra = ours.iter().filter(|hit| !theirs.contains(hit)).count();
                match extra {
                    0 => Ok(format!("asks, {} of {}", ours.len(), theirs.len())),
                    extra => Err(format!("asks, but {extra} ARE WRONG")),
                }
            }
            (None, Some(_)) => Err("ONLY REFUSED HERE".into()),
            (Some(_), None) => Err("ONLY REFUSED THERE".into()),
        };
        match &result {
            Ok(_) => same += 1,
            Err(_) => wrong += 1,
        }
        println!("{query}: {}", result.unwrap_or_else(|text| text));
    }
    println!("{same} right, of which {asked} ask Confluence, and {wrong} wrong");
    match wrong {
        0 => Ok(()),
        _ => Err("some answers are wrong".into()),
    }
}
