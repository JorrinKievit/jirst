//! A small Confluence on 127.0.0.1 for tests. It answers what the test site answered, see
//! `fake_wiki/recorded`, and what only paid sites have comes from the documentation.
//!
//! A request that Atlassian doesn't document, or that this doesn't know yet, makes the test fail
//! at its end. `answer_with` gives an answer to one that this doesn't know.

mod around;
mod comments;
mod convert;
mod databases;
mod files;
mod lists;
mod pages;
mod saving;
mod spaces;
mod templates;
mod tests;
mod tree;

pub use self::{
    pages::doc,
    spaces::{ADMINISTRATOR, APP, MEMBER},
};

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io::Write,
    sync::{Arc, LazyLock, Mutex, MutexGuard},
    time::Duration,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use serde_json::{Value, json};
use tiny_http::{Header, Request, Response, Server};
use url::Url;

use crate::{
    api::Client,
    model::{Credentials, Token},
    site::SiteUrl,
};

pub const ACCOUNT_ID: &str = "70121:sam";
pub const OTHER_ID: &str = "70121:kim";
/// By account, the name and the email.
const PEOPLE: [(&str, &str, &str); 2] = [
    (ACCOUNT_ID, "Sam Sample", "sam@example.com"),
    (OTHER_ID, "Kim Kindly", "kim@example.com"),
];

type Answer = (u16, Value);
type Hook = Box<dyn FnOnce(&FakeWiki) + Send>;
type OnSave = Box<dyn Fn(&mut Value) + Send>;

/// What goes wrong with a request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// Confluence does nothing, and answers with this.
    Refuse(u16, &'static str),
    /// Confluence does it, and answers with this.
    DoAndAnswer(u16),
    /// The connection is lost before Confluence does it. See [`FakeWiki::arrive_late`].
    LoseBefore,
    /// Confluence does it, and the connection is lost before the answer.
    LoseAfter,
    /// Confluence does nothing, and wants to hear from us again after this many seconds.
    SlowDown(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
    /// Like the test site: nobody can restrict or archive.
    Free,
    Paid,
}

/// Runs around the nth request from now whose method and address have this in them.
struct Around {
    part: String,
    left: usize,
    after: bool,
    hook: Hook,
}

/// A request, taken apart.
#[derive(Clone)]
struct Ask {
    method: String,
    /// `v2/pages/12` or `v1/content/12/label`.
    path: String,
    query: Vec<(String, String)>,
    body: Value,
    /// Name and bytes of the file that came along.
    file: Option<(String, Vec<u8>)>,
    /// Whether it shows that it doesn't come from a page in a browser.
    safe: bool,
    /// The account. `None` with a login that doesn't work.
    who: Option<String>,
}

impl Ask {
    fn get(&self, name: &str) -> Option<&str> {
        self.all(name).next()
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        let found = self.query.iter().filter(move |(it, _)| it == name);
        found.map(|(_, value)| &**value)
    }

    fn is(&self, name: &str) -> bool {
        self.get(name) == Some("true")
    }

    fn is_new(&self) -> bool {
        self.path.starts_with("v2/")
    }

    fn who(&self) -> &str {
        self.who.as_deref().unwrap()
    }

    /// The method and the parts of the address, to match on.
    fn parts(&self) -> (&str, Vec<&str>) {
        (&self.method, self.path.split('/').collect())
    }
}

struct State {
    address: String,
    /// The one with the bytes of the files.
    file_address: String,
    plan: Plan,
    now: DateTime<Utc>,
    last_id: u64,
    spaces: BTreeMap<u64, pages::Space>,
    contents: pages::Contents,
    /// What search saw at which moment, from old to new. Empty when it isn't behind.
    seen: VecDeque<(DateTime<Utc>, pages::Contents)>,
    lag: chrono::Duration,
    comments: BTreeMap<u64, comments::Comment>,
    files: BTreeMap<u64, files::File>,
    tasks: BTreeMap<u64, around::Task>,
    /// By label.
    label_watchers: HashMap<String, Vec<String>>,
    /// By content, who looked and when.
    views: HashMap<u64, Vec<(String, DateTime<Utc>)>>,
    long_tasks: HashMap<String, Value>,
    /// By task, the space that goes when it is done.
    deleting: Vec<(String, u64)>,
    /// `ROLES`, `ROLES_TRANSITION` or `PRE_ROLES`.
    role_mode: &'static str,
    jobs: HashMap<String, convert::Job>,
    /// How many have to be in before any of them gets done.
    jobs_first: usize,
    /// How many it worked on at the same time, at most.
    most_jobs: usize,
    databases: BTreeMap<u64, databases::Database>,
    entries_lag: chrono::Duration,
    /// Whether entries can be added and changed.
    takes_entries: bool,
    converts: HashMap<String, String>,
    on_convert: Option<convert::Look>,
    templates: Vec<templates::Template>,
    /// What a key in a template becomes.
    words: HashMap<String, String>,
    on_template: Option<templates::Change>,
    converting_fails: bool,
    /// By account, what it can't do, such as `update` or `create comment`.
    forbidden: Vec<(String, String)>,
    signed_out: Vec<String>,
    /// By account, the spaces that it can't see.
    left: Vec<(String, u64)>,
    /// For the next requests that change something.
    troubles: VecDeque<Trouble>,
    /// For the next request with this in it.
    troubles_at: Vec<(String, Trouble)>,
    named_likers: usize,
    arounds: Vec<Around>,
    /// What got lost on its way, from old to new.
    lost: VecDeque<Ask>,
    /// By method and address without a query.
    answers: HashMap<String, Answer>,
    on_save: Option<OnSave>,
    delay: Duration,
    requests: Vec<String>,
    /// What makes the test fail at its end.
    problems: Vec<String>,
}

/// Each copy acts as one person. They all have the same Confluence.
#[derive(Clone)]
pub struct FakeWiki {
    state: Arc<Mutex<State>>,
    account: &'static str,
    /// Not in what answers, because that would keep it going.
    _running: Option<Arc<Running>>,
}

/// Stops the servers with the last one that uses them, and tells what the test did wrong.
struct Running {
    servers: [Arc<Server>; 2],
    state: Arc<Mutex<State>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.servers.iter().for_each(|server| server.unblock());
        let problems = std::mem::take(&mut lock(&self.state).problems);
        if !std::thread::panicking() {
            assert!(problems.is_empty(), "{}", problems.join("\n"));
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    // A failed assertion in the fake is a problem of its own, not of everyone after it.
    state.lock().unwrap_or_else(|it| it.into_inner())
}

impl FakeWiki {
    /// Without a space. Its clock starts at eight in the morning, and moves a second per change.
    pub fn start() -> FakeWiki {
        let server = || Arc::new(Server::http("127.0.0.1:0").unwrap());
        let (site, bytes) = (server(), server());
        let state = Arc::new(Mutex::new(State {
            address: format!("http://{}", site.server_addr()),
            file_address: format!("http://{}", bytes.server_addr()),
            plan: Plan::Free,
            now: Utc.with_ymd_and_hms(2026, 12, 27, 8, 0, 0).unwrap(),
            last_id: 0,
            spaces: BTreeMap::new(),
            contents: BTreeMap::new(),
            seen: VecDeque::new(),
            lag: chrono::Duration::zero(),
            comments: BTreeMap::new(),
            files: BTreeMap::new(),
            tasks: BTreeMap::new(),
            label_watchers: HashMap::new(),
            views: HashMap::new(),
            long_tasks: HashMap::new(),
            deleting: Vec::new(),
            role_mode: "ROLES",
            jobs: HashMap::new(),
            jobs_first: 0,
            most_jobs: 0,
            databases: BTreeMap::new(),
            entries_lag: chrono::Duration::zero(),
            takes_entries: false,
            converts: HashMap::new(),
            on_convert: None,
            templates: Vec::new(),
            words: HashMap::new(),
            on_template: None,
            converting_fails: false,
            forbidden: Vec::new(),
            signed_out: Vec::new(),
            left: Vec::new(),
            troubles: VecDeque::new(),
            troubles_at: Vec::new(),
            named_likers: usize::MAX,
            arounds: Vec::new(),
            lost: VecDeque::new(),
            answers: HashMap::new(),
            on_save: None,
            delay: Duration::ZERO,
            requests: Vec::new(),
            problems: Vec::new(),
        }));
        let answering = FakeWiki {
            state: state.clone(),
            account: ACCOUNT_ID,
            _running: None,
        };
        let fake = FakeWiki {
            _running: Some(Arc::new(Running {
                servers: [site.clone(), bytes.clone()],
                state: state.clone(),
            })),
            ..answering.clone()
        };
        std::thread::spawn(move || {
            for request in site.incoming_requests() {
                // The real one answers several at once.
                let fake = answering.clone();
                std::thread::spawn(move || fake.answer(request));
            }
        });
        std::thread::spawn(move || {
            for request in bytes.incoming_requests() {
                let answer = lock(&state).bytes(&request);
                let _ = request.respond(answer);
            }
        });
        fake
    }

    /// The same Confluence for Kim.
    pub fn other_person(&self) -> FakeWiki {
        FakeWiki {
            account: OTHER_ID,
            ..self.clone()
        }
    }

    pub fn credentials(&self) -> Credentials {
        Credentials {
            site: SiteUrl::for_tests(&self.state().address),
            email: person(self.account).2.into(),
            token: Token::new("made-up-token"),
        }
    }

    pub fn client(&self) -> Client {
        Client::for_tests(self.credentials())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// The login of this person stops working, also halfway through a list.
    pub fn sign_out(&self) {
        self.state().signed_out.push(self.account.into());
    }

    pub fn sign_in(&self) {
        self.state().signed_out.retain(|it| it != self.account);
    }

    /// This person can't do this any more anywhere: a name from `operations`, such as `update`,
    /// or with what it is about, such as `create comment`.
    pub fn forbid(&self, operation: &str) {
        let one = (self.account.into(), operation.into());
        self.state().forbidden.push(one);
    }

    /// This person can't see this space any more.
    pub fn leave(&self, space: u64) {
        self.state().left.push((self.account.into(), space));
    }

    /// Pages say who like them for at most this many people. The count has all of them.
    pub fn name_likers(&self, most: usize) {
        self.state().named_likers = most;
    }

    pub fn plan(&self, plan: Plan) {
        self.state().plan = plan;
    }

    /// For the next request that changes something. Several wait for each other.
    pub fn trouble(&self, trouble: Trouble) {
        self.state().troubles.push_back(trouble);
    }

    /// For the next request that has this in its method and address, such as `GET /wiki/api/v2/pages`.
    pub fn trouble_at(&self, part: &str, trouble: Trouble) {
        self.state().troubles_at.push((part.into(), trouble));
    }

    /// What got lost with [`Trouble::LoseBefore`] arrives after all, the oldest first.
    pub fn arrive_late(&self) -> Answer {
        let mut state = self.state();
        let ask = state.lost.pop_front().expect("nothing got lost");
        state.act(&ask)
    }

    /// Runs `f` just before the nth request from now with this in its method and address is
    /// answered, counting from 1.
    pub fn before(&self, n: usize, part: &str, f: impl FnOnce(&FakeWiki) + Send + 'static) {
        self.around(n, part, false, Box::new(f));
    }

    /// The same, when Confluence did it and before its answer goes out.
    pub fn after(&self, n: usize, part: &str, f: impl FnOnce(&FakeWiki) + Send + 'static) {
        self.around(n, part, true, Box::new(f));
    }

    fn around(&self, left: usize, part: &str, after: bool, hook: Hook) {
        let part = part.into();
        self.state().arounds.push(Around {
            part,
            left,
            after,
            hook,
        });
    }

    /// How long each answer takes.
    pub fn delay(&self, delay: Duration) {
        self.state().delay = delay;
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.state().now
    }

    pub fn set_now(&self, now: DateTime<Utc>) {
        self.state().now = now;
    }

    /// Time goes by on the site.
    pub fn wait(&self, time: Duration) {
        self.state().now += chrono::Duration::from_std(time).unwrap();
    }

    /// Search is this much behind from now on.
    pub fn search_lags(&self, lag: Duration) {
        let mut state = self.state();
        state.lag = chrono::Duration::from_std(lag).unwrap();
        state.seen.clear();
        if !lag.is_zero() {
            let now = (DateTime::<Utc>::MIN_UTC, state.contents.clone());
            state.seen.push_back(now);
        }
    }

    /// Changes every text that comes in later, also of comments, as Confluence does with what it doesn't like.
    pub fn on_save(&self, f: impl Fn(&mut Value) + Send + 'static) {
        self.state().on_save = Some(Box::new(f));
    }

    /// What a request answers that isn't in here, such as `GET /wiki/rest/api/template/page`.
    pub fn answer_with(&self, line: &str, status: u16, answer: Value) {
        let mut state = self.state();
        state.answers.insert(line.into(), (status, answer));
    }

    /// Method, address and decoded query of every request that came in.
    pub fn requests(&self) -> Vec<String> {
        self.state().requests.clone()
    }

    /// Confluence doesn't keep them for ever.
    pub fn forget_long_tasks(&self) {
        self.state().long_tasks.clear();
    }

    pub fn forget_requests(&self) {
        self.state().requests.clear();
    }

    /// Does a request as this person, without the network, a trouble or a line in `requests`.
    pub fn send(&self, line: &str, body: Value) -> Answer {
        let mut state = self.state();
        let (method, address) = line.split_once(' ').unwrap();
        let mut ask = Ask::new(method, address);
        (ask.body, ask.safe) = (body, true);
        let out = state.signed_out.iter().any(|it| it == self.account);
        ask.who = (!out).then(|| self.account.into());
        state.act(&ask)
    }

    /// A panic here is on a thread that no test looks at, so it is kept for the end.
    fn guarded<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        done.map_err(|why| {
            let text = why.downcast_ref::<String>().cloned();
            let text = text.or_else(|| Some(why.downcast_ref::<&str>()?.to_string()));
            self.state().problems.push(text.unwrap_or_default());
        })
        .ok()
    }

    fn answer(&self, mut request: Request) {
        let Some(mut ask) = Ask::read(&mut request) else {
            // The other side gave up halfway.
            return;
        };
        let line = format!("{} {}", ask.method, request.url());
        let (delay, before) = {
            let mut state = self.state();
            let words = ask
                .query
                .iter()
                .map(|(name, value)| format!("{name}={value}"));
            let words: Vec<_> = words.collect();
            let path = request.url().split('?').next().unwrap();
            let words = [vec![format!("{} {path}", ask.method)], words].concat();
            state.requests.push(words.join(" "));
            (state.delay, state.hooks(&line, false))
        };
        std::thread::sleep(delay);
        for hook in before {
            self.guarded(|| hook(self));
        }
        let done = self.guarded(|| {
            let mut state = self.state();
            let state = &mut *state;
            ask.who = who(&request).filter(|it| !state.signed_out.contains(it));
            let mut at = state.troubles_at.iter();
            let at = at.position(|(part, _)| line.contains(part));
            let trouble = match at {
                Some(at) => Some(state.troubles_at.remove(at).1),
                None if ask.changes() => state.troubles.pop_front(),
                None => None,
            };
            match trouble {
                Some(Trouble::Refuse(status, why)) => (ask.refusal(status, why), None),
                Some(Trouble::SlowDown(wait)) => {
                    (ask.refusal(429, "Too many requests"), Some(wait))
                }
                Some(Trouble::LoseBefore) => {
                    state.lost.push_back(ask);
                    ((0, Value::Null), None)
                }
                Some(Trouble::LoseAfter) => {
                    state.act(&ask);
                    ((0, Value::Null), None)
                }
                Some(Trouble::DoAndAnswer(status)) => {
                    state.act(&ask);
                    ((status, json!({})), None)
                }
                None => (state.act(&ask), None),
            }
        });
        let ((status, answer), wait) = done.unwrap_or(((501, Value::Null), None));
        let after = self.state().hooks(&line, true);
        for hook in after {
            self.guarded(|| hook(self));
        }
        respond(request, status, &answer, wait);
    }
}

fn respond(request: Request, status: u16, answer: &Value, wait: Option<u64>) {
    if status == 0 {
        // Not an answer at all, so to the client the connection is broken.
        let mut connection = request.into_writer();
        let _ = connection.write_all(b"lost\r\n\r\n");
        let _ = connection.flush();
        return;
    }
    let text = match (status, answer) {
        (302, _) | (_, Value::Null) => String::new(),
        (_, Value::String(text)) => text.clone(),
        (_, answer) => answer.to_string(),
    };
    let mut response = Response::from_string(text).with_status_code(status);
    let mut header = |name: &str, value: &str| {
        response.add_header(Header::from_bytes(name, value).unwrap());
    };
    if status == 302 {
        header("Location", answer["location"].as_str().unwrap());
    }
    if let Some(wait) = wait {
        header("Retry-After", &wait.to_string());
    }
    let _ = request.respond(response);
}

fn header(request: &Request, name: &'static str) -> Option<String> {
    let mut all = request.headers().iter();
    let found = all.find(|it| it.field.equiv(name))?;
    Some(found.value.as_str().into())
}

fn who(request: &Request) -> Option<String> {
    let login = header(request, "Authorization")?;
    let mut all = PEOPLE.iter();
    let found = all.find(|(_, _, email)| {
        let login_of = BASE64_STANDARD.encode(format!("{email}:made-up-token"));
        login == format!("Basic {login_of}")
    })?;
    Some(found.0.into())
}

fn person(account: &str) -> (&'static str, &'static str, &'static str) {
    let found = PEOPLE.iter().find(|it| it.0 == account);
    *found.unwrap_or_else(|| panic!("nobody has the account {account}"))
}

impl Ask {
    fn new(method: &str, address: &str) -> Ask {
        let url = Url::parse("http://site").unwrap().join(address).unwrap();
        // Labels and names can have a slash or a space in them.
        let path = url.path();
        let path = match path.strip_prefix("/wiki/api/v2/") {
            Some(rest) => format!("v2/{rest}"),
            None => match path.strip_prefix("/wiki/rest/api/") {
                Some(rest) => format!("v1/{rest}"),
                None => path.into(),
            },
        };
        Ask {
            method: method.into(),
            path,
            query: url.query_pairs().into_owned().collect(),
            body: Value::Null,
            file: None,
            safe: false,
            who: None,
        }
    }

    /// `None` when it doesn't come in whole.
    fn read(request: &mut Request) -> Option<Ask> {
        let mut ask = Ask::new(request.method().as_str(), request.url());
        let kind = header(request, "Content-Type").unwrap_or_default();
        ask.safe = kind == "application/json"
            || header(request, "X-Atlassian-Token").is_some_and(|it| it == "no-check");
        let mut body = Vec::new();
        request.as_reader().read_to_end(&mut body).ok()?;
        match kind.strip_prefix("multipart/form-data; boundary=") {
            Some(line) => ask.file = Some(files::in_form(&body, line)?),
            None => ask.body = serde_json::from_slice(&body).unwrap_or_default(),
        }
        Some(ask)
    }

    /// Whether it changes something. The others only ask, whatever their method.
    fn changes(&self) -> bool {
        let asks = ["v2/users-bulk", "v1/contentbody/convert"];
        self.method != "GET" && !asks.iter().any(|it| self.path.starts_with(it))
    }

    /// The two APIs say in their own way that they don't do something.
    fn refusal(&self, status: u16, why: &str) -> Answer {
        if !self.is_new() {
            return (status, json!({"statusCode": status, "message": why}));
        }
        let code = match status {
            // A code of its own.
            _ if why.contains('_') && why.to_uppercase() == why => why,
            400 => "BAD_REQUEST",
            403 => "FORBIDDEN",
            404 => "NOT_FOUND",
            409 => "CONFLICT",
            429 => "TOO_MANY_REQUESTS",
            _ => "INTERNAL_SERVER_ERROR",
        };
        let one = json!({"status": status, "code": code, "title": why, "detail": null});
        (status, json!({"errors": [one]}))
    }

    /// What the old API gives for a request that it understands and doesn't do.
    fn bad(&self, why: &str) -> Answer {
        let why = format!(
            "com.atlassian.confluence.api.service.exceptions.api.BadRequestException: {why}"
        );
        let (status, mut answer) = self.refusal(400, &why);
        answer["data"] =
            json!({"authorized": true, "valid": true, "errors": [], "successful": true});
        (status, answer)
    }

    /// The same for something that isn't there.
    fn missing(&self, why: &str) -> Answer {
        let why =
            format!("com.atlassian.confluence.api.service.exceptions.api.NotFoundException: {why}");
        let (status, mut answer) = self.refusal(404, &why);
        answer["data"] =
            json!({"authorized": true, "valid": true, "errors": [], "successful": true});
        (status, answer)
    }

    fn not_found(&self) -> Answer {
        self.refusal(404, "Not Found")
    }
}

/// Method, the parts of the address, and what can be in the query.
type Documented = (&'static str, Vec<&'static str>, Vec<&'static str>);

/// `GET /wiki/api/v2/pages/{id}?body-format&version`, one per line. A `!` before the `?` says that
/// it goes away. Made from the two descriptions that Atlassian publishes, on 2026-12-27:
/// <https://dac-static.atlassian.com/cloud/confluence/openapi-v2.v3.json> and `swagger.v3.json`.
static DOCUMENTED: LazyLock<Vec<Documented>> = LazyLock::new(|| {
    let all = include_str!("fake_wiki/documented.txt").lines();
    let all = all.filter(|line| !line.contains(" !"));
    all.map(|line| {
        let (line, query) = line.split_once('?').unwrap_or((line, ""));
        let (method, path) = line.split_once(' ').unwrap();
        let path = path.trim_start_matches('/').split('/').collect();
        (method, path, query.split('&').collect())
    })
    .collect()
});

/// What is wrong with a request, by the documentation.
fn undocumented(ask: &Ask) -> Option<String> {
    if ask.path == "/rest/api/3/myself" {
        return None;
    }
    let path = match ask.path.split_once('/') {
        Some(("v2", rest)) => format!("wiki/api/v2/{rest}"),
        Some(("v1", rest)) => format!("wiki/rest/api/{rest}"),
        _ => ask.path.clone(),
    };
    let path: Vec<_> = path.split('/').collect();
    let fits = |(method, known, _): &&Documented| {
        let mut pairs = known.iter().zip(&path);
        let fits = pairs.all(|(known, it)| known == it || known.starts_with('{') && !it.is_empty());
        *method == ask.method && known.len() == path.len() && fits
    };
    let known: Vec<_> = DOCUMENTED.iter().filter(fits).collect();
    if known.is_empty() {
        return Some("isn't documented".into());
    }
    let mut names = ask.query.iter().map(|(name, _)| &**name);
    let other = names.find(|name| !known.iter().any(|(_, _, query)| query.contains(name)))?;
    Some(format!("has `{other}`, which isn't documented"))
}

/// What the fake looks at in the query. The rest fails, or a test passes on an answer that ignored
/// its question.
fn worked_out(ask: &Ask) -> Vec<&'static str> {
    let (method, path) = ask.parts();
    let list = ["cursor", "limit"];
    let texts = ["cursor", "limit", "sort", "body-format"];
    match (method, path.as_slice()) {
        ("POST", ["v2", "pages" | "blogposts"]) => vec!["private", "root-level"],
        ("DELETE", ["v2", "pages" | "blogposts", _]) => vec!["purge", "draft"],
        ("GET", ["v2", "pages" | "blogposts"]) => [
            &texts[..],
            &["id", "space-id", "status", "title", "subtype"],
        ]
        .concat(),
        ("GET", ["v2", "spaces", _, "pages" | "blogposts"]) => {
            [&texts[..], &["status", "title"]].concat()
        }
        ("GET", ["v2", "pages" | "blogposts", _]) => vec![
            "body-format",
            "get-draft",
            "version",
            "include-labels",
            "include-properties",
            "include-operations",
            "include-likes",
            "include-versions",
            "include-favorited-by-current-user-status",
            "include-collaborators",
            "include-direct-children",
        ],
        ("GET", ["v2", "spaces"]) => [
            &list[..],
            &[
                "keys",
                "ids",
                "type",
                "status",
                "favorited-by",
                "description-format",
            ],
        ]
        .concat(),
        ("GET", ["v2", "spaces", _]) => {
            vec!["include-operations", "include-labels", "description-format"]
        }
        ("GET", ["v2", "folders" | "whiteboards" | "databases" | "embeds", _]) => {
            vec!["include-operations"]
        }
        ("GET", ["v2", "tasks"]) => [&list[..], &["body-format"], &around::TASK_FILTERS].concat(),
        (_, ["v2", "tasks", _]) => vec!["body-format"],
        ("GET", ["v2", .., "attachments"]) => {
            [&list[..], &["sort", "status", "mediaType", "filename"]].concat()
        }
        // The width changes nothing about a picture. A film and a document come as large as that.
        ("GET", [.., "download"]) => vec!["version", "status", "width"],
        ("GET", ["v2", .., "inline-comments"]) => [&texts[..], &["resolution-status"]].concat(),
        ("GET", ["v2", .., "footer-comments"]) => texts.into(),
        ("GET", ["v2", "inline-comments" | "footer-comments", _, "children"]) => texts.into(),
        ("GET", ["v2", "inline-comments" | "footer-comments", _]) => vec!["body-format"],
        ("GET", ["v2", "attachments", _, "labels"]) => [&list[..], &["prefix"]].concat(),
        ("GET", [.., "versions"]) => [&list[..], &["body-format"]].concat(),
        ("GET", [.., "descendants"]) => [&list[..], &["depth"]].concat(),
        (_, [.., "properties"]) => [&list[..], &["key"]].concat(),
        (_, [.., "permissions"]) => [
            &list[..],
            &[
                "operation",
                "principal-type",
                "principal-id",
                "allow-self-lockout",
            ],
        ]
        .concat(),
        (_, [.., "restriction-state"]) => vec!["allow-self-lockout"],
        ("GET", ["v1", "search"]) => [
            &list[..],
            &["cql", "expand", "excerpt", "includeArchivedSpaces"],
        ]
        .concat(),
        ("GET", ["v1", "search", "user"]) => [&list[..], &["cql", "expand"]].concat(),
        ("GET", ["v1", "user", "memberof"]) => [&list[..], &["accountId"]].concat(),
        ("GET", ["v1", "group", "by-id"]) => vec!["id"],
        ("GET", ["v1", "group", "picker"]) => [&list[..], &["query"]].concat(),
        ("GET", ["v1", .., "search"]) => [&list[..], &["cql", "expand"]].concat(),
        ("POST", ["v1", .., "copy"]) => vec!["expand"],
        (_, ["v1", "content", _, "label"]) => vec!["name"],
        ("DELETE", ["v1", "space", _, "label"]) => vec!["name", "prefix"],
        (_, ["v1", "user", "watch", ..]) => vec!["accountId"],
        ("GET", ["v1", "analytics", ..]) => vec!["fromDate"],
        // It always has the text.
        ("GET", ["v1", "template", "page" | "blueprint"]) => {
            vec!["spaceKey", "limit", "start", "expand"]
        }
        ("GET", ["v1", "template", _] | ["v1", "user", "current"]) => vec!["expand"],
        // A page and its draft have one status here, and a file of a draft is one of its page.
        (_, ["v1", "content", _, "state"] | ["v1", .., "attachment"]) => vec!["status"],
        ("GET", _) => list.into(),
        _ => Vec::new(),
    }
}

impl State {
    /// Does a request, and gives its answer.
    fn act(&mut self, ask: &Ask) -> Answer {
        let line = format!("{} {}", ask.method, ask.path);
        if let Some(what) = undocumented(ask) {
            panic!("{line} {what}");
        }
        if ask.path == "/rest/api/3/myself" {
            return match &ask.who {
                Some(who) => (
                    200,
                    json!({"accountId": who, "displayName": person(who).1,
                    "timeZone": "Europe/Amsterdam"}),
                ),
                None => (
                    401,
                    "Client must be authenticated to access this resource.".into(),
                ),
            };
        }
        // This one has its own words for nobody.
        if let Some(answer) = self.convert(ask) {
            return answer;
        }
        if ask.who.is_none() {
            return match ask.is_new() {
                true => ask.not_found(),
                false => ask.refusal(
                    403,
                    "com.atlassian.confluence.mvc.rest.common.exception.\
                    StacklessResponseStatusException: 403 FORBIDDEN \"Request rejected because \
                    caller cannot access Confluence\"",
                ),
            };
        }
        // A page elsewhere can send this one from a browser, and none of the other methods.
        if ask.method == "POST" && !ask.is_new() && !ask.safe {
            return (403, "XSRF check failed".into());
        }
        let path = ask.path.replacen("v2/", "/wiki/api/v2/", 1);
        let path = path.replacen("v1/", "/wiki/rest/api/", 1);
        if let Some(answer) = self.answers.get(&format!("{} {path}", ask.method)) {
            return answer.clone();
        }
        let known = worked_out(ask);
        if let Some((name, _)) = ask.query.iter().find(|(it, _)| !known.contains(&&**it)) {
            panic!("{line}: the fake doesn't work out `{name}` yet");
        }
        if let Some(refused) = self.refused(ask) {
            return refused;
        }
        if ask.changes() {
            self.now += chrono::Duration::seconds(1);
        }
        let answer = self.pages(ask);
        let answer = answer.or_else(|| self.spaces(ask));
        let answer = answer.or_else(|| self.lists(ask));
        let answer = answer.or_else(|| self.comments(ask));
        let answer = answer.or_else(|| self.files(ask));
        let answer = answer.or_else(|| self.databases(ask));
        let answer = answer.or_else(|| self.tree(ask));
        // Before the one that takes every number for content.
        let answer = answer.or_else(|| self.templates(ask));
        let answer = answer.or_else(|| self.around(ask));
        if ask.changes() {
            self.remember();
        }
        answer.unwrap_or_else(|| {
            panic!("{line} isn't in the fake Confluence yet. Add it, or use `answer_with`")
        })
    }

    /// For search, which sees it later.
    fn remember(&mut self) {
        if !self.lag.is_zero() {
            self.seen.push_back((self.now, self.contents.clone()));
        }
    }

    /// The site has several ranges, so a newer one can be lower.
    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        [30_000_000, 10_000_000, 20_000_000][self.last_id as usize % 3] + self.last_id
    }

    /// Those whose turn it is.
    fn hooks(&mut self, line: &str, after: bool) -> Vec<Hook> {
        for it in &mut self.arounds {
            if it.after == after && line.contains(&it.part) {
                it.left -= 1;
            }
        }
        let now = self.arounds.extract_if(.., |it| it.left == 0);
        now.map(|it| it.hook).collect()
    }
}

fn time(at: DateTime<Utc>) -> Value {
    json!(at.to_rfc3339_opts(SecondsFormat::Millis, true))
}
