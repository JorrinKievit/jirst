//! A small Jira on 127.0.0.1 for tests. It only knows the JQL that sync sends.

mod dashboards;
mod files;
mod goals;
mod lifecycle;
mod lists;
mod writing;

pub use files::media_id;
pub use goals::{GOALS, PROJECT, goal, home_id};
pub use lists::NOT_YOUR_ROLE;
pub use writing::{COLOUR, EPIC_STATUS, ESTIMATE, REQUEST, SPRINT, TIME_BOARD, comment, sprint};

use std::{
    collections::{HashMap, VecDeque},
    io::Write,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, Datelike, Duration, TimeZone, Utc, Weekday};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::{
    api::Client,
    model::{Credentials, RefKind, Token},
    site::SiteUrl,
};

pub const EMAIL: &str = "sam@example.com";
pub const TOKEN: &str = "made-up-token";
pub const ACCOUNT_ID: &str = "70121:sam";
/// The field with what agents do. A test puts it in the list of fields.
pub const SESSIONS: &str = "customfield_10300";
/// `sam@example.com:made-up-token` in base64.
const AUTHORIZATION: &str = "Basic c2FtQGV4YW1wbGUuY29tOm1hZGUtdXAtdG9rZW4=";

type Hook = Box<dyn FnOnce(&FakeJira) + Send>;

struct Failure {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// What goes wrong with a request that changes something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// Jira does nothing, and answers with this.
    Refuse(u16, &'static str),
    /// Jira does it, and answers with this.
    DoAndAnswer(u16),
    /// The connection is lost before Jira does it.
    LoseBefore,
    /// Jira does it, and the connection is lost before the answer.
    LoseAfter,
}

#[derive(Default)]
struct State {
    /// By the id of the status they start from.
    transitions: HashMap<String, Vec<Value>>,
    /// For the next requests that change something.
    troubles: VecDeque<Trouble>,
    /// What always goes wrong with paths that hold this.
    broken: Option<(String, u16)>,
    write_hook: Option<Hook>,
    /// Runs before the nth bulk fetch that asks for transitions.
    moves_hook: Option<(usize, Hook)>,
    /// Runs before the nth request for histories.
    history_hook: Option<(usize, Hook)>,
    /// By path.
    full_answers: HashMap<String, Value>,
    /// By the old key, the id of the work item that had it.
    old_keys: HashMap<String, String>,
    /// By work item, the changes as Jira gives them.
    histories: Vec<(u64, Value)>,
    /// How many fields one page of those has. Three when it is 0.
    history_page: usize,
    /// The fields and work items of every request for them.
    asked_histories: Vec<(Vec<String>, Vec<u64>)>,
    /// Jira gives an error on a request for histories with this one.
    refused_history: Option<(u64, Option<&'static str>)>,
    /// Method, path and body of every request that wanted to change something.
    writes: Vec<(String, Value)>,
    /// The properties of comments and of the work items that were made here, by their id.
    properties: HashMap<String, Value>,
    /// What a new work item has when nobody fills it in, such as its status.
    defaults: Value,
    shows_notes: bool,
    /// Search doesn't find the work items that were made here.
    search_is_behind: bool,
    last_id: u64,
    /// A work item that the next list of a sprint leaves out.
    left_out: Option<String>,
    /// Of all versions together.
    related_work: Vec<Value>,
    reading_broken: bool,
    after_references: Option<(RefKind, Hook)>,
    files: files::FakeFiles,
    dashboards: dashboards::FakeDashboards,
    homes: goals::FakeHomes,
    moves: lifecycle::Moves,
    time_zone: Option<String>,
    /// The first day of the week. Sunday when not set.
    week_start: Option<Weekday>,
    now: Option<DateTime<Utc>>,
    matches_fail: bool,
    items: Vec<Value>,
    references: HashMap<RefKind, Vec<Value>>,
    token_invalid: bool,
    anonymous: bool,
    failures: VecDeque<Failure>,
    hooks: HashMap<usize, Hook>,
    reference_hooks: HashMap<RefKind, Hook>,
    pages: usize,
    count: Option<u64>,
    requests: Vec<String>,
    /// By path, with `?jql=` behind it for a query on a board.
    answers: HashMap<String, (u16, Value)>,
    /// How many of those are still to come before this runs.
    answer_hook: Option<(usize, Hook)>,
}

#[derive(Clone)]
pub struct FakeJira {
    address: String,
    state: Arc<Mutex<State>>,
    /// Not in what answers, because that would keep it going.
    _running: Option<Arc<Running>>,
}

/// Stops the server with the last one that uses it. Each has a few threads, and a Mac gives a
/// process too few for those of all tests.
struct Running(Arc<Server>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.unblock();
    }
}

impl FakeJira {
    pub fn start() -> FakeJira {
        let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
        let address = format!("http://{}", server.server_addr());
        let answering = FakeJira {
            address,
            state: Arc::default(),
            _running: None,
        };
        let fake = FakeJira {
            _running: Some(Arc::new(Running(server.clone()))),
            ..answering.clone()
        };
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                if request.url().ends_with("/attachments") {
                    // The real one answers others while a file comes in.
                    let fake = answering.clone();
                    std::thread::spawn(move || fake.answer(request));
                    continue;
                }
                if request.url().contains("/properties/") && request.url().contains("/items/") {
                    // To see how many come at once.
                    let fake = answering.clone();
                    let count = move |by: isize| {
                        let mut state = fake.state.lock().unwrap();
                        let (now, most) = &mut state.dashboards.asking;
                        *now = now.checked_add_signed(by).unwrap();
                        *most = (*most).max(*now);
                    };
                    let fake = answering.clone();
                    count(1);
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        count(-1);
                        fake.answer(request);
                    });
                    continue;
                }
                answering.answer(request);
            }
        });
        fake
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn credentials(&self) -> Credentials {
        Credentials {
            site: SiteUrl::for_tests(&self.address),
            email: EMAIL.into(),
            token: Token::new(TOKEN),
        }
    }

    pub fn client(&self) -> Client {
        Client::for_tests(self.credentials())
    }

    pub fn set_items(&self, items: Vec<Value>) {
        self.state.lock().unwrap().items = items;
    }

    /// Adds the item, or replaces the one with the same id.
    pub fn put_item(&self, item: Value) {
        let mut state = self.state.lock().unwrap();
        state.items.retain(|old| old["id"] != item["id"]);
        state.items.push(item);
    }

    /// What agents do on a work item. As in Jira, it doesn't count as a change of the work item.
    pub fn set_sessions(&self, item: u64, sessions: Value) {
        let mut state = self.state.lock().unwrap();
        let found = state
            .items
            .iter_mut()
            .find(|it| it["id"] == *item.to_string());
        found.unwrap()["fields"][SESSIONS] = sessions;
    }

    /// By work item, the changes as Jira gives them, in this order. A page has at most this many
    /// fields, so one change can be on two.
    pub fn set_histories(&self, all: Vec<(u64, Value)>, page: usize) {
        let mut state = self.state.lock().unwrap();
        (state.histories, state.history_page) = (all, page);
    }

    /// Gives an error on every request for histories with this work item.
    pub fn refuse_history(&self, item: Option<u64>) {
        self.state.lock().unwrap().refused_history = item.map(|id| (id, None));
    }

    /// The same, only when the request is for this field.
    pub fn refuse_history_of(&self, item: u64, field: &'static str) {
        self.state.lock().unwrap().refused_history = Some((item, Some(field)));
    }

    /// The fields and work items of every request for histories since the last time.
    pub fn asked_histories(&self) -> Vec<(Vec<String>, Vec<u64>)> {
        std::mem::take(&mut self.state.lock().unwrap().asked_histories)
    }

    /// Pretends that every query finds this many work items.
    pub fn count_as(&self, count: u64) {
        self.state.lock().unwrap().count = Some(count);
    }

    pub fn remove_item(&self, id: u64) {
        let id = id.to_string();
        let mut state = self.state.lock().unwrap();
        state.items.retain(|item| item["id"] != id.as_str());
    }

    pub fn set_references(&self, kind: RefKind, all: Vec<Value>) {
        self.state.lock().unwrap().references.insert(kind, all);
    }

    /// What a path of one board, sprint or filter answers. Anything else there is "not found".
    /// For a query on a board, put `?jql=` and the query behind the path, and `?state=closed` for
    /// closed sprints.
    pub fn set_answer(&self, path: &str, status: u16, answer: Value) {
        let mut state = self.state.lock().unwrap();
        state.answers.insert(path.into(), (status, answer));
    }

    /// Undoes `set_answer`.
    pub fn clear_answer(&self, path: &str) {
        self.state.lock().unwrap().answers.remove(path);
    }

    /// Runs `f` just before the nth of those from now, counting from 1.
    pub fn before_answer(&self, n: usize, f: impl FnOnce(&FakeJira) + Send + 'static) {
        self.state.lock().unwrap().answer_hook = Some((n, Box::new(f)));
    }

    /// Runs `f` just before the nth bulk fetch of transitions from now, counting from 1.
    pub fn before_moves(&self, n: usize, f: impl FnOnce(&FakeJira) + Send + 'static) {
        self.state.lock().unwrap().moves_hook = Some((n, Box::new(f)));
    }

    /// Runs `f` just before the nth page of histories from now, counting from 1.
    pub fn before_history(&self, n: usize, f: impl FnOnce(&FakeJira) + Send + 'static) {
        self.state.lock().unwrap().history_hook = Some((n, Box::new(f)));
    }

    pub fn fail_matches(&self, fail: bool) {
        self.state.lock().unwrap().matches_fail = fail;
    }

    /// For `Europe/Amsterdam` only.
    pub fn set_week(&self, start: Weekday, now: DateTime<Utc>) {
        let mut state = self.state.lock().unwrap();
        (state.week_start, state.now) = (Some(start), Some(now));
    }

    pub fn set_time_zone(&self, name: &str) {
        self.state.lock().unwrap().time_zone = Some(name.into());
    }

    pub fn set_token_valid(&self, valid: bool) {
        self.state.lock().unwrap().token_invalid = !valid;
    }

    /// Does what Jira does with a bad token: searches find nothing, without an error.
    pub fn answer_as_anonymous(&self, anonymous: bool) {
        self.state.lock().unwrap().anonymous = anonymous;
    }

    pub fn fail_next(&self, status: u16, headers: &[(&str, &str)]) {
        self.fail_next_with(status, headers, "");
    }

    pub fn fail_next_with(&self, status: u16, headers: &[(&str, &str)], body: &str) {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        self.state.lock().unwrap().failures.push_back(Failure {
            status,
            headers: headers.collect(),
            body: body.into(),
        });
    }

    /// Runs `f` just before the nth search page from now is answered, counting from 1.
    pub fn before_page(&self, n: usize, f: impl FnOnce(&FakeJira) + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        let page = state.pages + n;
        state.hooks.insert(page, Box::new(f));
    }

    /// Runs `f` just before the next request for this kind is answered.
    pub fn before_references(&self, kind: RefKind, f: impl FnOnce(&FakeJira) + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        state.reference_hooks.insert(kind, Box::new(f));
    }

    /// Method, path and decoded query of every request.
    pub fn requests(&self) -> Vec<String> {
        self.state.lock().unwrap().requests.clone()
    }

    pub fn forget_requests(&self) {
        self.state.lock().unwrap().requests.clear();
    }

    fn answer(&self, mut request: Request) {
        let (path, query) = match request.url().split_once('?') {
            Some((path, query)) => (path.to_string(), parse_query(query)),
            None => (request.url().to_string(), HashMap::new()),
        };
        let method = request.method().clone();
        let body = match path.ends_with("/attachments") {
            true => match self.read_file(&mut request) {
                Some(file) => file,
                // The other side gave up halfway.
                None => return,
            },
            false => {
                let mut body = String::new();
                request.as_reader().read_to_string(&mut body).unwrap();
                serde_json::from_str(&body).unwrap_or(Value::Null)
            }
        };
        let authorized = request.headers().iter().any(|header| {
            header.field.equiv("Authorization") && header.value.as_str() == AUTHORIZATION
        });

        let asks = body["query"]
            .as_str()
            .is_some_and(|it| it.starts_with("query"));
        let is_write = is_write(&method, &path) && !asks;
        let hook = {
            let mut state = self.state.lock().unwrap();
            let mut line = format!("{method} {path}");
            let mut names: Vec<_> = query.keys().collect();
            names.sort();
            for name in names {
                line += &format!(" {name}={}", query[name]);
            }
            state.requests.push(line);
            if is_write {
                state
                    .writes
                    .push((format!("{method} {path}"), body.clone()));
            }
            if is_write && state.write_hook.is_some() {
                state.write_hook.take()
            } else if !body["expand"].is_null() && state.moves_hook.is_some() {
                countdown(&mut state.moves_hook)
            } else if path == "/rest/api/3/changelog/bulkfetch" {
                let texts = |name: &str| -> Vec<String> {
                    let all = body[name].as_array().unwrap().iter();
                    all.map(|it| it.as_str().unwrap().into()).collect()
                };
                let ids = texts("issueIdsOrKeys");
                let ids = ids.iter().map(|id| id.parse().unwrap()).collect();
                let asked = (texts("fieldIds"), ids);
                state.asked_histories.push(asked);
                countdown(&mut state.history_hook)
            } else if path == "/rest/api/3/search/jql" {
                state.pages += 1;
                let page = state.pages;
                state.hooks.remove(&page)
            } else if state.answers.contains_key(&asked(&path, &query)) {
                countdown(&mut state.answer_hook)
            } else {
                kind(&path).and_then(|kind| state.reference_hooks.remove(&kind))
            }
        };
        if let Some(hook) = hook {
            hook(self);
        }

        let failure = self.state.lock().unwrap().failures.pop_front();
        if let Some(failure) = failure {
            let mut response = Response::from_string(failure.body).with_status_code(failure.status);
            // Or a large `Content-Length` would be left out.
            response = response.with_chunked_threshold(usize::MAX);
            for (name, value) in failure.headers {
                response.add_header(Header::from_bytes(name, value).unwrap());
            }
            let _ = request.respond(response);
            return;
        }
        let mut state = self.state.lock().unwrap();
        let known = authorized && !state.token_invalid && !state.anonymous;
        if let Some(id) = path.strip_prefix("/rest/api/3/attachment/content/")
            && known
            && state.broken.is_none()
        {
            let answer = state.content(id, query.contains_key("redirect"));
            drop(state);
            let _ = request.respond(answer);
            return;
        }
        let trouble = match is_write {
            true => state.troubles.pop_front(),
            false => None,
        };
        let broken = state.broken.clone().filter(|(part, _)| path.contains(part));
        let broken = match state.reading_broken && !is_write {
            true => Some((String::new(), 503)),
            false => broken,
        };
        let (status, answer) = match (trouble, broken) {
            (_, Some((_, status))) => (status, json!({})),
            (Some(Trouble::Refuse(status, message)), _) => {
                (status, json!({"errorMessages": [message]}))
            }
            (Some(Trouble::LoseBefore), _) => (0, Value::Null),
            (trouble, _) => {
                // What someone without an account sees of a work item in a public space.
                let answer = state.answers.get(&path).cloned();
                let seen_by_all = answer.filter(|_| !known && !is_write);
                let own = state.issue(&method, &path, &query, &body, known);
                let own = own.or_else(|| state.lists(&method, &path, &query, &body, known));
                let own = own.or_else(|| state.graphql(&path, &body, known));
                let answer = match own {
                    Some(answer) => seen_by_all.unwrap_or(answer),
                    None => state.route(&method, &path, &query, &body, known),
                };
                match trouble {
                    Some(Trouble::LoseAfter) => (0, Value::Null),
                    Some(Trouble::DoAndAnswer(status)) => (status, json!({})),
                    _ => answer,
                }
            }
        };
        let asked = kind(&path).or_else(|| path.ends_with("/sprint").then_some(RefKind::Sprint));
        let after = match state.after_references.take() {
            Some((wanted, hook)) if !is_write && asked == Some(wanted) => Some(hook),
            other => {
                state.after_references = other;
                None
            }
        };
        drop(state);
        if let Some(after) = after {
            // Someone else's turn first, on a thread of its own.
            let fake = self.clone();
            std::thread::spawn(move || {
                after(&fake);
                respond(request, status, answer);
            });
            return;
        }
        respond(request, status, answer);
    }
}

fn respond(request: Request, status: u16, answer: Value) {
    if status == 0 {
        // Not an answer at all, so to the client the connection is broken.
        let mut connection = request.into_writer();
        let _ = connection.write_all(b"lost\r\n\r\n");
        let _ = connection.flush();
        return;
    }
    let text = match answer {
        Value::Null => String::new(),
        answer => answer.to_string(),
    };
    let _ = request.respond(Response::from_string(text).with_status_code(status));
}

impl State {
    fn route(
        &self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        body: &Value,
        known: bool,
    ) -> (u16, Value) {
        if let Some((status, answer)) = self.answers.get(&asked(path, query)) {
            return match known {
                true => (*status, answer.clone()),
                false if path.ends_with("/issue") => (200, json!({"issues": []})),
                false => (
                    401,
                    json!("Client must be authenticated to access this resource."),
                ),
            };
        }
        if let Some(kind) = kind(path) {
            // The real one gives empty lists for the others.
            if !known && matches!(kind, RefKind::Board | RefKind::Priority) {
                return (
                    401,
                    json!("Client must be authenticated to access this resource."),
                );
            }
            let none = Vec::new();
            let all = match known {
                true => self.references.get(&kind).unwrap_or(&none),
                false => &none,
            };
            let not_found = (404, json!({"errorMessages": ["Not found"]}));
            let id = |at| json!(path.split('/').nth(at).unwrap().parse::<u64>().unwrap());
            return match kind {
                RefKind::Space | RefKind::Board | RefKind::Filter => (200, page(all, query, 50)),
                RefKind::Version | RefKind::Component if !known => not_found,
                RefKind::Version | RefKind::Component => {
                    let mut all = all.clone();
                    all.retain(|one| one["projectId"] == id(5));
                    match kind {
                        RefKind::Version => (200, page(&all, query, 50)),
                        _ => (200, json!(all)),
                    }
                }
                RefKind::Sprint => {
                    let mut all = all.iter();
                    let sprint = all.find(|one| one["id"] == id(5));
                    sprint.map_or(not_found, |sprint| (200, sprint.clone()))
                }
                RefKind::Dashboard => {
                    let mut all = all.clone();
                    if query.get("filter").is_some_and(|it| it == "my") {
                        all.retain(|one| one["owner"]["accountId"] == ACCOUNT_ID);
                    }
                    let mut answer = page(&all, query, 100);
                    answer["dashboards"] = answer["values"].take();
                    (200, answer)
                }
                RefKind::LinkType => (200, json!({"issueLinkTypes": all})),
                _ => (200, json!(all)),
            };
        }
        match (method, path) {
            (Method::Get, "/rest/api/3/myself") if known => (
                200,
                json!({
                    "accountId": ACCOUNT_ID, "displayName": "Sam Sample",
                    "timeZone": self.time_zone.as_deref().unwrap_or("Europe/Amsterdam"),
                }),
            ),
            (Method::Get, "/rest/api/3/myself") => (
                401,
                json!("Client must be authenticated to access this resource."),
            ),
            (Method::Get, "/rest/api/3/search/jql") => {
                let found = self.find(&query["jql"], known);
                let ids_only = query["fields"] == "id";
                let limit = if ids_only { 5000 } else { 100 };
                let max = query["maxResults"].parse::<usize>().unwrap().min(limit);
                let start = query
                    .get("nextPageToken")
                    .map_or(0, |token| token.parse::<usize>().unwrap());
                let end = (start + max).min(found.len());
                let issues: Vec<Value> = found[start.min(end)..end]
                    .iter()
                    .map(|item| match query["fields"].as_str() {
                        "id" => json!({"id": item["id"]}),
                        "*all" => with_newest_comments(item),
                        names => {
                            let fields = names.split(',').map(|it| (it, &item["fields"][it]));
                            let fields: HashMap<_, _> = fields.collect();
                            json!({"id": item["id"], "key": item["key"], "fields": fields})
                        }
                    })
                    .collect();
                let mut answer = json!({"issues": issues, "isLast": end == found.len()});
                if end < found.len() {
                    answer["nextPageToken"] = json!(end.to_string());
                }
                (200, answer)
            }
            (Method::Post, "/rest/api/3/search/approximate-count") => {
                let found = self.find(body["jql"].as_str().unwrap(), known).len() as u64;
                (200, json!({"count": self.count.unwrap_or(found)}))
            }
            (Method::Post, "/rest/api/3/jql/match") if self.matches_fail => (400, json!({})),
            (Method::Post, "/rest/api/3/jql/match") => {
                let (ids, queries) = (&body["issueIds"], body["jqls"].as_array().unwrap());
                assert!(ids.as_array().unwrap().len() <= 50 && queries.len() <= 10);
                let matches = queries.iter().map(|jql| {
                    let found = self.items.iter().filter(|item| {
                        let id: u64 = item["id"].as_str().unwrap().parse().unwrap();
                        known
                            && ids.as_array().unwrap().contains(&json!(id))
                            && self.after_week_start(item, jql.as_str().unwrap())
                    });
                    let ids = found.map(|item| item["id"].as_str().unwrap().parse::<u64>());
                    json!({"matchedIssues": ids.map(Result::unwrap).collect::<Vec<_>>(), "errors": []})
                });
                (200, json!({"matches": matches.collect::<Vec<_>>()}))
            }
            (Method::Post, "/rest/api/3/issue/bulkfetch") => {
                let ids = body["issueIdsOrKeys"].as_array().unwrap();
                assert!(ids.len() <= 100, "Jira takes at most 100 ids");
                let there = self.items.iter().enumerate();
                let items: Vec<Value> = there
                    .filter(|(_, item)| known && ids.contains(&item["id"]))
                    .map(|(at, item)| {
                        let mut item = with_newest_comments(item);
                        if body["expand"] == json!(["transitions"]) {
                            item["transitions"] = self.moves(at);
                        }
                        for name in body["properties"].as_array().into_iter().flatten() {
                            let all = self.properties.get(item["id"].as_str().unwrap());
                            let mut all = all.and_then(Value::as_array).into_iter().flatten();
                            if let Some(property) = all.find(|it| it["key"] == *name) {
                                let name = name.as_str().unwrap();
                                item["properties"][name] = property["value"].clone();
                            }
                        }
                        item
                    })
                    .collect();
                (200, json!({"issues": items, "issueErrors": []}))
            }
            (Method::Post, "/rest/api/3/changelog/bulkfetch") => {
                let ids = body["issueIdsOrKeys"].as_array().unwrap();
                assert!(ids.len() <= 1000, "Jira takes at most 1,000 ids");
                let fields = body["fieldIds"].as_array().unwrap();
                assert!(fields.len() <= 10, "Jira takes at most 10 fields");
                let is_refused = |(id, field): (u64, Option<&str>)| {
                    ids.contains(&json!(id.to_string()))
                        && field.is_none_or(|it| fields.contains(&json!(it)))
                };
                if self.refused_history.is_some_and(is_refused) {
                    return (400, json!({"errorMessages": ["Not this one"]}));
                }
                let all = self.histories.iter();
                let all = all.filter(|(id, _)| known && ids.contains(&json!(id.to_string())));
                let all = all.flat_map(|(id, history)| {
                    let changes = history["items"].as_array().unwrap().iter();
                    let changes = changes.filter(|change| fields.contains(&change["fieldId"]));
                    changes.map(move |change| {
                        let mut history = history.clone();
                        history["items"] = json!([change]);
                        json!({"issueId": id.to_string(), "changeHistories": [history]})
                    })
                });
                let all: Vec<Value> = all.collect();
                let start = body["nextPageToken"]
                    .as_str()
                    .map_or(0, |it| it.parse().unwrap());
                let page = if self.history_page == 0 {
                    3
                } else {
                    self.history_page
                };
                let end = (start + page).min(all.len());
                let mut answer = json!({"issueChangeLogs": all[start..end]});
                if end < all.len() {
                    answer["nextPageToken"] = json!(end.to_string());
                }
                (200, answer)
            }
            _ => (404, json!({"errorMessages": ["Not found"]})),
        }
    }

    /// Answers `created >= startOfWeek("3d")`.
    fn after_week_start(&self, item: &Value, jql: &str) -> bool {
        let days = jql.strip_prefix("created >= startOfWeek(\"").unwrap();
        let days: i64 = days.strip_suffix("d\")").unwrap().parse().unwrap();
        let zone = chrono_tz::Europe::Amsterdam;
        let now = self.now.unwrap_or_else(Utc::now).with_timezone(&zone);
        let today = now.date_naive();
        let first = self.week_start.unwrap_or(Weekday::Sun);
        let start = today - Duration::days(today.weekday().days_since(first).into());
        let start = (start + Duration::days(days)).and_hms_opt(0, 0, 0).unwrap();
        let created = item["fields"]["created"].as_str().unwrap();
        let created = DateTime::parse_from_str(created, "%Y-%m-%dT%H:%M:%S%.3f%z").unwrap();
        created >= zone.from_local_datetime(&start).unwrap()
    }

    fn find(&self, jql: &str, known: bool) -> Vec<&Value> {
        if !known {
            return Vec::new();
        }
        let (conditions, order) = jql.split_once(" ORDER BY ").unwrap_or((jql, ""));
        let mut found: Vec<&Value> = self
            .items
            .iter()
            .filter(|item| !self.search_is_behind || item["made_here"].is_null())
            .filter(|item| !lifecycle::is_archived(item))
            .filter(|item| conditions.split(" AND ").all(|part| matches(item, part)))
            .collect();
        match order {
            "updated DESC" => found.sort_by_key(|item| std::cmp::Reverse(updated(item))),
            "" | "created ASC" => {}
            "created DESC" => found.reverse(),
            other => panic!("the fake doesn't know this order: {other}"),
        }
        found
    }
}

/// A change by Kim, as Jira gives it: per field its id, and what it went from and to. Those are
/// ids as well as texts here.
pub fn history(id: u64, at: DateTime<Utc>, fields: &[(&str, &str, &str)]) -> Value {
    let items = fields.iter().map(|(field, from, to)| {
        json!({"field": field, "fieldId": field, "from": from, "fromString": from,
            "to": to, "toString": to})
    });
    json!({"id": id.to_string(), "created": at.timestamp_millis(),
        "author": {"accountId": "kim", "displayName": "Kim", "active": true},
        "items": items.collect::<Vec<_>>()})
}

/// The hook, when it's its turn.
fn countdown(waiting: &mut Option<(usize, Hook)>) -> Option<Hook> {
    match waiting.take() {
        Some((1, hook)) => Some(hook),
        later => {
            *waiting = later.map(|(n, hook)| (n - 1, hook));
            None
        }
    }
}

/// Whether a request changes something. The others only ask, whatever their method.
fn is_write(method: &Method, path: &str) -> bool {
    let asks = [
        "/bulkfetch",
        "/approximate-count",
        "/match",
        "/parse",
        "/comment/list",
    ];
    *method != Method::Get && !asks.iter().any(|end| path.ends_with(end))
}

/// What an answer is stored under.
fn asked(path: &str, query: &HashMap<String, String>) -> String {
    match (query.get("jql"), query.get("state")) {
        (Some(jql), _) => format!("{path}?jql={jql}"),
        (_, Some(state)) if state == "closed" => format!("{path}?state=closed"),
        _ => path.into(),
    }
}

fn kind(path: &str) -> Option<RefKind> {
    match path {
        "/rest/api/3/project/search" => Some(RefKind::Space),
        "/rest/agile/1.0/board" => Some(RefKind::Board),
        "/rest/api/3/filter/search" => Some(RefKind::Filter),
        "/rest/api/3/status" => Some(RefKind::Status),
        "/rest/api/3/field" => Some(RefKind::Field),
        "/rest/api/3/issuetype" => Some(RefKind::WorkType),
        "/rest/api/3/priority" => Some(RefKind::Priority),
        "/rest/api/3/dashboard" => Some(RefKind::Dashboard),
        "/rest/api/3/issueLinkType" => Some(RefKind::LinkType),
        path if path.starts_with("/rest/agile/1.0/sprint/") => Some(RefKind::Sprint),
        path if !path.starts_with("/rest/api/3/project/") => None,
        path if path.ends_with("/version") => Some(RefKind::Version),
        path if path.ends_with("/components") => Some(RefKind::Component),
        _ => None,
    }
}

fn matches(item: &Value, condition: &str) -> bool {
    if let Some(ids) = condition.strip_prefix("project in (") {
        // Like the real one, it says nothing about ids that don't exist.
        let space = item["fields"]["project"]["id"].as_str().unwrap();
        return ids.trim_end_matches(')').split(", ").any(|id| id == space);
    }
    if condition.starts_with("created >= ") {
        return true;
    }
    if condition == "creator = currentUser()" {
        return item["fields"]["creator"]["accountId"] == ACCOUNT_ID;
    }
    if let Some(space) = condition.strip_prefix("project = ") {
        return item["fields"]["project"]["id"] == *space;
    }
    if let Some(either) = condition.strip_prefix('(') {
        let either = either.strip_suffix(')').unwrap();
        return either.split(" OR ").any(|one| matches(item, one));
    }
    let minutes = |text: &str| -> DateTime<Utc> {
        let text = text.trim_matches(['"', '-']);
        let number = |unit| text.strip_suffix(unit).map(|it: &str| it.parse().unwrap());
        Utc::now()
            - number('d').map_or_else(|| Duration::minutes(number('m').unwrap()), Duration::days)
    };
    let sessions = || item["fields"][SESSIONS].as_array().into_iter().flatten();
    if let Some(since) = condition.strip_prefix("AgentSessions[lastStateChangeAt] >= ") {
        let changed = |it: &Value| {
            it["lastStateChangeAt"]
                .as_str()?
                .parse::<DateTime<Utc>>()
                .ok()
        };
        return sessions().any(|it| changed(it).unwrap() >= minutes(since));
    }
    if let Some(names) = condition.strip_prefix("AgentSessions[stateCategory] in (") {
        let names: Vec<_> = names.trim_end_matches(')').split(", ").collect();
        return sessions().any(|it| names.contains(&it["stateCategory"].as_str().unwrap()));
    }
    if let Some(since) = condition.strip_prefix("updated >= ") {
        return updated(item) >= minutes(since);
    }
    if let Some(until) = condition.strip_prefix("updated <= ") {
        return updated(item) <= minutes(until);
    }
    panic!("the fake doesn't know this condition: {condition}")
}

fn updated(item: &Value) -> DateTime<Utc> {
    let text = item["fields"]["updated"].as_str().unwrap();
    DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.3f%z")
        .unwrap()
        .to_utc()
}

/// Search and bulk fetch include only the 20 newest comments and the first 20 entries of the work
/// log. They don't tell which comments are replies.
fn with_newest_comments(item: &Value) -> Value {
    let mut item = item.clone();
    if let Some(mut comments) = item["fields"]["comment"]["comments"].as_array().cloned() {
        let start = comments.len().saturating_sub(20);
        for comment in comments.iter_mut().filter_map(Value::as_object_mut) {
            comment.remove("parentId");
        }
        item["fields"]["comment"] = json!({
            "comments": comments[start..], "total": comments.len(),
            "startAt": start, "maxResults": 20,
        });
    }
    if let Some(entries) = item["fields"]["worklog"]["worklogs"].as_array().cloned() {
        item["fields"]["worklog"] = json!({
            "worklogs": entries[..entries.len().min(20)], "total": entries.len(),
            "startAt": 0, "maxResults": 20,
        });
    }
    item
}

fn page(all: &[Value], query: &HashMap<String, String>, limit: usize) -> Value {
    let number = |name: &str| query.get(name).and_then(|text| text.parse::<usize>().ok());
    let max = number("maxResults").unwrap_or(limit).min(limit);
    let start = number("startAt").unwrap_or(0).min(all.len());
    let end = (start + max).min(all.len());
    json!({
        "values": all[start..end], "startAt": start, "maxResults": max,
        "total": all.len(), "isLast": end == all.len(),
    })
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (decode(name), decode(value)))
        .collect()
}

fn decode(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        match first {
            b'%' => {
                let hex = std::str::from_utf8(&tail[..2]).unwrap();
                bytes.push(u8::from_str_radix(hex, 16).unwrap());
                rest = &tail[2..];
            }
            b'+' => {
                bytes.push(b' ');
                rest = tail;
            }
            other => {
                bytes.push(other);
                rest = tail;
            }
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// A made-up work item `AB-<id>` in space 1, last changed `age` ago.
pub fn item(id: u64, age: Duration) -> Value {
    item_in("AB", id, age)
}

pub fn item_in(space: &str, id: u64, age: Duration) -> Value {
    let updated = (Utc::now() - age).format("%Y-%m-%dT%H:%M:%S%.3f%z");
    json!({
        "id": id.to_string(),
        "key": format!("{space}-{id}"),
        "fields": {
            "summary": format!("Made-up work item {id}"),
            "project": {"id": if space == "AB" { "1" } else { "2" }, "key": space, "projectTypeKey": "software"},
            "updated": updated.to_string(),
            "comment": {"comments": [], "total": 0},
        },
    })
}
