mod clone;
mod comment;
mod drag;
mod link;
mod many;
mod move_item;
mod people;
mod remove;

use std::{collections::VecDeque, sync::Mutex};

use chrono::{DateTime, Local, TimeDelta};
use gpui_kit::{
    MouseButton, TestAppContext,
    test::{ClickOptions, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    ask::{Among, FieldKind, FormField},
    development::PullRequest,
    edits::{EditState, WebLink},
    facts::Named,
    model::{RefKind, Reference},
    query::{Columns, Suggestion},
    site_changes::{ChangeError, RelatedWork, SiteChange},
    store::Store,
    sync::SyncEvent,
};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, area, cards, changed, click_label, has_label, is_on_screen, item, news,
        person, press, settings, start, store, type_text,
    },
    testing::TestApp,
};

pub(crate) type Answer<T> = Result<T, ApiError>;

/// Ids of work items, and where the next page starts.
type Page = (Vec<u64>, Option<String>);
/// A work type with its fields and statuses.
type Creatable = (Named, Vec<FormField>, Vec<StatusRef>);
/// The agents of each column.
type ByColumn = Vec<(String, Vec<Person>)>;

/// Jira, as far as questions go.
#[derive(Default)]
pub(crate) struct Fake {
    pub moves: Mutex<Option<Vec<Transition>>>,
    pub form: Mutex<Option<Vec<FormField>>>,
    pub edit_form: Mutex<Option<Vec<FormField>>>,
    pub people: Mutex<Vec<Person>>,
    /// The texts that people were looked for with.
    pub asked: Mutex<Vec<String>>,
    /// The work items that Jira has under a key.
    pub keys: Mutex<HashMap<String, u64>>,
    /// The next answer to a query. Without one, Jira is offline.
    pub answer: Mutex<Option<Answer<Vec<u64>>>>,
    /// The next pages of a query, the first one first. Without one, Jira is offline.
    pub pages: Mutex<VecDeque<Answer<Page>>>,
    /// Per filter, or for the account. Without one, Jira is offline.
    pub columns: Mutex<HashMap<Option<String>, Columns>>,
    /// The agents of every board, by column. Without them, Jira is offline.
    pub agents: Mutex<Option<ByColumn>>,
    /// The next answers to changes, the first one first. Without one, Jira is offline.
    pub changing: Mutex<VecDeque<Result<Option<String>, ChangeError>>>,
    /// What was sent.
    pub changes: Mutex<Vec<SiteChange>>,
    /// What someone can create in every space: the work types, with their fields and statuses.
    pub creates: Mutex<Vec<Creatable>>,
    /// The links to other sites of every work item. Without them, Jira is offline.
    pub web_links: Mutex<Option<Vec<WebLink>>>,
    /// What is linked to every version. Without it, Jira is offline.
    pub related: Mutex<Option<Vec<RelatedWork>>>,
    /// The roles of every space.
    pub roles: Mutex<Vec<Named>>,
    /// Whether everyone sees new filters, as this person chose in Jira.
    pub shares_new_ones: Mutex<bool>,
    /// The rows that someone had Jirst go on with. The answers are in `changing`.
    pub went_on: Mutex<Vec<i64>>,
    /// The attachments that the pictures in a text are, for every text. Without them, Jira is
    /// offline.
    pub pictures: Mutex<Option<Vec<String>>>,
    /// Who watches every work item, and who voted for it. Without them, Jira is offline.
    pub watchers: Mutex<Option<Vec<Person>>>,
    pub voters: Mutex<Option<Vec<Person>>>,
    /// The plans that Jira has. Without them, Jira is offline.
    pub plans: Mutex<Option<Vec<Named>>>,
    /// Of every work item. Without them, Jira is offline.
    pub pull_requests: Mutex<Option<Vec<PullRequest>>>,
    /// The pages in Confluence. Without them, it is offline.
    pub confluence: Mutex<Option<Vec<jirst_core::ask::Page>>>,
}

impl Questions for Fake {
    fn column_agents(&self, board: &str) -> Answer<Vec<(String, Vec<Person>)>> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("agents of {board}"));
        self.agents.lock().unwrap().clone().ok_or(ApiError::Offline)
    }
    fn pull_requests(&self, _: u64) -> Answer<Vec<PullRequest>> {
        let all = self.pull_requests.lock().unwrap();
        all.clone().ok_or(ApiError::Offline)
    }
    fn transitions(&self, _: u64) -> Answer<Vec<Transition>> {
        self.moves.lock().unwrap().clone().ok_or(ApiError::Offline)
    }
    fn form(&self, _: u64, _: &str) -> Answer<Vec<FormField>> {
        self.form.lock().unwrap().clone().ok_or(ApiError::Offline)
    }
    fn edit_form(&self, _: u64) -> Answer<Vec<FormField>> {
        let form = self.edit_form.lock().unwrap().clone();
        let form = form.or_else(|| self.form.lock().unwrap().clone());
        form.ok_or(ApiError::Offline)
    }
    fn web_links(&self, _: u64) -> Answer<Vec<WebLink>> {
        self.web_links
            .lock()
            .unwrap()
            .clone()
            .ok_or(ApiError::Offline)
    }
    fn page_title(&self, page: &str) -> Answer<Option<String>> {
        self.asked.lock().unwrap().push(format!("page {page}"));
        let pages = self.confluence.lock().unwrap().clone();
        let mut pages = pages.ok_or(ApiError::Offline)?.into_iter();
        Ok(pages.find(|it| it.id == page).map(|it| it.title))
    }
    fn find_pages(&self, text: &str) -> Answer<Vec<jirst_core::ask::Page>> {
        let pages = self.confluence.lock().unwrap().clone();
        let mut pages = pages.ok_or(ApiError::Offline)?;
        pages.retain(|it| it.title.to_lowercase().contains(&text.to_lowercase()));
        Ok(pages)
    }
    fn assignable(&self, _: Among, text: &str) -> Answer<Vec<Person>> {
        self.asked.lock().unwrap().push(text.into());
        let people = self.people.lock().unwrap().clone();
        let fits = |it: &Person| it.name.to_lowercase().contains(text);
        Ok(people.into_iter().filter(fits).collect())
    }
    fn mentionable(&self, _: Among, text: &str) -> Answer<Vec<Person>> {
        self.asked.lock().unwrap().push(text.into());
        let people = self.people.lock().unwrap().clone();
        let fits = |it: &Person| it.name.to_lowercase().contains(text);
        Ok(people.into_iter().filter(fits).collect())
    }
    fn query(&self, jql: &str, _: u32) -> Answer<Vec<u64>> {
        self.asked.lock().unwrap().push(jql.into());
        let answer = self.answer.lock().unwrap().take();
        answer.unwrap_or(Err(ApiError::Offline))
    }
    fn query_page(&self, jql: &str, _: Option<&str>) -> Answer<(Vec<u64>, Option<String>)> {
        self.asked.lock().unwrap().push(jql.into());
        let page = self.pages.lock().unwrap().pop_front();
        page.unwrap_or(Err(ApiError::Offline))
    }
    fn check(&self, _: &str) -> Answer<Vec<String>> {
        Ok(Vec::new())
    }
    fn suggestions(&self, _: &str, _: &str, _: Option<&str>) -> Answer<Vec<Suggestion>> {
        unreachable!()
    }
    fn columns(&self, filter: Option<&str>) -> Answer<Columns> {
        let columns = self.columns.lock().unwrap();
        let columns = columns.get(&filter.map(String::from));
        columns.cloned().ok_or(ApiError::Offline)
    }
    fn find_key(&self, key: &str) -> Answer<Option<u64>> {
        self.asked.lock().unwrap().push(key.into());
        Ok(self.keys.lock().unwrap().get(key).copied())
    }
    fn pictures(&self, _: u64, _: Option<&str>) -> Answer<Vec<String>> {
        let all = self.pictures.lock().unwrap().clone();
        all.ok_or(ApiError::Offline)
    }
    fn threads(&self, _: u64) -> Answer<jirst_core::ask::Threads> {
        Err(ApiError::Offline)
    }
    fn file(&self, _: &str, _: bool) -> Answer<Vec<u8>> {
        unreachable!()
    }
    fn change(&self, change: &SiteChange) -> Result<Option<String>, ChangeError> {
        self.changes.lock().unwrap().push(change.clone());
        let answer = self.changing.lock().unwrap().pop_front();
        answer.unwrap_or(Err(ChangeError::Offline))
    }
    fn go_on(&self, unfinished: i64) -> Result<Option<String>, ChangeError> {
        self.went_on.lock().unwrap().push(unfinished);
        let answer = self.changing.lock().unwrap().pop_front();
        answer.unwrap_or(Err(ChangeError::Offline))
    }
    fn related_work(&self, _: &str) -> Answer<Vec<RelatedWork>> {
        self.related
            .lock()
            .unwrap()
            .clone()
            .ok_or(ApiError::Offline)
    }
    fn watchers(&self, _: u64) -> Answer<Vec<Person>> {
        let all = self.watchers.lock().unwrap().clone();
        all.ok_or(ApiError::Offline)
    }
    fn voters(&self, _: u64) -> Answer<Vec<Person>> {
        let all = self.voters.lock().unwrap().clone();
        all.ok_or(ApiError::Offline)
    }
    fn people_on_site(&self, text: &str) -> Answer<Vec<Person>> {
        self.mentionable(Among::Space(""), text)
    }
    fn groups(&self, _: &str) -> Answer<Vec<Named>> {
        Ok(vec![named("g", "Installers")])
    }
    fn roles(&self, _: &str) -> Answer<Vec<Named>> {
        Ok(self.roles.lock().unwrap().clone())
    }
    fn shares_new_ones(&self) -> Answer<bool> {
        Ok(*self.shares_new_ones.lock().unwrap())
    }
    fn jira_plans(&self) -> Answer<Vec<Named>> {
        self.plans.lock().unwrap().clone().ok_or(ApiError::Offline)
    }
    fn jira_plan(&self, id: &str) -> Answer<jirst_core::plan::Taken> {
        let plan = jirst_core::plan::Plan {
            name: format!("From Jira {id}"),
            ..Default::default()
        };
        let left_out = vec!["A custom source".into()];
        Ok(jirst_core::plan::Taken { plan, left_out })
    }
    fn work_types(&self, _: &str) -> Answer<Vec<Named>> {
        let all = self.creates.lock().unwrap();
        match all.is_empty() {
            true => Err(ApiError::Offline),
            false => Ok(all.iter().map(|it| it.0.clone()).collect()),
        }
    }
    fn create_form(&self, _: &str, work_type: &str) -> Answer<Vec<FormField>> {
        let all = self.creates.lock().unwrap();
        let found = all.iter().find(|it| *it.0.id == *work_type);
        found.map(|it| it.1.clone()).ok_or(ApiError::Offline)
    }
    fn statuses(&self, _: &str) -> Answer<Vec<(Named, Vec<StatusRef>)>> {
        let all = self.creates.lock().unwrap();
        Ok(all.iter().map(|it| (it.0.clone(), it.2.clone())).collect())
    }
}

pub(crate) fn named(id: &str, name: &str) -> Named {
    Named {
        id: id.into(),
        name: name.into(),
    }
}

pub(crate) fn status(id: usize) -> StatusRef {
    let (name, category) = match id {
        TO_DO => ("To do", "new"),
        DOING => ("Doing", "indeterminate"),
        _ => ("Done", "done"),
    };
    let id = id.to_string();
    StatusRef::of(&json!({"id": id, "name": name, "statusCategory": {"key": category}})).unwrap()
}

use jirst_core::edits::StatusRef;

fn transition(id: &str, name: &str, to: usize, has_form: bool) -> Transition {
    Transition {
        id: id.into(),
        name: name.into(),
        to: status(to),
        has_form,
        looped: false,
    }
}

fn who(id: &str, name: &str) -> Value {
    person(id, name)["assignee"].clone()
}

fn moves() -> Vec<Transition> {
    let mut remind = transition("4", "Remind", TO_DO, false);
    remind.looped = true;
    vec![
        transition("1", "Pick up", DOING, false),
        transition("2", "Done", DONE, true),
        remind,
    ]
}

/// Work items 1 and 2, to do. Kim and Lee work in the space, on 2 and 3.
pub(crate) fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let with = |status: usize, who: Value| json!({"status": super::tests::status(status).json, "assignee": who});
    let items = vec![
        item(1, TO_DO, with(TO_DO, Value::Null)),
        item(2, TO_DO, with(TO_DO, who("kim", "Kim"))),
        item(3, DOING, with(DOING, who("lee", "Lee"))),
    ];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let all = moves();
        store.save_transitions(1, "0", &all).unwrap();
        store.save_transitions(2, "0", &all).unwrap();
    });
    app
}

pub(crate) fn jira(app: &mut TestApp, fake: Fake) -> Arc<Fake> {
    let fake = Arc::new(fake);
    let to_ask = fake.clone();
    app.shell()
        .update(app.cx, |shell, _| shell.editing.questions = Some(to_ask));
    fake
}

/// Does something with the shell as a click would.
pub(crate) fn with<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
) -> R {
    let shell = app.shell();
    let done = app.window(|window, cx| shell.update(cx, |shell, cx| act(shell, window, cx)));
    app.settle();
    done
}

pub(crate) fn choose_status(app: &mut TestApp, id: u64) {
    with(app, |shell, window, cx| shell.choose_status(id, window, cx));
}

pub(crate) fn choose_assignee(app: &mut TestApp, id: u64) {
    with(app, |shell, window, cx| {
        shell.choose_assignee(id, window, cx)
    });
}

pub(crate) fn edits(app: &mut TestApp) -> Vec<Edit> {
    store(app, |store| store.edits().unwrap())
}

/// What a screen reader hears of the rows of the open menu.
pub(crate) fn rows(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let rows = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with("list-item-"))
        });
        rows.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

/// Puts an edit in a state, as sync would.
fn set(app: &mut TestApp, id: i64, state: EditState, arrived: bool, next: Option<DateTime<Utc>>) {
    let act = |store: &mut Store| store.set_edit_state(id, state, arrived, next).unwrap();
    store(app, act);
    news(app, changed(&[1]));
}

fn move_1(app: &mut TestApp) -> i64 {
    let change = Change::Status {
        from: status(TO_DO),
        to: status(DOING),
        transition: "1".into(),
        form: None,
    };
    with(app, |shell, _, cx| assert!(shell.edit(1, change, cx)));
    edits(app)[0].id
}

pub(crate) fn pending(app: &mut TestApp) {
    app.wait(std::time::Duration::from_secs(1));
    app.click("pending");
}

/// The row in the list of pending edits.
pub(crate) fn row(app: &mut TestApp) -> String {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            it.label().is_some() && last.is_some_and(|id| id.starts_with("edit-"))
        });
        all.map(|it| it.label().unwrap().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

pub(crate) fn choice(names: &[&str]) -> FieldKind {
    let all = names.iter().enumerate().map(|(at, name)| Named {
        id: at.to_string().into(),
        name: (*name).into(),
    });
    FieldKind::Choice(all.collect())
}

pub(crate) fn field(id: &str, name: &str, required: bool, kind: FieldKind) -> FormField {
    FormField {
        id: id.into(),
        name: name.into(),
        required,
        kind,
        default: None,
        operations: Vec::new(),
    }
}

#[gpui_kit::test]
fn status_changes_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(cards(&mut app), [vec![1, 2], vec![3], vec![]]);
    choose_status(&mut app, 1);
    click_label(&mut app, "Pick up, to Doing");
    // No news from Jira yet.
    assert_eq!(cards(&mut app), [vec![2], vec![1, 3], vec![]]);
    assert!(!is_on_screen(&mut app, "floating"));
    assert_eq!(edits(&mut app).len(), 1);
}

#[gpui_kit::test]
fn status_menu(cx: &mut TestAppContext) {
    let mut app = open(cx);
    choose_status(&mut app, 1);
    let expected = [
        "To do, chosen",
        "Pick up, to Doing",
        "Done, asks for more information",
        "Remind",
    ];
    assert_eq!(rows(&mut app), expected);
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(cards(&mut app)[DOING], [1, 3]);

    // The check mark is at what shows, and the first one takes the edit back.
    choose_status(&mut app, 1);
    let expected = ["To do, undo your change", "Pick up, to Doing, chosen"];
    assert_eq!(rows(&mut app)[..2], expected);
    press(&mut app, "up");
    press(&mut app, "enter");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
    assert!(edits(&mut app).is_empty());

    // An action changes nothing on the screen.
    choose_status(&mut app, 1);
    click_label(&mut app, "Remind");
    assert!(matches!(&edits(&mut app)[0].change, Change::Action { name, .. } if name == "Remind"));

    store(&mut app, |store| {
        store.save_transitions(2, "0", &[]).unwrap()
    });
    choose_status(&mut app, 2);
    assert!(has_label(&mut app, "You can't move this work item"));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "floating"));
}

#[gpui_kit::test]
fn unknown_transitions(cx: &mut TestAppContext) {
    let mut app = open(cx);
    choose_status(&mut app, 3);
    let offline = "Jirst doesn't know where this can go yet, and there's no connection";
    assert!(has_label(&mut app, offline));
    press(&mut app, "escape");

    let fake = Fake {
        moves: Mutex::new(Some(vec![transition("9", "Send back", TO_DO, false)])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |shell, cx| shell.choose_status(3, window, cx)));
    assert!(has_label(&mut app, "Asking Jira…"));
    app.settle();
    assert!(!has_label(&mut app, "Asking Jira…"));
    assert_eq!(rows(&mut app), ["Doing, chosen", "Send back, to To do"]);
}

fn done(app: &mut TestApp, fields: Vec<FormField>) {
    jira(
        app,
        Fake {
            form: Mutex::new(Some(fields)),
            ..Fake::default()
        },
    );
    with(app, |shell, window, cx| {
        shell.move_to(1, moves().remove(1), None, window, cx)
    });
}

#[gpui_kit::test]
fn form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fields = || {
        vec![
            field(
                "resolution",
                "Resolution",
                true,
                choice(&["Fixed", "Won't do"]),
            ),
            field("customfield_9", "Hours", false, FieldKind::Number),
        ]
    };
    done(&mut app, fields());
    assert!(edits(&mut app).is_empty());
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
    // Required fields are checked before anything is sent.
    app.click("send-form");
    assert!(edits(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "send-form"));
    app.click("cancel");
    app.wait(std::time::Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "send-form"));
    assert!(edits(&mut app).is_empty());

    done(&mut app, fields());
    app.click("edit-resolution");
    type_text(&mut app, "fixed");
    press(&mut app, "enter");
    app.click("edit-customfield_9");
    type_text(&mut app, "x");
    app.click("send-form");
    assert!(has_label(&mut app, "Hours. Enter a number"));
    assert!(edits(&mut app).is_empty());
    press(&mut app, "backspace");
    type_text(&mut app, "2,5");
    click_label(&mut app, "Comment");
    type_text(&mut app, "It works");
    press(&mut app, "secondary-enter");
    let edits = edits(&mut app);
    let Change::Status {
        form: Some(form), ..
    } = &edits[0].change
    else {
        panic!("{:?}", edits[0])
    };
    assert!(form["resolution"]["id"].is_string());
    assert_eq!(form["customfield_9"], 2.5);
    let Change::AddComment { body, .. } = &edits[1].change else {
        panic!("{:?}", edits[1])
    };
    assert_eq!(jirst_core::adf::plain(body), "It works");
    assert_eq!(edits[1].after, [edits[0].id]);
    assert_eq!(cards(&mut app)[DONE], [1]);
}

/// The form of a move has the same editors as the panel.
#[gpui_kit::test]
fn forms_use_them(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let named = |id: &str, name: &str| Named {
        id: id.into(),
        name: name.into(),
    };
    let FieldKind::Choice(two) = choice(&["One", "Two"]) else {
        unreachable!()
    };
    let cascade = FieldKind::Cascade(vec![(named("7", "Fruit"), two.clone())]);
    // Each with what someone types.
    let kinds = [
        ("choice", FieldKind::Choice(two.clone()), "two"),
        ("cascade", cascade, "fruit - one"),
        ("due", FieldKind::Date, "2026-12-24"),
        ("timeoriginalestimate", FieldKind::Time, "1,5h"),
        ("person", FieldKind::Person, "lee"),
        ("url", FieldKind::Url, "https://example.com"),
    ];
    let fields = kinds.iter().map(|(id, kind, _)| {
        assert!(crate::fields::can_edit(kind, false));
        field(id, id, true, kind.clone())
    });
    let mut fields: Vec<_> = fields.collect();
    fields.push(field("goals", "Goals", false, FieldKind::Unknown));
    done(&mut app, fields);
    assert!(has_label(&mut app, "Not shown here: Goals"));
    for (id, _, text) in &kinds {
        app.click(format!("edit-{id}"));
        type_text(&mut app, text);
        app.wait(std::time::Duration::from_millis(300));
        press(&mut app, "enter");
        app.window(|_, _| {});
    }
    // Enter in the last one sent it.
    let edits = edits(&mut app);
    let Change::Status {
        form: Some(form), ..
    } = &edits[0].change
    else {
        panic!("{:?}", edits[0])
    };
    assert_eq!(form["choice"]["id"], "1");
    let cascade = &form["cascade"];
    assert_eq!(
        (&cascade["id"], &cascade["child"]["id"]),
        (&json!("7"), &json!("0"))
    );
    assert_eq!(form["due"], "2026-12-24");
    assert_eq!(form["timeoriginalestimate"], 5400);
    assert_eq!(form["person"]["accountId"], "lee");
    assert_eq!(form["url"], "https://example.com");
}

/// Alpha is a service space now, and a request has this field.
pub(crate) const REQUEST: &str = "customfield_10010";

pub(crate) fn service_space(app: &mut TestApp) {
    store(app, |store| {
        let space = Reference {
            kind: RefKind::Space,
            id: "1".into(),
            name: "Alpha".into(),
            json: json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"}),
        };
        store.replace_references(RefKind::Space, &[space]).unwrap();
        let field = Reference {
            kind: RefKind::Field,
            id: REQUEST.into(),
            name: "Request Type".into(),
            json: json!({"id": REQUEST,
                "schema": {"custom": "com.atlassian.servicedesk:vp-origin"}}),
        };
        store.save_references(&[field]).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
}

#[gpui_kit::test]
fn form_in_a_service_space(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let request = json!({"status": status(TO_DO).json, REQUEST: {"requestType": {"id": "1"}}});
    let mut request = item(1, TO_DO, request);
    request.updated = Utc::now() + TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[request]).unwrap());
    service_space(&mut app);
    done(&mut app, vec![]);
    // Nothing is chosen, so the form can go without a comment.
    assert!(is_on_screen(&mut app, "add-note"));
    app.click("reply-to-customer");
    type_text(&mut app, "Solved");
    // The text goes along to a note, and what someone adds there isn't left out unasked.
    app.click("other-readers");
    type_text(&mut app, ", secretly");
    app.click("other-readers");
    app.click("send-form");
    assert!(edits(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "comment-problem"));
    app.click("send-form");
    let all = edits(&mut app);
    assert!(matches!(
        &all[1].change,
        Change::AddComment { to_customer: true, body, .. } if jirst_core::adf::plain(body) == "Solved"
    ));
}

/// The internal note of a refused move never becomes the start of a reply to the customer.
#[gpui_kit::test]
fn note_of_a_refused_move(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let request = json!({"status": status(TO_DO).json, REQUEST: {"requestType": {"id": "1"}}});
    let mut request = item(1, TO_DO, request);
    request.updated = Utc::now() + TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[request]).unwrap());
    service_space(&mut app);
    done(&mut app, vec![]);
    app.click("add-note");
    type_text(&mut app, "Secret");
    app.click("send-form");
    app.wait(std::time::Duration::from_secs(1));
    let id = edits(&mut app)[0].id;
    let reason = "Not now".into();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    done(&mut app, vec![]);
    app.click("other-readers");
    type_text(&mut app, "Hello");
    app.click("send-form");
    app.click("send-form");
    let all = edits(&mut app);
    assert!(!all.iter().any(|it| {
        matches!(&it.change, Change::AddComment { body, .. } if jirst_core::adf::plain(body).contains("Secret"))
    }));
    assert!(
        all.iter()
            .any(|it| matches!(&it.change, Change::AddComment { .. })),
        "{all:?}"
    );
}

#[gpui_kit::test]
fn form_with_an_unknown_field(cx: &mut TestAppContext) {
    let mut app = open(cx);
    done(
        &mut app,
        vec![field("worklog", "Log work", false, FieldKind::Unknown)],
    );
    assert!(has_label(&mut app, "Not shown here: Log work"));
    assert!(is_on_screen(&mut app, "send-form"));
    app.click("cancel");
    app.wait(std::time::Duration::from_secs(1));
    done(
        &mut app,
        vec![field("x", "Severity matrix", true, FieldKind::Unknown)],
    );
    assert!(has_label(
        &mut app,
        "Jirst can't fill in 'Severity matrix' yet"
    ));
    app.click("open-in-browser");
    assert!(app.cx.opened_url().unwrap().ends_with("/browse/AB-1"));
    assert!(!is_on_screen(&mut app, "send-form"));
}

#[gpui_kit::test]
fn form_offline(cx: &mut TestAppContext) {
    let mut app = open(cx);
    jira(&mut app, Fake::default());
    with(&mut app, |shell, window, cx| {
        shell.move_to(1, moves().remove(1), None, window, cx)
    });
    assert!(is_on_screen(&mut app, "ask-again"));
    assert!(!is_on_screen(&mut app, "send-form"));
    assert!(edits(&mut app).is_empty());
}

/// What someone filled in for a refused move comes back in the next form.
#[gpui_kit::test]
fn refused_answers_come_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fields = vec![field("customfield_9", "Reason", true, FieldKind::Text)];
    done(&mut app, fields.clone());
    type_text(&mut app, "Too late");
    click_label(&mut app, "Comment");
    type_text(&mut app, "Sorry");
    app.click("send-form");
    app.wait(std::time::Duration::from_secs(1));
    let id = edits(&mut app)[0].id;
    let reason = "Not today".into();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    done(&mut app, fields);
    app.click("send-form");
    let edits = edits(&mut app);
    assert_eq!(edits.len(), 2, "{edits:?}");
    let Change::Status {
        form: Some(form), ..
    } = &edits[0].change
    else {
        panic!("{:?}", edits[0])
    };
    assert_eq!(form["customfield_9"], "Too late");
    assert!(edits.iter().all(|it| it.state == EditState::Waiting));
}

#[gpui_kit::test]
fn assignee_menu(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let someone = |id: &str, name: &str, email: Option<&str>| Person {
        id: id.into(),
        name: name.into(),
        email: email.map(String::from),
    };
    let people = vec![
        someone("kim", "Kim", Some("kim@one.example")),
        someone("kim2", "Kim", Some("kim@two.example")),
        someone("zed", "Zed", Some("zed@one.example")),
    ];
    let fake = jira(
        &mut app,
        Fake {
            people: Mutex::new(people),
            ..Fake::default()
        },
    );
    choose_assignee(&mut app, 1);
    let me = "Aleksandra Wiśniewska-Kowalczyk van den Heuvel";
    assert_eq!(rows(&mut app), ["Unassigned, chosen", me, "Kim", "Lee"]);
    app.wait(assignee::REST);
    let all = [
        "Unassigned, chosen",
        me,
        "Kim, kim@one.example",
        "Lee",
        "Kim, kim@two.example",
        "Zed",
    ];
    assert_eq!(rows(&mut app), all);

    // Only the keyboard, and Jira is asked once, after the last key.
    type_text(&mut app, "z");
    type_text(&mut app, "ed");
    assert!(rows(&mut app).is_empty());
    app.wait(assignee::REST);
    assert_eq!(*fake.asked.lock().unwrap(), ["", "zed"]);
    // Jira's answer is ready for Enter.
    press(&mut app, "enter");
    let edits = edits(&mut app);
    assert!(matches!(&edits[0].change, Change::Assignee { to: Some(to), .. } if to.id == "zed"));
    assert!(!is_on_screen(&mut app, "floating"));
}

/// Robin is an agent, as sync finds out.
pub(crate) fn know_robin(app: &mut TestApp) {
    let known = r#"{"robin": {"name": "Robin", "asked": null}}"#;
    store(app, |store| {
        store
            .set_setting(jirst_core::agents::sync::AGENTS, known)
            .unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

pub(crate) fn robin() -> Person {
    Person {
        id: "robin".into(),
        name: "Robin".into(),
        email: None,
    }
}

#[gpui_kit::test]
fn agent_in_the_assignee_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    know_robin(&mut app);
    let fake = Fake {
        people: Mutex::new(vec![robin()]),
        ..Fake::default()
    };
    jira(&mut app, fake);
    choose_assignee(&mut app, 1);
    app.wait(assignee::REST);
    assert_eq!(rows(&mut app).last().unwrap(), "Robin, Agent");
}

#[gpui_kit::test]
fn late_answer(cx: &mut TestAppContext) {
    let mut app = open(cx);
    choose_assignee(&mut app, 1);
    type_text(&mut app, "kim");
    let shell = app.shell();
    app.cx.update(|cx| {
        let Some(Floating {
            what: What::Assignee(list),
            ..
        }) = &shell.read(cx).editing.floating
        else {
            panic!("not open")
        };
        let kid = Person {
            id: "kid".into(),
            name: "Kid".into(),
            email: None,
        };
        list.clone().update(cx, |list, cx| {
            list.delegate_mut().answered("ki", Ok(vec![kid]));
            cx.notify();
        });
    });
    assert_eq!(rows(&mut app), ["Kim"]);
}

#[gpui_kit::test]
fn keys_for_the_selected_card(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // Without a card they do nothing.
    press(&mut app, "i");
    press(&mut app, "a");
    assert!(edits(&mut app).is_empty() && !is_on_screen(&mut app, "floating"));
    press(&mut app, "j");
    press(&mut app, "a");
    assert_eq!(rows(&mut app)[0], "Unassigned, chosen");
    // It types a letter there.
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "floating"));
    press(&mut app, "i");
    let is_me = |edit: &Edit| matches!(&edit.change, Change::Assignee { to: Some(to), .. } if to.id == "70121:sam");
    assert!(is_me(&edits(&mut app)[0]));
    press(&mut app, "shift-f10");
    assert!(is_on_screen(&mut app, "popup-menu"));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(rows(&mut app)[0], "To do, chosen");
    press(&mut app, "down");
    press(&mut app, "enter");
    // The selection follows the card, and the keyboard is on the board again.
    assert_eq!(cards(&mut app)[DOING], [1, 3]);
    let area = area(&mut app);
    assert_eq!(app.cx.read(|cx| area.read(cx).current()), Some(1));
    press(&mut app, "j");
    assert_eq!(app.cx.read(|cx| area.read(cx).current()), Some(3));
}

#[gpui_kit::test]
fn pending_in_the_status_bar(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    // Most are done before anyone could read it.
    assert!(!is_on_screen(&mut app, "pending"));
    let shell = app.shell();
    shell.update(app.cx, |shell, cx| {
        shell.editing.edits[0].made -= TimeDelta::seconds(5);
        shell.refresh_status(cx);
        assert_eq!(
            shell.editing.pending_text.as_deref(),
            Some("1 edit pending")
        );
    });
    app.click("pending");
    let expected = "AB-1 Work item 1, Status: To do to Doing. Waiting";
    assert_eq!(row(&mut app), expected);
    set(&mut app, id, EditState::Sending, true, None);
    assert!(row(&mut app).ends_with("Sending…"));
    set(&mut app, id, EditState::Sent, true, None);
    assert!(row(&mut app).ends_with("Saved in Jira"));
    assert!(!is_on_screen(&mut app, format!("discard-{id}")));
}

#[gpui_kit::test]
fn conflict(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    let theirs = status(DONE).json;
    set(
        &mut app,
        id,
        EditState::Conflict {
            theirs: theirs.clone(),
        },
        false,
        None,
    );
    // On the card, also for a screen reader.
    assert!(has_label(&mut app, "Someone else changed this"));
    let label = "Show pending edit";
    with(&mut app, |shell, window, cx| {
        shell.open_card_menu(1, window, cx)
    });
    assert!(has_label(&mut app, label));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert!(row(&mut app).ends_with("Someone else changed this"));
    assert!(has_label(&mut app, "Yours: Doing") && has_label(&mut app, "Theirs: Done"));
    app.click(format!("retry-{id}"));
    assert_eq!(edits(&mut app)[0].state, EditState::Waiting);
    assert!(!has_label(&mut app, "Someone else changed this"));

    set(&mut app, id, EditState::Conflict { theirs }, false, None);
    app.click(format!("discard-{id}"));
    assert!(edits(&mut app).is_empty());
    assert!(has_label(&mut app, "Everything is saved in Jira"));
    // The button is gone, but the keyboard is still in the list.
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "floating"));
}

#[gpui_kit::test]
fn refused(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    let refused = || EditState::Refused {
        reason: "Fill in a due date".into(),
    };
    set(&mut app, id, refused(), false, None);
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
    // It stays until someone closes it.
    app.wait(std::time::Duration::from_secs(60));
    app.click("open-item");
    let area = area(&mut app);
    assert_eq!(app.cx.read(|cx| area.read(cx).current()), Some(1));
    assert!(has_label(&mut app, "Work item AB-1"));
    app.wait(std::time::Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "open-item"));
    // The same refusal isn't said twice, also not after a restart.
    news(&mut app, changed(&[1]));
    assert!(!is_on_screen(&mut app, "open-item"));
    app.restart();
    assert!(!is_on_screen(&mut app, "open-item"));
    assert!(is_on_screen(&mut app, "pending"));

    pending(&mut app);
    assert!(row(&mut app).ends_with("Fill in a due date"));
    app.click(format!("retry-{id}"));
    assert_eq!(cards(&mut app)[DOING], [1, 3]);
    let soon = Some(Utc::now() + TimeDelta::minutes(5));
    set(&mut app, id, EditState::Waiting, true, soon);
    assert!(row(&mut app).ends_with("This may already be in Jira"));
    set(&mut app, id, refused(), false, None);
    assert!(is_on_screen(&mut app, "open-item"));
    app.click(format!("discard-{id}"));
    app.wait(std::time::Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "open-item"));
    assert!(edits(&mut app).is_empty());
}

/// What someone wrote can be read and copied, and doesn't go away with one click.
#[gpui_kit::test]
fn refused_description(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let change = Change::Field {
        field: "description".into(),
        name: "Description".into(),
        from: Value::Null,
        to: jirst_core::adf::from_markdown("All **my** words"),
    };
    store(&mut app, |store| {
        store.add_edit(1, change, Utc::now()).unwrap();
    });
    news(&mut app, changed(&[1]));
    let id = edits(&mut app)[0].id;
    let reason = "Not now".into();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    pending(&mut app);
    assert!(has_label(&mut app, "Yours: All my words"));
    app.click(format!("copy-edit-{id}"));
    let copied = app.cx.read_from_clipboard().unwrap().text();
    assert_eq!(copied.as_deref(), Some("All **my** words"));
    app.click(format!("discard-{id}"));
    assert_eq!(edits(&mut app).len(), 1);
    app.click("ok");
    assert!(edits(&mut app).is_empty());

    // Many labels are no text to copy.
    let labels: Vec<String> = (0..20).map(|at| format!("label-{at}")).collect();
    let change = Change::Field {
        field: "labels".into(),
        name: "Labels".into(),
        from: Value::Null,
        to: json!(labels),
    };
    store(&mut app, |store| {
        store.add_edit(1, change, Utc::now()).unwrap();
    });
    news(&mut app, changed(&[1]));
    let id = edits(&mut app)[0].id;
    let reason = "Not now".into();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    // It closed with the last one.
    pending(&mut app);
    let has_copy = |app: &mut TestApp| {
        app.window(|window, _| window.try_find(format!("copy-edit-{id}")).is_some())
    };
    assert!(!has_copy(&mut app));
    assert!(has_label(
        &mut app,
        &format!("Yours: {}", labels.join(", "))
    ));
}

fn made(change: Change, state: EditState) -> Edit {
    let dir = tempfile::tempdir().unwrap();
    let key = jirst_core::store::DbKey::random().unwrap();
    let mut store = Store::open(&dir.path().join("x.db"), &key).unwrap();
    store.save_work_items(&[item(1, TO_DO, json!({}))]).unwrap();
    store.add_edit(1, change, Utc::now()).unwrap();
    let mut edit = store.edits().unwrap().remove(0);
    edit.state = state;
    edit
}

#[test]
fn keeps_failing() {
    let now = Utc::now();
    let rank = || Change::Rank {
        field: "customfield_1".into(),
        place: Place::Before(2),
        shown: "0|a".into(),
    };
    let mut edit = made(rank(), EditState::Waiting);
    let at = now + TimeDelta::minutes(5);
    edit.next_try = Some(at);
    let time = at.with_timezone(&Local).format("%H:%M");
    let text = pending::state_text(&edit, &crate::shell::Status::Starting, now);
    let expected = format!(
        "Jira gives an error on this. Trying again at {time}. Later moves wait for this one"
    );
    assert_eq!(text, expected);
    use pending::Act::{Discard, FillIn, Retry};
    assert_eq!(
        pending::acts(&edit, now),
        [Retry("Try now"), Discard("Discard")]
    );
    // Its time has come.
    assert_eq!(pending::acts(&edit, at), [Discard("Discard")]);
    let body = Value::Null;
    let mut comment = made(
        Change::AddComment {
            body,
            to_customer: false,
            reply_to: None,
        },
        EditState::Waiting,
    );
    (comment.next_try, comment.may_have_arrived) = (Some(at), true);
    let text = pending::state_text(&comment, &crate::shell::Status::Starting, now);
    assert!(text.starts_with("Jirst doesn't know yet if this arrived"));
    edit.state = EditState::NeedsForm;
    assert_eq!(pending::acts(&edit, now), [FillIn, Discard("Discard")]);
}

#[gpui_kit::test]
fn unsure(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    set(&mut app, id, EditState::Unsure, true, None);
    pending(&mut app);
    assert!(row(&mut app).ends_with("Jirst doesn't know if this arrived"));
    assert!(has_label(&mut app, "Send again: AB-1") && has_label(&mut app, "It's done: AB-1"));
    app.click(format!("discard-{id}"));
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn discard_too_late(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    set(&mut app, id, EditState::Unsure, true, None);
    pending(&mut app);
    // Sync was faster than the news about it.
    store(&mut app, |store| {
        store
            .set_edit_state(id, EditState::Sending, true, None)
            .unwrap()
    });
    app.click(format!("discard-{id}"));
    assert_eq!(edits(&mut app).len(), 1);
    let count = app.window(|window, cx| window.notifications(cx).len());
    assert_eq!(count, 1);
}

#[gpui_kit::test]
fn needs_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    set(&mut app, id, EditState::NeedsForm, false, None);
    let fields = vec![field("customfield_9", "Reason", true, FieldKind::Text)];
    jira(
        &mut app,
        Fake {
            form: Mutex::new(Some(fields)),
            ..Fake::default()
        },
    );
    pending(&mut app);
    app.click(format!("fill-in-{id}"));
    assert!(!is_on_screen(&mut app, "floating"));
    type_text(&mut app, "Because");
    // Enter sends a form.
    press(&mut app, "enter");
    let edits = edits(&mut app);
    assert_eq!((edits.len(), edits[0].id), (1, id));
    assert_eq!(edits[0].state, EditState::Waiting);
    let Change::Status {
        form: Some(form), ..
    } = &edits[0].change
    else {
        panic!("{:?}", edits[0])
    };
    assert_eq!(form["customfield_9"], "Because");
}

#[test]
fn comment_as_theirs() {
    let text = jirst_core::adf::from_markdown;
    let change = Change::EditComment {
        id: "5".into(),
        from: text("One"),
        to: text("Two"),
        to_customer: false,
    };
    let both = |theirs: &Value| pending::both(&change, theirs).unwrap();
    assert_eq!(both(&text("Three")), ("Two".into(), "Three".into()));
    assert_eq!(both(&Value::Null).1, "Deleted");
    let other = both(&text("**Two**")).1;
    assert_eq!(other, "The same words with other formatting");
}

#[test]
fn field_and_theirs() {
    let both = |field: &str, to: Value, theirs: Value| {
        let change = Change::Field {
            field: field.into(),
            name: field.into(),
            from: Value::Null,
            to,
        };
        pending::both(&change, &theirs).unwrap()
    };
    let words = |ours: &str, theirs: &str| (ours.to_string(), theirs.to_string());
    let option = |name: &str| json!({"id": "1", "name": name});
    assert_eq!(
        both("priority", option("High"), Value::Null),
        words("High", "None")
    );
    let text = jirst_core::adf::from_markdown;
    assert_eq!(
        both("description", text("One"), text("Two")),
        words("One", "Two")
    );
    let long = "a".repeat(100);
    assert_eq!(
        both(
            "description",
            text(&format!("{} north", "Boats leave é. ".repeat(20))),
            text(&format!("{} south", "Boats leave é. ".repeat(20))),
        ),
        (
            "…é. Boats leave é. north".into(),
            "…é. Boats leave é. south".into()
        )
    );
    assert_eq!(
        both("summary", json!(long), json!("Short")),
        words(&long, "Short")
    );
    assert_eq!(
        both("timeestimate", json!(7200), json!(3600)),
        words("2h", "1h")
    );
}

/// Every kind of field gives what Jira takes, and what nobody touched stays as it was.
#[gpui_kit::test]
fn every_kind_of_field(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let long = jirst_core::adf::from_markdown("**Bold** text");
    let now = json!({
        "status": status(TO_DO).json,
        "due": "2026-03-04",
        "at": "2026-03-04T05:06:07.000+0000",
        "tags": ["a", "b"],
        "text": "Hello",
        "long": long,
        "many": [{"id": "1", "value": "Two"}],
        "fix": [{"id": "0", "name": "One"}],
        "url": "https://example.com",
        "who": who("kim", "Kim"),
    });
    store(&mut app, |store| {
        store.save_work_items(&[item(1, TO_DO, now)]).unwrap()
    });
    let FieldKind::Choice(two) = choice(&["One", "Two"]) else {
        unreachable!()
    };
    // Required, because the others stay out when nobody changes them.
    let kinds = || {
        vec![
            field("due", "Due", true, FieldKind::Date),
            field("at", "At", true, FieldKind::DateTime),
            field("tags", "Tags", true, FieldKind::Labels),
            field("text", "Text", true, FieldKind::Text),
            field("long", "Long", true, FieldKind::LongText),
            field("many", "Many", true, FieldKind::Choices(two.clone())),
            field("fix", "Fix", true, FieldKind::Versions(two.clone())),
            field("url", "Url", true, FieldKind::Url),
            field("who", "Who", true, FieldKind::Person),
        ]
    };
    done(&mut app, kinds());
    app.click("send-form");
    let edits = edits(&mut app);
    let Change::Status {
        form: Some(form), ..
    } = &edits[0].change
    else {
        panic!("{:?}", edits[0])
    };
    let expected = json!({
        "due": "2026-03-04",
        "at": "2026-03-04T05:06:07.000+0000",
        "tags": ["a", "b"],
        "text": "Hello",
        "long": long,
        "many": [{"id": "1", "value": "Two"}],
        "fix": [{"id": "0", "name": "One"}],
        "url": "https://example.com",
        "who": who("kim", "Kim"),
    });
    assert_eq!(*form, expected);
}

/// An archived version, or an option that is turned off, isn't in the choices any more.
#[gpui_kit::test]
fn form_keeps_what_cant_be_chosen(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let now = json!({
        "status": status(TO_DO).json,
        "versions": [{"id": "1", "name": "Two"}, {"id": "77", "name": "Old"}],
        "one": {"id": "77", "value": "Old"},
        "text": " Spaces ",
    });
    store(&mut app, |store| {
        store.save_work_items(&[item(1, TO_DO, now)]).unwrap()
    });
    let FieldKind::Choice(two) = choice(&["One", "Two"]) else {
        unreachable!()
    };
    let fields = |required| {
        vec![
            field(
                "versions",
                "Versions",
                required,
                FieldKind::Choices(two.clone()),
            ),
            field("one", "One", false, FieldKind::Choice(two.clone())),
            field("text", "Text", false, FieldKind::Text),
        ]
    };
    let mut sent = |required| {
        done(&mut app, fields(required));
        app.click("send-form");
        app.wait(std::time::Duration::from_secs(1));
        let edits = edits(&mut app);
        let Change::Status { form, .. } = &edits[0].change else {
            panic!("{edits:?}")
        };
        let form = form.clone().unwrap();
        store(&mut app, |store| store.discard_edit(edits[0].id).unwrap());
        news(&mut app, changed(&[1]));
        form
    };
    assert_eq!(sent(false), json!({}));
    let all = json!([{"id": "1", "name": "Two"}, {"id": "77", "name": "Old"}]);
    assert_eq!(sent(true), json!({"versions": all}));
}

/// Someone else moved it, and the copy still has the old status.
#[gpui_kit::test]
fn taking_back_a_move_leaves_theirs(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    let theirs = status(DONE).json;
    set(&mut app, id, EditState::Conflict { theirs }, false, None);
    let fake = Fake {
        moves: Mutex::new(Some(moves())),
        ..Fake::default()
    };
    jira(&mut app, fake);
    choose_status(&mut app, 1);
    assert_eq!(rows(&mut app)[0], "Done, undo your change");
    // It starts at what shows now.
    press(&mut app, "enter");
    assert_eq!(edits(&mut app).len(), 1);
    choose_status(&mut app, 1);
    click_label(&mut app, "Done, undo your change");
    assert!(edits(&mut app).is_empty());

    // Too late to take back, so it needs a move of its own.
    let id = move_1(&mut app);
    set(&mut app, id, EditState::Sent, true, None);
    choose_status(&mut app, 1);
    click_label(&mut app, "To do, undo your change");
    let edits = edits(&mut app);
    assert_eq!(edits.len(), 2);
    assert!(matches!(&edits[1].change, Change::Status { to, .. } if to.id == status(TO_DO).id));
}

/// Jira doesn't mark every transition that leads to the same status. While a move waits, it
/// would undo that move, so only "Undo your change" does that.
#[gpui_kit::test]
fn no_way_back_beside_a_waiting_move(cx: &mut TestAppContext) {
    let mut app = open(cx);
    store(&mut app, |store| {
        let mut all = moves();
        all.push(transition("5", "Reopen", TO_DO, false));
        store.save_transitions(1, "0", &all).unwrap();
    });
    choose_status(&mut app, 1);
    assert!(rows(&mut app).contains(&"Reopen".into()));
    press(&mut app, "escape");
    move_1(&mut app);
    choose_status(&mut app, 1);
    let rows = rows(&mut app);
    assert!(rows.contains(&"Remind".into()) && !rows.contains(&"Reopen".into()));
}

/// The connection was lost, so Jira can have the move.
#[gpui_kit::test]
fn taking_back_what_may_have_arrived(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    set(&mut app, id, EditState::Waiting, true, None);
    choose_status(&mut app, 1);
    click_label(&mut app, "To do, undo your change");
    let all = edits(&mut app);
    assert_eq!(all.len(), 2);
    assert!(matches!(&all[1].change, Change::Status { to, .. } if to.id == status(TO_DO).id));
}

/// The move was done while the menu was open.
#[gpui_kit::test]
fn taking_back_what_just_arrived(cx: &mut TestAppContext) {
    for now in [DOING, DONE] {
        let mut app = open(cx);
        let id = move_1(&mut app);
        choose_status(&mut app, 1);
        store(&mut app, |store| {
            store.discard_edit(id).unwrap();
            let there = item(1, now, json!({"status": status(now).json}));
            store.save_work_items(&[there]).unwrap();
        });
        news(&mut app, changed(&[1]));
        click_label(&mut app, "To do, undo your change");
        // Not when someone else went on from there.
        assert_eq!(edits(&mut app).len(), usize::from(now == DOING));
    }
}

#[gpui_kit::test]
fn refused_action_makes_way(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fields = vec![field("customfield_9", "Reason", true, FieldKind::Text)];
    let ask = |app: &mut TestApp| {
        let mut remind = moves().remove(2);
        remind.has_form = true;
        let form = Mutex::new(Some(fields.clone()));
        jira(
            app,
            Fake {
                form,
                ..Fake::default()
            },
        );
        with(app, |shell, window, cx| {
            shell.move_to(1, remind, None, window, cx)
        });
    };
    ask(&mut app);
    type_text(&mut app, "Again");
    click_label(&mut app, "Comment");
    type_text(&mut app, "Hello");
    app.click("send-form");
    app.wait(std::time::Duration::from_secs(1));
    let id = edits(&mut app)[0].id;
    let reason = "Not today".into();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    // A move to another status has nothing to do with it.
    done(&mut app, vec![]);
    app.click("send-form");
    app.wait(std::time::Duration::from_secs(1));
    assert_eq!(edits(&mut app).len(), 3);
    ask(&mut app);
    app.click("send-form");
    let edits = edits(&mut app);
    assert_eq!(edits.len(), 3, "{edits:?}");
    assert!(edits.iter().all(|it| it.state == EditState::Waiting));
}

#[gpui_kit::test]
fn menu_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "j");
    for keys in [&["escape"][..], &["down", "down", "down", "enter"]] {
        press(&mut app, "shift-f10");
        for key in keys {
            press(&mut app, key);
        }
        assert!(!is_on_screen(&mut app, "popup-menu"));
        let area = area(&mut app);
        assert!(app.window(|window, cx| area.read(cx).focus.is_focused(window)));
    }
    assert_eq!(edits(&mut app).len(), 1);
}

/// Someone called Ed means more than the first letters of "unassigned" or a part of it.
#[gpui_kit::test]
fn enter_never_unassigns_by_accident(cx: &mut TestAppContext) {
    let mut app = open(cx);
    choose_assignee(&mut app, 2);
    type_text(&mut app, "ed");
    press(&mut app, "enter");
    assert!(edits(&mut app).is_empty());
    press(&mut app, "secondary-a");
    type_text(&mut app, "un");
    press(&mut app, "enter");
    assert!(matches!(
        &edits(&mut app)[0].change,
        Change::Assignee { to: None, .. }
    ));
}

#[gpui_kit::test]
fn escape_keeps_a_filled_in_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let wait = std::time::Duration::from_secs(1);
    let fields = || vec![field("customfield_9", "Reason", true, FieldKind::Text)];
    done(&mut app, fields());
    press(&mut app, "escape");
    app.wait(wait);
    assert!(!is_on_screen(&mut app, "send-form"));

    done(&mut app, fields());
    app.click("send-form");
    // Also what is wrong, for a screen reader.
    assert!(has_label(&mut app, "Reason, required. Fill this in"));
    type_text(&mut app, "Because");
    press(&mut app, "escape");
    app.wait(wait);
    assert!(is_on_screen(&mut app, "send-form"));
    // Not discarding goes back to it.
    press(&mut app, "escape");
    app.wait(wait);
    app.click("send-form");
    assert_eq!(edits(&mut app).len(), 1);
}

/// The panel opens the same menus, below what they change, and shows the change at once.
#[gpui_kit::test]
fn status_changes_at_once_in_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("card-AB-1");
    assert!(has_label(&mut app, "Status: To do"));
    app.click("status");
    let (button, menu) = app.window(|window, _| {
        let (button, menu) = (window.find("status"), window.find("floating"));
        (button.bounds(), menu.bounds())
    });
    assert!(menu.top() >= button.bottom() && menu.top() < button.bottom() + px(12.));
    click_label(&mut app, "Pick up, to Doing");
    assert!(has_label(&mut app, "Status: Doing"));
    assert_eq!(cards(&mut app)[DOING], [1, 3]);

    app.click("assignee");
    type_text(&mut app, "Lee");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "assignee: Lee"));
    assert_eq!(edits(&mut app).len(), 2);
}

/// Keys are about the work item in the panel when the keyboard is there.
#[gpui_kit::test]
fn keys_in_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("card-AB-1");
    with(&mut app, |shell, window, cx| {
        shell.panel.update(cx, |panel, cx| {
            panel.go_to(2, cx);
            panel.focus.clone().focus(window, cx);
        });
    });
    press(&mut app, "i");
    assert_eq!(edits(&mut app)[0].item, 2);
    press(&mut app, "a");
    assert!(is_on_screen(&mut app, "floating"));
}

#[gpui_kit::test]
fn conflict_in_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = move_1(&mut app);
    app.click("card-AB-1");
    assert!(!is_on_screen(&mut app, format!("panel-retry-{id}")));
    let theirs = status(DONE).json;
    let state = EditState::Conflict { theirs };
    set(&mut app, id, state, false, None);
    assert!(has_label(&mut app, "Yours: Doing") && has_label(&mut app, "Theirs: Done"));
    app.click(format!("panel-discard-{id}"));
    assert!(edits(&mut app).is_empty());
    assert!(has_label(&mut app, "Status: To do"));
    assert!(!has_label(&mut app, "Yours: Doing"));
}

#[gpui_kit::test]
fn comment_as_theirs_in_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let text = jirst_core::adf::from_markdown;
    let comment = json!({"id": "5", "author": {"displayName": "Kim"}, "body": text("One"),
        "created": "2026-01-05T10:00:00.000+0000", "updated": "2026-01-05T10:00:00.000+0000"});
    let fields = json!({"status": status(TO_DO).json, "comment": {"comments": [comment]}});
    store(&mut app, |store| {
        store.save_work_items(&[item(1, TO_DO, fields)]).unwrap()
    });
    news(&mut app, changed(&[1]));
    app.click("card-AB-1");
    let change = Change::EditComment {
        id: "5".into(),
        from: text("One"),
        to: text("Two"),
        to_customer: false,
    };
    with(&mut app, |shell, _, cx| assert!(shell.edit(1, change, cx)));
    let id = edits(&mut app)[0].id;
    let theirs = text("Three");
    set(&mut app, id, EditState::Conflict { theirs }, false, None);
    assert!(has_label(&mut app, "Yours: Two") && has_label(&mut app, "Theirs: Three"));
}

/// A sub-task in view has its own mark. Out of view, its parent says whose it is.
#[gpui_kit::test]
fn mark_of_a_subtask(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({})),
        crate::board::tests::subtask(2, 1, TO_DO),
    ];
    let mut app = start(cx, settings("10"), items);
    let marks = HashMap::from([(2, SharedString::from("Refused"))]);
    let area = area(&mut app);
    app.window(|_, cx| area.update(cx, |area, cx| area.set_marks(marks, cx)));
    let marks = |app: &mut TestApp| ["Refused", "AB-2: Refused"].map(|text| has_label(app, text));
    assert_eq!(marks(&mut app), [false, true]);
    app.click("subtasks");
    assert_eq!(marks(&mut app), [true, false]);
}

/// The pointer is on the menu, so without this nothing says which card it is about.
#[gpui_kit::test]
fn card_with_an_open_menu(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let area = area(&mut app);
    let menu_of = |app: &mut TestApp| app.cx.read(|cx| area.read(cx).menu_of());
    app.window(|window, cx| window.right_click("card-AB-2", cx));
    assert_eq!(menu_of(&mut app), Some(2));
    // The same press closes that menu, which lies over the middle of the cards.
    let edge = ClickOptions::default().with_button(MouseButton::Right);
    let edge = edge.with_offset(point(px(4.), px(4.)));
    app.window(|window, cx| window.click_with_options("card-AB-1", edge, cx));
    assert_eq!(menu_of(&mut app), Some(1));
    press(&mut app, "escape");
    assert_eq!(menu_of(&mut app), None);
}
