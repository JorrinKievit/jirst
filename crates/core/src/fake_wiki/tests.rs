//! What the fake does, next to what the test site did. The recordings have each request with its
//! answer; `scripts/record-wiki.py` makes them again.

use std::{collections::HashMap, time::Duration};

use serde_json::{Value, json};

use super::{
    ACCOUNT_ID, Ask, FakeWiki, OTHER_ID, Plan, Trouble,
    pages::{doc, id_in},
    person,
};
use crate::api::ApiError;

const PAGES: &str = "/wiki/api/v2/pages";

/// Sends every request of a recording, and compares the answers.
fn replay(recording: &str) {
    let wiki = FakeWiki::start();
    let space = wiki.space("C01", "C01 planning");
    let home = wiki.state().spaces[&space].home;
    if recording.contains("keys=B37") {
        wiki.space("B37", "B37 other");
    }
    // What the test site had already.
    let old = wiki.page(space, "Old", doc(&["alpha"]));
    wiki.comment(old, "older");
    wiki.inline_comment(old, "alpha", "older");
    wiki.search_lags(Duration::from_secs(20));
    let (_, name, mail) = person(ACCOUNT_ID);
    let site = wiki.state().address.clone();
    let mut names: HashMap<String, String> = [
        ("site", site),
        ("me", ACCOUNT_ID.into()),
        ("name", name.into()),
        ("mail", mail.into()),
        ("space", space.to_string()),
        ("home", home.to_string()),
    ]
    .map(|(name, it)| (name.into(), it))
    .into();
    if recording.contains("{other}") {
        let other = wiki.space("B37", "Other");
        let home = wiki.state().spaces[&other].home;
        names.insert("other".into(), other.to_string());
        names.insert("other home".into(), home.to_string());
    }
    let steps: Vec<Value> = serde_json::from_str(recording).unwrap();
    assert!(!steps.is_empty());
    for (n, step) in steps.iter().enumerate() {
        let line = fill(step["send"].as_str().unwrap(), &names);
        let (method, address) = line.split_once(' ').unwrap();
        let mut ask = Ask::new(method, address);
        ask.who = (step["login"] != "dead").then(|| ACCOUNT_ID.into());
        // As curl sends it: without a body it has no kind either.
        ask.safe = step.get("body").is_some();
        let body = texts(&step["body"], &names);
        match body.get("file") {
            Some(file) => {
                let content = file[1].as_str().unwrap();
                let content = match content.strip_prefix("base64:") {
                    Some(it) => {
                        base64::Engine::decode(&base64::prelude::BASE64_STANDARD, it).unwrap()
                    }
                    None => content.into(),
                };
                ask.file = Some((file[0].as_str().unwrap().into(), content));
            }
            None => ask.body = body,
        }
        let mut answer = wiki.state().act(&ask);
        let is_there = |it: &Value| {
            it["finished"] == true || it["results"][0].is_object() || it["status"] == "COMPLETED"
        };
        if step.get("wait").is_some() && !is_there(&answer.1) {
            wiki.wait(Duration::from_secs(30));
            answer = wiki.state().act(&ask);
        }
        let (status, answer) = answer;
        let place = format!("step {n}, {line}");
        assert_eq!(json!(status), step["status"], "{place}: {answer}");
        if status < 300 {
            for (name, path) in step["keep"].as_object().into_iter().flatten() {
                let kept = answer.pointer(path.as_str().unwrap()).expect(&place);
                let kept = kept.as_str().map_or_else(|| kept.to_string(), String::from);
                names.insert(name.clone(), kept);
            }
        }
        if step.get("only").is_some() {
            for (path, wanted) in step["answer"].as_object().unwrap() {
                let made = answer.pointer(path).unwrap_or(&Value::Null);
                same(wanted, made, &names, &format!("{place} {path}"));
            }
        } else if status != 302 {
            same(&step["answer"], &answer, &names, &place);
        }
    }
}

fn fill(text: &str, names: &HashMap<String, String>) -> String {
    let mut text = text.to_string();
    for (name, it) in names {
        text = text.replace(&format!("{{{name}}}"), it);
    }
    text
}

/// A body as it goes out: `{"adf": [..]}` is a text.
fn texts(body: &Value, names: &HashMap<String, String>) -> Value {
    match body {
        Value::String(text) => json!(fill(text, names)),
        Value::Array(all) => all.iter().map(|it| texts(it, names)).collect(),
        Value::Object(all) if all.contains_key("adf") => {
            let doc = json!({"type": "doc", "version": 1, "content": texts(&all["adf"], names)});
            json!({"representation": "atlas_doc_format", "value": doc.to_string()})
        }
        Value::Object(all) => {
            let all = all
                .iter()
                .map(|(name, it)| (name.clone(), texts(it, names)));
            Value::Object(all.collect())
        }
        other => other.clone(),
    }
}

/// Everything that was recorded is there, and nothing else. A `*` is something that differs each
/// time.
fn same(wanted: &Value, made: &Value, names: &HashMap<String, String>, place: &str) {
    match (wanted, made) {
        (Value::String(wanted), _) if wanted == "*" => assert!(!made.is_null(), "{place}"),
        (Value::Object(_), Value::String(text)) => {
            // A text, which is JSON in JSON.
            same(
                wanted,
                &serde_json::from_str(text).expect(place),
                names,
                place,
            );
        }
        (Value::Object(wanted), Value::Object(made)) => {
            for (name, it) in wanted {
                let made = made.get(name);
                let place = format!("{place} .{name}");
                same(
                    it,
                    made.unwrap_or_else(|| panic!("{place} isn't there")),
                    names,
                    &place,
                );
            }
            // The recorder leaves these out.
            let left_out = ["by", "extensions", "_parentId"];
            for name in made.keys().filter(|it| !left_out.contains(&&***it)) {
                assert!(
                    wanted.contains_key(name),
                    "{place} has {name}, unlike the real one"
                );
            }
        }
        (Value::Array(wanted), Value::Array(all)) => {
            assert_eq!(wanted.len(), all.len(), "{place}: {made}");
            for (n, (wanted, made)) in wanted.iter().zip(all).enumerate() {
                same(wanted, made, names, &format!("{place} [{n}]"));
            }
        }
        (Value::String(wanted), Value::String(made)) => {
            let wanted = fill(wanted, names);
            let parts: Vec<_> = wanted.split('*').collect();
            let mut rest = made.as_str();
            let fits = parts.iter().enumerate().all(|(n, part)| {
                let at = if n == 0 {
                    rest.starts_with(part).then_some(0)
                } else {
                    rest.find(part)
                };
                at.map(|at| rest = &rest[at + part.len()..]).is_some()
            });
            let is_whole = rest.is_empty() || wanted.ends_with('*');
            assert!(fits && is_whole, "{place}: {wanted} and {made}");
        }
        // The old API has some ids as numbers.
        (Value::String(wanted), Value::Number(made)) => {
            assert_eq!(fill(wanted, names), made.to_string(), "{place}");
        }
        _ => assert_eq!(wanted, made, "{place}"),
    }
}

macro_rules! recorded {
    ($($name:ident)*) => {$(
        #[test]
        fn $name() {
            replay(include_str!(concat!("recorded/", stringify!($name), ".json")));
        }
    )*};
}

// 409, 200 without a new version, 400 for a title: `versions`. An unknown node, what gets dropped,
// tables: `saving`. A label and a move leave the order alone, a dead login: `lists`. Resolving
// leaves the place, and the marks of new comments: `comments`. A file with another name or page, and one in the trash: `page_files`. Which words those are: `counting`. Macros worked out: `convert`.
recorded!(versions creating saving edges parents trash drafts blogs comments counting files tree moving copies around changes lists sync convert databases spaces views page_files);

/// Someone's own site with a page. Gives both ids.
fn site() -> (FakeWiki, u64, u64) {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    let page = wiki.page(space, "Quotes", doc(&["alpha beta"]));
    (wiki, space, page)
}

fn get(wiki: &FakeWiki, address: &str) -> Value {
    let (status, answer) = wiki.send(&format!("GET {address}"), Value::Null);
    assert_eq!(status, 200, "{answer}");
    answer
}

fn titles(answer: &Value) -> Vec<&str> {
    let all = answer["results"].as_array().unwrap().iter();
    all.map(|it| it["title"].as_str().unwrap()).collect()
}

/// For a list by id, which says nothing about time.
fn sorted(answer: &Value) -> Vec<&str> {
    let mut all = titles(answer);
    all.sort();
    all
}

fn text_of(paragraph: &str, number: u64) -> Value {
    json!({"status": "current", "title": "Quotes", "version": {"number": number},
        "body": {"representation": "atlas_doc_format", "value": doc(&[paragraph]).to_string()}})
}

fn put(wiki: &FakeWiki, page: u64, body: &Value) -> Result<Value, (ApiError, bool)> {
    let path = format!("{PAGES}/{page}");
    let done = wiki
        .client()
        .change(ureq::http::Method::PUT, &path, Some(body));
    done.map_err(|failed| (failed.error, failed.may_have_arrived))
}

/// The documentation: a person has one of the two, and nobody locks themselves out unasked.
#[test]
fn restrictions() {
    let (wiki, _, page) = site();
    wiki.plan(Plan::Paid);
    let kim = wiki.other_person();
    let state = format!("PUT {PAGES}/{page}/restriction-state");
    let list = format!("{PAGES}/{page}/permissions");
    let one = |operation: &str, who: &str| {
        json!({"permissions": [{"operation": operation,
            "principals": [{"principalType": "user", "principalId": who}]}]})
    };

    // Kim isn't on the list, and would lock themselves out.
    let view = json!({"state": "VIEW_RESTRICTED"});
    let (status, answer) = kim.send(&state, view.clone());
    assert_eq!(status, 400);
    let why = answer["errors"][0]["title"].as_str().unwrap();
    assert!(why.starts_with("This change would remove your own edit access"));
    assert_eq!(
        get(&kim, &format!("{PAGES}/{page}/restriction-state"))["state"],
        "OPEN"
    );

    assert_eq!(wiki.send(&state, view).0, 200);
    let hidden = kim.send(&format!("GET {PAGES}/{page}"), Value::Null);
    assert_eq!(hidden.0, 404);
    assert_eq!(titles(&get(&kim, PAGES)), ["Team Home"]);
    assert_eq!(sorted(&get(&wiki, PAGES)), ["Quotes", "Team Home"]);

    // First they can change it, then only read it.
    for (operation, status) in [("update", 200), ("read", 404)] {
        assert_eq!(
            wiki.send(&format!("POST {list}"), one(operation, OTHER_ID))
                .0,
            200
        );
        let answer = get(
            &wiki,
            &format!("{list}?principal-type=user&principal-id={OTHER_ID}"),
        );
        assert_eq!(answer["results"].as_array().unwrap().len(), 1);
        assert_eq!(answer["results"][0]["operation"], operation);
        let number = get(&kim, &format!("{PAGES}/{page}"))["version"]["number"]
            .as_u64()
            .unwrap();
        let body = text_of(operation, number + 1);
        assert_eq!(kim.send(&format!("PUT {PAGES}/{page}"), body).0, status);
    }

    // Taking oneself off the list, in each way.
    for (method, body) in [
        ("PUT", one("update", OTHER_ID)),
        ("POST", one("read", ACCOUNT_ID)),
    ] {
        assert_eq!(
            wiki.send(&format!("{method} {list}"), body).0,
            400,
            "{method}"
        );
    }
    let own = format!("DELETE {list}?principal-type=user&principal-id={ACCOUNT_ID}");
    assert_eq!(wiki.send(&own, Value::Null).0, 400);
    assert_eq!(
        wiki.send(&format!("{own}&allow-self-lockout=true"), Value::Null)
            .0,
        204
    );
    assert_eq!(
        wiki.send(&format!("GET {PAGES}/{page}"), Value::Null).0,
        404
    );
}

/// What is above a page counts for it too.
#[test]
fn restricted_parent() {
    let (wiki, _, page) = site();
    wiki.plan(Plan::Paid);
    wiki.page(page, "Below", doc(&["x"]));
    wiki.restrict(page, "VIEW_RESTRICTED");
    let search = "/wiki/rest/api/content/search?cql=type=page";
    assert_eq!(titles(&get(&wiki.other_person(), search)), ["Team Home"]);
    let expand = format!("{search} and id={page}&expand=restrictions.read.restrictions.user");
    let answer = get(&wiki, &expand);
    let who = &answer["results"][0]["restrictions"]["read"]["restrictions"]["user"]["results"];
    assert_eq!(who[0]["accountId"], ACCOUNT_ID);
}

#[test]
fn edit_restricted() {
    let (wiki, _, page) = site();
    wiki.plan(Plan::Paid);
    wiki.restrict(page, "EDIT_RESTRICTED");
    let kim = wiki.other_person();
    let answer = get(&kim, &format!("{PAGES}/{page}?include-operations=true"));
    let all = answer["operations"]["results"].as_array().unwrap();
    assert!(all.iter().any(|it| it["operation"] == "read"));
    assert!(!all.iter().any(|it| it["operation"] == "update"));
    assert_eq!(
        kim.send(&format!("PUT {PAGES}/{page}"), text_of("x", 2)).0,
        404
    );
}

#[test]
fn archive() {
    let (wiki, _, page) = site();
    let below = wiki.page(page, "Below", doc(&["x"]));
    wiki.plan(Plan::Paid);
    let body = json!({"pages": [{"id": page.to_string()}]});
    let line = "POST /wiki/rest/api/content/archive";
    let (status, task) = wiki.send(line, body.clone());
    assert_eq!(status, 202);
    let task = format!("/wiki/rest/api/longtask/{}", task["id"].as_str().unwrap());
    assert_eq!(get(&wiki, &task)["finished"], false);
    assert_eq!(get(&wiki, &task)["finished"], true);
    assert_eq!(get(&wiki, &format!("{PAGES}/{page}"))["status"], "archived");
    let current = get(&wiki, &format!("{PAGES}?status=current"));
    assert_eq!(sorted(&current), ["Below", "Team Home"]);
    let both = get(&wiki, &format!("{PAGES}?status=current&status=archived"));
    assert_eq!(sorted(&both), ["Below", "Quotes", "Team Home"]);
    assert_ne!(
        get(&wiki, &format!("{PAGES}/{below}"))["parentId"],
        page.to_string()
    );
    assert_eq!(wiki.send(line, body).0, 400, "it is archived already");
}

#[test]
fn login_dies_in_a_list() {
    let (wiki, space, _) = site();
    for n in 0..4 {
        wiki.page(space, &format!("Page {n}"), doc(&["x"]));
    }
    let client = wiki.client();
    wiki.before(2, "GET /wiki/api/v2/pages", |wiki| wiki.sign_out());
    let query = [("limit", "2"), ("sort", "modified-date")];
    let first = client.get(PAGES, &query).unwrap();
    assert_eq!(titles(&first), ["Team Home", "Quotes"]);
    let next = first["_links"]["next"].as_str().unwrap();
    assert_eq!(client.get(next, &[]), Err(ApiError::NotFound));
    let search = "/wiki/rest/api/content/search";
    let found = client.get(search, &[("cql", "type=page")]);
    assert_eq!(found, Err(ApiError::NotAllowed));
    assert_eq!(client.myself(), Err(ApiError::SignIn));
    // Someone else's works on, and this one again after signing in.
    assert_eq!(
        wiki.other_person().client().myself().unwrap().account_id,
        OTHER_ID
    );
    wiki.sign_in();
    assert_eq!(
        titles(&client.get(next, &[]).unwrap()),
        ["Page 0", "Page 1"]
    );
}

/// It goes on behind the last one, as the cursor of the real one has its time and id in it.
#[test]
fn list_changes_while_reading() {
    let (wiki, space, _) = site();
    for n in 0..4 {
        wiki.page(space, &format!("Page {n}"), doc(&["x"]));
    }
    let next = |answer: &Value| get(&wiki, answer["_links"]["next"].as_str().unwrap());
    let by_id = get(&wiki, &format!("{PAGES}?sort=id&limit=5"));
    let by_time = get(&wiki, &format!("{PAGES}?sort=-modified-date&limit=2"));
    assert_eq!(titles(&by_time), ["Page 3", "Page 2"]);
    let last = titles(&next(&by_id))[0].to_string();
    let zero = &get(&wiki, &format!("{PAGES}?title=Page 0"))["results"][0];
    wiki.publish(id_in(&zero["id"]).unwrap(), doc(&["y"]));
    // By id nothing slips. By time this one is at the front now, so it isn't in the rest.
    assert_eq!(titles(&next(&by_id)), [last]);
    assert_eq!(titles(&next(&by_time)), ["Page 1", "Quotes"]);
}

#[test]
fn troubles() {
    let (wiki, _, page) = site();
    let number = || get(&wiki, &format!("{PAGES}/{page}"))["version"]["number"].clone();

    wiki.trouble(Trouble::Refuse(500, "Oops"));
    assert_eq!(
        put(&wiki, page, &text_of("a", 2)),
        Err((ApiError::Offline, true))
    );
    wiki.trouble(Trouble::LoseBefore);
    let (_, arrived) = put(&wiki, page, &text_of("b", 2)).unwrap_err();
    assert!(arrived);
    assert_eq!(number(), 1);
    wiki.trouble(Trouble::LoseAfter);
    let (_, arrived) = put(&wiki, page, &text_of("c", 2)).unwrap_err();
    assert!(arrived);
    assert_eq!(number(), 2);
    wiki.trouble(Trouble::DoAndAnswer(503));
    assert_eq!(
        put(&wiki, page, &text_of("d", 3)),
        Err((ApiError::Offline, true))
    );
    assert_eq!(number(), 3);
    assert_eq!(wiki.text(page), doc(&["d"]));

    // Reading goes on, unless it is named.
    wiki.trouble(Trouble::Refuse(500, "Oops"));
    wiki.client().get(PAGES, &[]).unwrap();
    assert_eq!(
        put(&wiki, page, &text_of("e", 4)),
        Err((ApiError::Offline, true))
    );
    wiki.trouble_at("GET /wiki/api/v2/spaces", Trouble::Refuse(500, "Oops"));
    wiki.client().get(PAGES, &[]).unwrap();
    let spaces = "/wiki/api/v2/spaces";
    assert_eq!(wiki.client().get(spaces, &[]), Err(ApiError::Offline));
    wiki.client().get(spaces, &[]).unwrap();

    wiki.trouble(Trouble::SlowDown(7));
    let wait = Duration::from_secs(7);
    let (error, _) = put(&wiki, page, &text_of("f", 4)).unwrap_err();
    assert_eq!(error, ApiError::SlowDown { wait });
    assert_eq!(number(), 3);
}

#[test]
fn late_arrival() {
    let (wiki, _, page) = site();
    wiki.trouble(Trouble::LoseBefore);
    put(&wiki, page, &text_of("first", 2)).unwrap_err();
    assert_eq!(wiki.arrive_late().0, 200);
    assert_eq!(wiki.text(page), doc(&["first"]));
    let (error, _) = put(&wiki, page, &text_of("again", 2)).unwrap_err();
    assert!(matches!(error, ApiError::Refused { status: 409, .. }));
}

/// Someone else's turn before a request is done, and between that and its answer.
#[test]
fn before_and_after() {
    let (wiki, _, page) = site();
    let line = format!("PUT {PAGES}/{page}");
    wiki.before(2, &line, move |wiki| {
        wiki.other_person().publish(page, doc(&["Kim"]));
    });
    wiki.after(3, &line, move |wiki| wiki.label(page, "seen"));
    put(&wiki, page, &text_of("one", 2)).unwrap();
    let (error, _) = put(&wiki, page, &text_of("two", 3)).unwrap_err();
    assert!(matches!(error, ApiError::Refused { status: 409, .. }));
    assert_eq!(wiki.text(page), doc(&["Kim"]));
    let answer = put(&wiki, page, &text_of("two", 4)).unwrap();
    assert_eq!(answer["version"]["number"], 4);
    let labels = get(&wiki, &format!("{PAGES}/{page}/labels"));
    assert_eq!(labels["results"][0]["name"], "seen");
}

#[test]
fn search_is_behind() {
    let (wiki, _, page) = site();
    wiki.search_lags(Duration::from_secs(20));
    let folder = wiki.folder(page, "Folder");
    wiki.label(page, "vat");
    let find = |cql: &str| {
        let client = wiki.client();
        let answer = client
            .get("/wiki/rest/api/content/search", &[("cql", cql)])
            .unwrap();
        titles(&answer)
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let none: [&str; 0] = [];
    assert_eq!(find("type in (folder, whiteboard)"), none);
    assert_eq!(
        get(&wiki, &format!("/wiki/api/v2/folders/{folder}"))["title"],
        "Folder"
    );
    wiki.wait(Duration::from_secs(19));
    assert_eq!(find("type in (folder, whiteboard)"), ["Folder"]);
    assert_eq!(find("label = vat"), none, "a second later");
    wiki.wait(Duration::from_secs(1));
    assert_eq!(find("label = \"vat\" AND space = AB"), ["Quotes"]);
    assert_eq!(find(&format!("ancestor = {page}")), ["Folder"]);
    assert_eq!(
        find("watcher = currentUser() order by lastmodified desc")[0],
        "Folder"
    );
}

/// What is on the other server, with and without the login.
#[test]
fn file_elsewhere() {
    let (wiki, _, page) = site();
    let file = wiki.file(page, "a.txt", b"hello");
    let path = format!("/wiki/rest/api/content/{page}/child/attachment/{file}/download");
    let (status, answer) = wiki.send(&format!("GET {path}"), Value::Null);
    assert_eq!(status, 302);
    let address = answer["location"].as_str().unwrap();
    assert!(!address.starts_with(&wiki.state().address));
    let bytes = ureq::get(address)
        .call()
        .unwrap()
        .body_mut()
        .read_to_string();
    assert_eq!(bytes.unwrap(), "hello");
    let without = ureq::get(address.split('?').next().unwrap()).call();
    assert!(matches!(without, Err(ureq::Error::StatusCode(403))));
}

#[test]
#[should_panic(expected = "the login went along")]
fn login_stays_home() {
    let (wiki, _, page) = site();
    let file = wiki.file(page, "a.txt", b"hello");
    let path = format!("GET /wiki/api/v2/attachments/{file}/thumbnail/download");
    let (_, answer) = wiki.send(&path, Value::Null);
    let request = ureq::get(answer["location"].as_str().unwrap());
    request
        .header("Authorization", "Basic x")
        .call()
        .unwrap_err();
}

#[test]
#[should_panic(expected = "GET v2/pages/1/reactions isn't documented")]
fn undocumented_address() {
    let wiki = FakeWiki::start();
    wiki.client()
        .get(&format!("{PAGES}/1/reactions"), &[])
        .unwrap_err();
}

#[test]
#[should_panic(expected = "has `include-labels`, which isn't documented")]
fn undocumented_question() {
    let wiki = FakeWiki::start();
    let asked = wiki.client().get(PAGES, &[("include-labels", "true")]);
    asked.unwrap_err();
}

#[test]
#[should_panic(expected = "isn't in the fake Confluence yet")]
fn documented_and_unknown_here() {
    let wiki = FakeWiki::start();
    let path = "/wiki/rest/api/template/page";
    wiki.answer_with(&format!("GET {path}"), 200, json!({"results": []}));
    wiki.client().get(path, &[]).unwrap();
    wiki.client()
        .get("/wiki/rest/api/template/blueprint", &[])
        .unwrap_err();
}

#[test]
fn forbidden() {
    let (wiki, _, page) = site();
    wiki.forbid("update");
    wiki.forbid("create comment");
    let answer = get(&wiki, &format!("{PAGES}/{page}/operations"));
    let all = answer["operations"].as_array().unwrap();
    assert_eq!(all.len(), 14);
    assert!(all.iter().any(|it| it["targetType"] == "attachment"));
    assert_eq!(
        wiki.send(&format!("PUT {PAGES}/{page}"), text_of("x", 2)).0,
        404
    );
    let label = format!("POST /wiki/rest/api/content/{page}/label");
    assert_eq!(wiki.send(&label, json!([{"name": "x"}])).0, 403);
    let comment = json!({"pageId": page.to_string()});
    assert_eq!(
        wiki.send("POST /wiki/api/v2/footer-comments", comment).0,
        404
    );
    wiki.other_person().comment(page, "I can");
}

#[test]
fn other_person() {
    let (wiki, space, page) = site();
    let kim = wiki.other_person();
    kim.publish(page, doc(&["alpha beta alpha"]));
    let blog = kim.blog(space, "News", doc(&["x"]));
    kim.comment(blog, "first");
    kim.inline_comment(page, "alpha", "which one?");
    let star = format!("/wiki/rest/api/relation/favourite/from/user/current/to/content/{page}");
    let client = kim.client();
    client
        .change(ureq::http::Method::PUT, &star, Some(&json!({})))
        .ok()
        .unwrap();
    let starred = |wiki: &FakeWiki| {
        let address = format!("{PAGES}/{page}?include-favorited-by-current-user-status=true");
        let page = get(wiki, &address);
        assert_eq!(page["version"]["authorId"], OTHER_ID);
        assert_eq!(page["authorId"], ACCOUNT_ID);
        page["isFavoritedByCurrentUser"] == true
    };
    assert!(starred(&kim) && !starred(&wiki));
    assert_eq!(wiki.requests(), [format!("PUT {star}")]);
    wiki.forget_requests();
    assert!(wiki.requests().is_empty());
}

/// Words that go on after a bold part, with another comment on some of them already.
#[test]
fn comment_over_marks() {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    let line = json!([{"type": "text", "text": "one tw"},
        {"type": "text", "text": "o th", "marks": [{"type": "strong"}]},
        {"type": "text", "text": "ree é two"}]);
    let text = json!({"type": "doc", "version": 1,
        "content": [{"type": "paragraph", "content": line}]});
    let page = wiki.page(space, "Quotes", text);
    wiki.inline_comment(page, "two three", "a");
    wiki.inline_comment(page, "three", "b");
    let line = wiki.text(page)["content"][0]["content"].clone();
    let line = line.as_array().unwrap().iter();
    let line = line.map(|it| {
        let marks = it["marks"].as_array().map_or(0, Vec::len);
        (it["text"].as_str().unwrap().to_string(), marks)
    });
    let wanted = [
        ("one ", 0),
        ("tw", 1),
        ("o ", 2),
        ("th", 3),
        ("ree", 2),
        (" é two", 0),
    ];
    assert_eq!(
        line.collect::<Vec<_>>(),
        wanted.map(|(text, marks)| (text.to_string(), marks))
    );
}

#[test]
fn changes_on_saving() {
    let (wiki, _, page) = site();
    wiki.on_save(|text| text["content"][0]["content"][0]["text"] = json!("changed"));
    wiki.publish(page, doc(&["mine"]));
    assert_eq!(wiki.text(page), doc(&["changed"]));
}

#[test]
fn takes_its_time() {
    let (wiki, ..) = site();
    wiki.delay(Duration::from_millis(50));
    let from = std::time::Instant::now();
    wiki.client().get(PAGES, &[]).unwrap();
    assert!(from.elapsed() >= Duration::from_millis(50));
}

/// The first copy of a large site is measured against this one.
#[test]
fn many_pages() {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    for n in 0..20_000 {
        wiki.page(space, &format!("Page {n}"), doc(&["x"]));
    }
    let client = wiki.client();
    let mut answer = client
        .get(PAGES, &[("limit", "250"), ("sort", "id")])
        .unwrap();
    let mut count = 0;
    loop {
        count += titles(&answer).len();
        let Some(next) = answer["_links"]["next"].as_str() else {
            break;
        };
        answer = client.get(next, &[]).unwrap();
    }
    assert_eq!(count, 20_001);
}

#[test]
fn several_hooks() {
    let (wiki, _, page) = site();
    let line = format!("PUT {PAGES}/{page}");
    for (n, name) in [(1, "first"), (2, "second"), (2, "third")] {
        wiki.before(n, &line, move |wiki| wiki.label(page, name));
    }
    let labels = || {
        let answer = get(&wiki, &format!("{PAGES}/{page}/labels"));
        answer["results"].as_array().unwrap().len()
    };
    put(&wiki, page, &text_of("a", 2)).unwrap();
    assert_eq!(labels(), 1);
    put(&wiki, page, &text_of("b", 3)).unwrap();
    assert_eq!(labels(), 3);
}

/// Also what a test puts there itself. Only words with two marks turn round, as on the site.
#[test]
fn sending_it_back() {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    let words = |marks: &[&str]| {
        let marks: Vec<_> = marks.iter().map(|it| json!({"type": it})).collect();
        json!({"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": marks},
            {"type": "status", "attrs": {"text": "Done", "color": "green"}}]})
    };
    let cell = json!({"type": "tableCell", "content": [words(&["em"])]});
    let table = json!({"type": "table", "content": [{"type": "tableRow", "content": [cell]}]});
    let number = |page: u64| {
        let answer = get(&wiki, &format!("{PAGES}/{page}"));
        answer["version"]["number"].as_u64().unwrap()
    };
    let text = |block: Value| json!({"type": "doc", "version": 1, "content": [block]});
    let one = wiki.page(space, "One", text(table));
    wiki.publish(one, wiki.text(one));
    assert_eq!(number(one), 1);
    let two = wiki.page(space, "Two", text(words(&["strong", "em"])));
    wiki.publish(two, wiki.text(two));
    assert_eq!(number(two), 2);
}

#[test]
fn reply_is_refused() {
    let (wiki, _, page) = site();
    wiki.plan(Plan::Paid);
    let comment = wiki.comment(page, "first");
    let kim = wiki.other_person();
    let body = json!({"parentCommentId": comment.to_string(),
        "body": {"representation": "atlas_doc_format", "value": doc(&["x"]).to_string()}});
    let line = "POST /wiki/api/v2/footer-comments";
    assert_eq!(kim.send(line, body.clone()).0, 201);
    wiki.restrict(page, "VIEW_RESTRICTED");
    assert_eq!(kim.send(line, body.clone()).0, 404);
    wiki.forbid("create comment");
    assert_eq!(wiki.send(line, body).0, 404);
}

#[test]
fn hidden_things() {
    let (wiki, space, page) = site();
    wiki.plan(Plan::Paid);
    let parent = wiki.page(space, "Parent", doc(&["x"]));
    let hidden = wiki.page(parent, "Hidden", doc(&["x"]));
    wiki.restrict(hidden, "VIEW_RESTRICTED");
    let kim = wiki.other_person();
    let children = format!("{PAGES}/{parent}/direct-children");
    assert_eq!(titles(&get(&wiki, &children)), ["Hidden"]);
    assert!(titles(&get(&kim, &children)).is_empty());
    let watch = format!("POST /wiki/rest/api/user/watch/content/{hidden}");
    assert_eq!(kim.send(&watch, json!({})).0, 404);
    let below = |line: String, body: Value| {
        assert_eq!(wiki.send(&line, body.clone()).0, 200, "{line}");
        assert_eq!(kim.send(&line, body).0, 404, "{line}");
    };
    let copy = |page: u64, to: u64, title: &str| {
        let body = json!({"destination": {"type": "parent_page", "value": to.to_string()},
            "pageTitle": title});
        (format!("POST /wiki/rest/api/content/{page}/copy"), body)
    };
    // Kim doesn't get as far as the title that is taken by then.
    let (line, body) = copy(page, hidden, "Copy");
    below(line, body);
    below(
        format!("PUT /wiki/rest/api/content/{page}/move/append/{hidden}"),
        json!({}),
    );
    let other = wiki.page(space, "Other", doc(&["x"]));
    let mut body = text_of("x", 2);
    body["title"] = json!("Other");
    body["parentId"] = json!(hidden.to_string());
    let line = format!("PUT {PAGES}/{other}");
    assert_eq!(kim.send(&line, body).0, 404);
    let tree = json!({"destinationPageId": other.to_string(), "copyDescendants": true,
        "titleOptions": {"prefix": "New "}});
    let line = format!("POST /wiki/rest/api/content/{parent}/pagehierarchy/copy");
    let (_, answer) = kim.send(&line, tree);
    assert!(answer["id"].is_string(), "{answer}");
    let made = get(&wiki, &format!("{PAGES}/{other}/descendants?depth=5"));
    assert_eq!(titles(&made), ["New Parent"]);
    let comment = wiki.comment(hidden, "x");
    let like = "PUT /wiki/rest/api/relation/like/from/user/current/to/content";
    assert_eq!(kim.send(&format!("{like}/{comment}"), json!({})).0, 404);
    // The page of the comment counts, not the one that is named too.
    let reply = json!({"parentCommentId": comment.to_string(), "pageId": other.to_string(),
        "body": {"representation": "atlas_doc_format", "value": doc(&["x"]).to_string()}});
    let line = "POST /wiki/api/v2/footer-comments";
    assert_eq!(kim.send(line, reply).0, 404);
    let archive = |page: u64| json!({"pages": [{"id": page.to_string()}]});
    let line = "POST /wiki/rest/api/content/archive";
    assert_eq!(kim.send(line, archive(hidden)).0, 404);
    kim.forbid("archive");
    assert_eq!(kim.send(line, archive(other)).0, 403);
}

/// The parent of a draft goes for good.
#[test]
fn draft_below_a_purged_page() {
    let (wiki, space, page) = site();
    let body = json!({"spaceId": space.to_string(), "status": "draft",
        "parentId": page.to_string()});
    let (_, draft) = wiki.send(&format!("POST {PAGES}"), body);
    for end in ["", "?purge=true"] {
        let line = format!("DELETE {PAGES}/{page}{end}");
        assert_eq!(wiki.send(&line, Value::Null).0, 204);
    }
    let draft = get(&wiki, &format!("{PAGES}/{}", draft["id"].as_str().unwrap()));
    assert_eq!(
        draft["parentId"],
        wiki.state().spaces[&space].home.to_string()
    );
}

#[test]
fn filters() {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    let due = 1_798_675_200_000_i64;
    let item = |local: &str, kind: &str, content: Value| json!({"type": kind, "attrs": {"localId": local, "state": "TODO"}, "content": content});
    let date = json!({"type": "date", "attrs": {"timestamp": due.to_string()}});
    let list = json!({"type": "taskList", "attrs": {"localId": "l"}, "content": [
        item("a", "taskItem", json!([date])),
        item("b", "blockTaskItem", json!([{"type": "paragraph"}]))]});
    let text = json!({"type": "doc", "version": 1, "content": [list]});
    let page = wiki.page(space, "Quotes", text);
    let tasks = |query: &str| -> Vec<String> {
        let answer = get(&wiki, &format!("/wiki/api/v2/tasks?{query}"));
        let all = answer["results"].as_array().unwrap().iter();
        all.map(|it| it["localId"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(tasks(&format!("due-at-to={due}")), ["a"]);
    // It is due an hour earlier, at midnight in Amsterdam.
    assert!(tasks(&format!("due-at-from={due}")).is_empty());
    let all = get(&wiki, "/wiki/api/v2/tasks")["results"].clone();
    let mut all = all.as_array().unwrap().iter();
    let block = all.find(|it| it["localId"] == "b").unwrap();
    let line = format!("PUT /wiki/api/v2/tasks/{}", block["id"].as_str().unwrap());
    let (_, answer) = wiki.send(&line, json!({"status": "complete"}));
    assert_eq!(answer["status"], "complete");
    assert_eq!(tasks(&format!("completed-by={ACCOUNT_ID}")), ["b"]);

    wiki.publish(page, doc(&["alpha beta"]));
    let first = wiki.inline_comment(page, "alpha", "x");
    let second = wiki.inline_comment(page, "beta", "y");
    let line = format!("PUT /wiki/api/v2/inline-comments/{first}");
    let (status, _) = wiki.send(&line, json!({"version": {"number": 2}, "resolved": true}));
    assert_eq!(status, 200);
    let open = format!("{PAGES}/{page}/inline-comments?resolution-status=open");
    let open = get(&wiki, &open)["results"].clone();
    assert_eq!(open.as_array().unwrap().len(), 1);
    assert_eq!(open[0]["id"], second.to_string());

    let file = wiki.file(page, "a.txt", b"old");
    wiki.file(page, "a.txt", b"new");
    let read = |query: &str| {
        let path = format!("/wiki/rest/api/content/{page}/child/attachment/{file}/download");
        let (_, answer) = wiki.send(&format!("GET {path}{query}"), Value::Null);
        let answer = ureq::get(answer["location"].as_str().unwrap()).call();
        answer.unwrap().body_mut().read_to_string().unwrap()
    };
    assert_eq!([read("?version=1"), read("")], ["old", "new"]);
    let gone = format!("DELETE /wiki/api/v2/attachments/{file}");
    assert_eq!(wiki.send(&gone, Value::Null).0, 204);
    let trashed = "/wiki/api/v2/attachments?status=trashed&mediaType=text/plain";
    assert_eq!(titles(&get(&wiki, trashed)), ["a.txt"]);
}

#[test]
#[should_panic(expected = "the fake doesn't work out `labels` yet")]
fn question_that_is_ignored() {
    let wiki = FakeWiki::start();
    let asked = wiki.client().get("/wiki/api/v2/spaces", &[("labels", "x")]);
    asked.unwrap_err();
}
