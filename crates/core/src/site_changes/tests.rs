mod dashboards;
mod steps;

use std::sync::mpsc;

use async_channel::Receiver;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    ask::Questions,
    edits::Person,
    fake_jira::{ACCOUNT_ID, FakeJira, NOT_YOUR_ROLE, Trouble, item},
    model::Account,
    store::DbKey,
    sync::{OpenBoard, SyncHandle, Syncer},
};

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    ask: Ask,
    events: Receiver<SyncEvent>,
    commands: mpsc::Receiver<Command>,
    _strong: Arc<mpsc::Sender<Command>>,
    /// The app's own connection.
    app: Store,
    _dir: TempDir,
}

fn setup() -> Setup {
    let fake = FakeJira::start();
    fake.set_items(vec![item(1, TimeDelta::days(1))]);
    let space = |id: &str, key: &str| json!({"id": id, "key": key, "name": key, "projectTypeKey": "software"});
    fake.set_references(RefKind::Space, vec![space("1", "AB"), space("2", "CD")]);
    fake.set_references(
        RefKind::Board,
        vec![json!({"id": 3, "name": "Board", "type": "scrum", "location": {"projectId": 1}})],
    );
    let sprints = (11..=15).map(|id| sprint(id, "future"));
    fake.set_references(RefKind::Sprint, sprints.collect());
    fake.set_references(
        RefKind::Version,
        vec![version(21), version(22), version(23)],
    );
    fake.set_references(
        RefKind::Component,
        vec![
            json!({"id": "31", "name": "Quotes", "projectId": 1, "assigneeType": "UNASSIGNED",
            "lead": {"accountId": "kim", "displayName": "Kim"}}),
        ],
    );
    fake.set_references(
        RefKind::Filter,
        vec![
            json!({"id": "41", "name": "Bugs", "jql": "type = Bug", "favourite": false,
            "owner": {"accountId": ACCOUNT_ID}, "sharePermissions": [], "editPermissions": []}),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam Sample".into(),
    };
    let (sender, events) = async_channel::unbounded();
    let (commands, receiver) = mpsc::channel();
    let commands = Arc::new(commands);
    let store = || Store::open(&path, &key).unwrap();
    let mut syncer = Syncer::new(fake.client(), store(), account.clone(), sender.clone());
    // All share one client, as in the app.
    let mut ask = Ask::new(syncer.client.clone(), &account);
    ask.changing.home = Some(Home::new(store(), &sender, &commands, &syncer.new_edit));
    syncer.changes = Some(ask.for_sync(&Arc::default()));
    syncer.refresh_references().unwrap();
    let mut app = store();
    app.save_references(&syncer.client.sprints_of("3", "active,future").unwrap())
        .unwrap();
    fake.forget_requests();
    while events.try_recv().is_ok() {}
    Setup {
        fake,
        syncer,
        ask,
        events,
        commands: receiver,
        _strong: commands,
        app,
        _dir: dir,
    }
}

fn sprint(id: u64, state: &str) -> Value {
    json!({"id": id, "name": format!("Sprint {id}"), "state": state, "originBoardId": 3,
        "goal": "Old goal", "startDate": "2027-01-04T09:00:00.000Z",
        "endDate": "2027-01-18T09:00:00.000Z"})
}

fn version(id: u64) -> Value {
    json!({"id": id.to_string(), "name": format!("{id}.0"), "projectId": 1, "released": false,
        "archived": false, "releaseDate": "2027-02-01", "driver": "kim",
        "self": format!("https://x/rest/api/3/version/{id}")})
}

fn person(id: &str) -> Person {
    Person {
        id: id.into(),
        name: "Some name".into(),
        email: None,
    }
}

fn new_sprint(name: &str) -> SiteChange {
    SiteChange::CreateSprint {
        board: "3".into(),
        sprint: SprintForm {
            name: name.into(),
            goal: "A goal".into(),
            ..SprintForm::default()
        },
    }
}

fn new_version(name: &str) -> SiteChange {
    let version = VersionForm {
        name: name.into(),
        ..VersionForm::default()
    };
    let space = "1".into();
    SiteChange::CreateVersion { space, version }
}

fn new_component(name: &str) -> SiteChange {
    SiteChange::CreateComponent {
        space: "1".into(),
        component: ComponentForm {
            name: name.into(),
            description: String::new(),
            lead: Some(person("kim")),
            assignee: DefaultAssignee::Lead,
        },
    }
}

fn filter_form(name: &str) -> FilterForm {
    FilterForm {
        name: name.into(),
        description: String::new(),
        jql: "project = AB".into(),
        viewers: Vec::new(),
        editors: Vec::new(),
    }
}

fn new_board(name: &str) -> SiteChange {
    SiteChange::CreateBoard(BoardForm {
        name: name.into(),
        scrum: false,
        from: BoardFrom::Filter("41".into()),
        space: Some("1".into()),
    })
}

fn work(title: &str) -> RelatedWork {
    RelatedWork {
        id: None,
        category: "Design".into(),
        title: title.into(),
        url: "https://example.com".into(),
    }
}

impl Setup {
    fn change(&self, change: SiteChange) -> Result<Option<String>, ChangeError> {
        self.ask.change(&change)
    }

    /// The requests that changed something since the last time.
    fn sent(&self) -> Vec<(String, Value)> {
        let all = self.fake.writes();
        self.fake.forget_writes();
        all
    }

    fn here(&self, kind: RefKind, id: &str) -> Option<Reference> {
        let all = self.app.references_in_order(kind).unwrap();
        all.into_iter().find(|it| it.id == id)
    }

    /// The one with this id, which has to be there.
    fn json(&self, kind: RefKind, id: &str) -> Value {
        self.here(kind, id).unwrap().json
    }

    fn sprint_form(&self, id: &str) -> SprintForm {
        SprintForm::of(&self.json(RefKind::Sprint, id))
    }

    fn order(&self, kind: RefKind) -> Vec<String> {
        let all = self.app.references_in_order(kind).unwrap();
        all.into_iter().map(|it| it.id).collect()
    }

    /// As if the last try of everything unfinished was this long ago.
    fn time_goes_by(&self, time: TimeDelta) {
        let sql = "UPDATE unfinished SET tried = tried - ?1";
        let time = time.num_milliseconds();
        self.app.db.execute(sql, [time]).unwrap();
    }
}

fn reason(result: Result<Option<String>, ChangeError>) -> String {
    match result {
        Err(ChangeError::Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

fn theirs(result: Result<Option<String>, ChangeError>) -> Value {
    match result {
        Err(ChangeError::Changed { theirs }) => theirs,
        other => panic!("{other:?}"),
    }
}

#[test]
fn sends_each_change() {
    let s = setup();
    let sprint = s.sprint_form("11");
    let mut started = sprint.clone();
    started.name = "First".into();
    let released = VersionForm::of(&s.json(RefKind::Version, "21"));
    let mut described = released.clone();
    described.description = "New".into();
    described.start = "2027-01-05".parse().ok();
    described.driver = Some(person("lee"));
    let component = ComponentForm::of(&s.json(RefKind::Component, "31"));
    let mut alone = component.clone();
    (alone.lead, alone.assignee) = (None, DefaultAssignee::Owner);
    let filter = FilterForm::of(&s.json(RefKind::Filter, "41"));
    let mut shared = filter.clone();
    shared.viewers = vec![
        Share::Space { id: "1".into() },
        Share::Group { id: "g".into() },
        Share::Person { id: "kim".into() },
    ];
    shared.editors = vec![Share::Everyone];
    let edited = RelatedWork {
        id: Some("work-1".into()),
        ..work("Two")
    };
    let id = |id: &str| id.to_string();
    let columns = || vec!["summary".to_string(), "status".into()];
    let put_version = "PUT /rest/api/3/version/21";
    let relatedwork = "/rest/api/3/version/21/relatedwork";
    let cases = [
        (
            SiteChange::StartSprint {
                id: 11,
                from: sprint,
                to: started,
            },
            "POST /rest/agile/1.0/sprint/11".to_string(),
            json!({"name": "First", "state": "active", "startDate": "2027-01-04T09:00:00.000Z",
                "endDate": "2027-01-18T09:00:00.000Z"}),
        ),
        (
            SiteChange::EditVersion {
                id: id("21"),
                from: released,
                to: described,
            },
            put_version.into(),
            json!({"description": "New", "startDate": "2027-01-05", "driver": "lee"}),
        ),
        (
            SiteChange::Unrelease { id: id("21") },
            put_version.into(),
            json!({"released": false}),
        ),
        (
            SiteChange::ArchiveVersion {
                id: id("21"),
                on: true,
            },
            put_version.into(),
            json!({"archived": true}),
        ),
        (
            SiteChange::MoveVersion {
                id: id("21"),
                after: Some(id("22")),
            },
            "POST /rest/api/3/version/21/move".into(),
            json!({"after": "https://x/rest/api/3/version/22"}),
        ),
        (
            SiteChange::MoveVersion {
                id: id("23"),
                after: None,
            },
            "POST /rest/api/3/version/23/move".into(),
            json!({"position": "First"}),
        ),
        (
            SiteChange::AddRelatedWork {
                version: id("21"),
                work: work("One"),
            },
            format!("POST {relatedwork}"),
            json!({"category": "Design", "title": "One", "url": "https://example.com"}),
        ),
        (
            SiteChange::EditRelatedWork {
                version: id("21"),
                work: edited,
            },
            format!("PUT {relatedwork}"),
            json!({"category": "Design", "title": "Two", "url": "https://example.com",
                "relatedWorkId": "work-1"}),
        ),
        (
            SiteChange::RemoveRelatedWork {
                version: id("21"),
                id: id("work-1"),
            },
            format!("DELETE {relatedwork}/work-1"),
            Value::Null,
        ),
        (
            SiteChange::EditComponent {
                id: id("31"),
                from: component,
                to: alone,
            },
            "PUT /rest/api/3/component/31".into(),
            json!({"leadAccountId": "", "assigneeType": "PROJECT_LEAD"}),
        ),
        (
            SiteChange::EditFilter {
                id: id("41"),
                from: filter,
                to: shared,
            },
            "PUT /rest/api/3/filter/41".into(),
            json!({
                "sharePermissions": [
                    {"type": "project", "project": {"id": "1"}},
                    {"type": "group", "group": {"groupId": "g"}},
                    {"type": "user", "user": {"accountId": "kim"}},
                ],
                "editPermissions": [{"type": "authenticated"}],
            }),
        ),
        (
            SiteChange::StarFilter {
                id: id("41"),
                on: true,
            },
            "PUT /rest/api/3/filter/41/favourite".into(),
            Value::Null,
        ),
        (
            SiteChange::FilterColumns {
                id: id("41"),
                columns: Some(columns()),
            },
            "PUT /rest/api/3/filter/41/columns".into(),
            json!({"columns": ["summary", "status"]}),
        ),
        (
            SiteChange::FilterColumns {
                id: id("41"),
                columns: None,
            },
            "DELETE /rest/api/3/filter/41/columns".into(),
            Value::Null,
        ),
        (
            SiteChange::MyColumns(columns()),
            "PUT /rest/api/3/user/columns".into(),
            json!({"columns": ["summary", "status"]}),
        ),
        (
            SiteChange::MyColumns(vec![]),
            "DELETE /rest/api/3/user/columns".into(),
            Value::Null,
        ),
        (
            SiteChange::GiveFilter {
                id: id("41"),
                to: id("kim"),
            },
            "PUT /rest/api/3/filter/41/owner".into(),
            json!({"accountId": "kim"}),
        ),
        (
            SiteChange::DeleteFilter { id: id("41") },
            "DELETE /rest/api/3/filter/41".into(),
            Value::Null,
        ),
        (
            SiteChange::DeleteBoard { id: id("3") },
            "DELETE /rest/agile/1.0/board/3".into(),
            Value::Null,
        ),
    ];
    s.sent();
    for (change, path, body) in cases {
        let in_lists = !path.contains("columns") && !path.contains("relatedwork");
        s.change(change).unwrap();
        assert_eq!(s.sent(), [(path.clone(), body)]);
        let told = std::iter::from_fn(|| s.events.try_recv().ok()).collect::<Vec<_>>();
        assert_eq!(told == [SyncEvent::ReferencesChanged], in_lists, "{path}");
        assert_eq!(s.commands.try_recv().is_ok(), in_lists, "{path}");
        // What is here is what Jira has.
        for kind in [
            RefKind::Sprint,
            RefKind::Version,
            RefKind::Component,
            RefKind::Filter,
        ] {
            for one in s.app.references(kind).unwrap() {
                let there = s.fake.list(kind);
                assert!(there.contains(&one.json), "{path}: {}", one.json);
            }
            assert_eq!(
                s.app.references(kind).unwrap().len(),
                s.fake.list(kind).len()
            );
        }
    }
    assert_eq!(s.order(RefKind::Version), ["23", "22", "21"]);
    assert!(s.app.references(RefKind::Board).unwrap().is_empty());
}

#[test]
fn related_work_of_a_version() {
    let s = setup();
    let all = || s.ask.related_work("21").unwrap();
    let was = all().len();
    s.change(SiteChange::AddRelatedWork {
        version: "21".into(),
        work: work("One"),
    })
    .unwrap();
    let all = all();
    assert_eq!(all.len(), was + 1);
    let new = all.iter().find(|it| it.title == "One").unwrap();
    assert!(new.id.is_some());
    assert_eq!(
        (&*new.category, &*new.url),
        ("Design", "https://example.com")
    );
}

#[test]
fn makes_each_thing() {
    let s = setup();
    s.sent();
    let cases = [
        (new_sprint(" Sprint 16 "), RefKind::Sprint, "Sprint 16"),
        (new_version("2.1"), RefKind::Version, "2.1"),
        (new_component("Orders"), RefKind::Component, "Orders"),
        (
            SiteChange::CreateFilter(filter_form("Mine")),
            RefKind::Filter,
            "Mine",
        ),
        (new_board("Second"), RefKind::Board, "Second"),
    ];
    for (change, kind, name) in cases {
        let id = s.change(change).unwrap().unwrap();
        assert_eq!(s.here(kind, &id).unwrap().name, name);
        let sent = s.sent();
        // A new filter gets a star, as in Jira.
        let is_filter = kind == RefKind::Filter;
        assert_eq!(sent.len(), 1 + usize::from(is_filter), "{name}");
        assert!(!is_filter || s.json(kind, &id)["favourite"] == true);
        assert_eq!(s.order(kind).last(), Some(&id));
    }
    assert!(s.app.unfinished().unwrap().is_empty());
}

#[test]
fn only_what_you_changed() {
    let s = setup();
    let from = s.sprint_form("11");
    s.fake
        .set_in_list(RefKind::Sprint, 11, "name", json!("By a colleague"));
    s.sent();
    let mut to = from.clone();
    to.goal = "New goal".into();
    let edit = |from: &SprintForm, to: &SprintForm| {
        let (from, to) = (from.clone(), to.clone());
        s.change(SiteChange::EditSprint { id: 11, from, to })
    };
    edit(&from, &to).unwrap();
    let path = "POST /rest/agile/1.0/sprint/11".to_string();
    assert_eq!(s.sent(), [(path, json!({"goal": "New goal"}))]);

    // `POST` can't remove a date, so everything goes, with what Jira has now.
    let mut without_end = to.clone();
    without_end.end = None;
    edit(&to, &without_end).unwrap();
    let path = "PUT /rest/agile/1.0/sprint/11".to_string();
    let all = json!({"name": "By a colleague", "state": "future", "goal": "New goal",
        "startDate": "2027-01-04T09:00:00.000Z", "originBoardId": 3});
    assert_eq!(s.sent(), [(path, all)]);
    assert_eq!(s.sprint_form("11").end, None);

    // The same again, as after a lost answer.
    edit(&to, &without_end).unwrap();
    assert_eq!(s.sent(), []);
}

#[test]
fn starts_a_sprint_once() {
    let s = setup();
    let form = s.sprint_form("11");
    let start = || SiteChange::StartSprint {
        id: 11,
        from: form.clone(),
        to: form.clone(),
    };
    s.fake.trouble(Trouble::LoseAfter);
    assert!(matches!(s.change(start()), Err(ChangeError::Offline)));
    s.sent();
    s.change(start()).unwrap();
    assert_eq!(s.sent(), []);
    assert_eq!(s.json(RefKind::Sprint, "11")["state"], "active");

    s.fake
        .set_in_list(RefKind::Sprint, 11, "state", json!("closed"));
    let text = reason(s.change(start()));
    assert_eq!(text, "This sprint is already completed.");
    assert_eq!(s.sent(), []);
}

#[test]
fn someone_else_changed_it() {
    let s = setup();
    s.sent();
    // The field you change, and another one.
    s.fake
        .set_in_list(RefKind::Sprint, 11, "goal", json!("Theirs"));
    let from = s.sprint_form("11");
    let mut to = from.clone();
    to.goal = "Mine".into();
    let edit = SiteChange::EditSprint { id: 11, from, to };
    assert_eq!(theirs(s.change(edit)), json!({"goal": "Theirs"}));

    let date = json!("2027-03-01");
    s.fake
        .set_in_list(RefKind::Version, 21, "releaseDate", date);
    let from = VersionForm::of(&s.json(RefKind::Version, "21"));
    let mut to = from.clone();
    to.release = "2027-02-02".parse().ok();
    let id = "21".to_string();
    let edit = SiteChange::EditVersion { id, from, to };
    assert_eq!(theirs(s.change(edit)), json!({"release": "2027-03-01"}));

    let lead = json!({"accountId": "lee", "displayName": "Lee"});
    s.fake.set_in_list(RefKind::Component, 31, "lead", lead);
    let from = ComponentForm::of(&s.json(RefKind::Component, "31"));
    let mut to = from.clone();
    to.lead = None;
    let id = "31".to_string();
    let change = SiteChange::EditComponent {
        id: id.clone(),
        from: from.clone(),
        to,
    };
    assert_eq!(theirs(s.change(change))["lead"]["name"], "Lee");
    assert_eq!(s.sent(), []);
    let mut to = from.clone();
    to.name = "Offers".into();
    s.change(SiteChange::EditComponent { id, from, to })
        .unwrap();
    assert_eq!(s.sent()[0].1, json!({"name": "Offers"}));

    // The lead is gone, so the component lead can't be the default assignee.
    let from = ComponentForm::of(&s.json(RefKind::Component, "31"));
    let to = ComponentForm {
        assignee: DefaultAssignee::Lead,
        ..from.clone()
    };
    s.fake
        .set_in_list(RefKind::Component, 31, "lead", Value::Null);
    let id = "31".to_string();
    let edit = SiteChange::EditComponent { id, from, to };
    let answer = s.change(edit);
    assert!(matches!(answer, Err(ChangeError::Refused { .. })));
    assert_eq!(s.sent(), []);
    let now = ComponentForm::of(&s.json(RefKind::Component, "31"));
    assert!(now.lead.is_none());

    let shares = json!([{"id": 7, "type": "group", "group": {"groupId": "g"}}]);
    s.fake
        .set_in_list(RefKind::Filter, 41, "sharePermissions", shares);
    let from = FilterForm::of(&s.json(RefKind::Filter, "41"));
    let mut to = from.clone();
    to.viewers = vec![Share::Everyone];
    let id = "41".to_string();
    let edit = SiteChange::EditFilter { id, from, to };
    let expected = json!({"viewers": [{"Group": {"id": "g"}}]});
    assert_eq!(theirs(s.change(edit)), expected);
    assert_eq!(s.sent(), []);
}

#[test]
fn shares_that_cant_be_sent_stay() {
    let s = setup();
    let shares = json!([
        {"id": 1, "type": "project-unknown"},
        {"id": 2, "type": "project", "project": {"id": "1"}, "role": {"id": 10002, "name": "Admins"}},
        {"id": 3, "type": "loggedin"},
    ]);
    s.fake
        .set_in_list(RefKind::Filter, 41, "sharePermissions", shares.clone());
    let from = FilterForm::of(&s.fake.list(RefKind::Filter)[0]);
    let role = Share::Role {
        space: "1".into(),
        role: "10002".into(),
    };
    assert!(from.viewers == [Share::Hidden, role, Share::Everyone]);
    s.sent();
    let edit = |to: &FilterForm| {
        s.change(SiteChange::EditFilter {
            id: "41".into(),
            from: from.clone(),
            to: to.clone(),
        })
    };
    let mut to = from.clone();
    to.name = "Other name".into();
    edit(&to).unwrap();
    assert_eq!(s.sent()[0].1, json!({"name": "Other name"}));
    to.viewers.push(Share::Group { id: "g".into() });
    assert!(reason(edit(&to)).contains("in the browser"));
    let mut new = filter_form("New");
    new.viewers = vec![Share::Hidden];
    assert!(s.change(SiteChange::CreateFilter(new)).is_err());
    assert_eq!(s.sent(), []);
    assert_eq!(s.fake.list(RefKind::Filter)[0]["sharePermissions"], shares);
}

#[test]
fn reason_at_the_field() {
    let s = setup();
    let fields = |result| match result {
        Err(ChangeError::Refused { reason, fields }) => {
            assert_eq!(reason, "");
            fields
        }
        other => panic!("{other:?}"),
    };
    let field = |name: &str, message: &str| vec![(name.to_string(), message.to_string())];
    let taken = field("name", "This name is taken");
    assert_eq!(fields(s.change(new_version("21.0"))), taken);
    let filter = SiteChange::CreateFilter(filter_form("Bugs"));
    assert_eq!(fields(s.change(filter)), taken);
    s.fake
        .set_in_list(RefKind::Sprint, 11, "startDate", Value::Null);
    let from = SprintForm {
        start: None,
        ..s.sprint_form("11")
    };
    let to = from.clone();
    let start = SiteChange::StartSprint { id: 11, from, to };
    let date = field("startDate", "Give it a start date");
    assert_eq!(fields(s.change(start)), date);

    s.fake.trouble(Trouble::Refuse(400, "Not today"));
    assert_eq!(reason(s.change(new_version("9"))), "Not today");
    let version = VersionForm::of(&s.json(RefKind::Version, "21"));
    let to = VersionForm {
        driver: None,
        ..version.clone()
    };
    let (id, from) = ("21".into(), version);
    assert!(reason(s.change(SiteChange::EditVersion { id, from, to })).contains("driver"));
}

#[test]
fn created_but_no_answer() {
    let s = setup();
    let cases = [
        (new_sprint("Sprint 16"), RefKind::Sprint),
        (new_version("2.1"), RefKind::Version),
        (new_component("Orders"), RefKind::Component),
        (
            SiteChange::CreateFilter(filter_form("Mine")),
            RefKind::Filter,
        ),
        (new_board("Second"), RefKind::Board),
    ];
    for (change, kind) in cases {
        let before = s.fake.list(kind).len();
        // Found at once.
        s.fake.trouble(Trouble::LoseAfter);
        let id = s.change(change.clone()).unwrap().unwrap();
        assert_eq!(s.fake.list(kind).len(), before + 1);
        assert!(s.here(kind, &id).is_some());

        // Found by the next try, because the connection stays away for a while.
        let there = s.fake.list(kind);
        s.fake.set_references(kind, there[..before].to_vec());
        s.app_forgets(kind, &id);
        s.fake.trouble(Trouble::LoseAfter);
        s.fake.before_write(|fake| fake.break_reading(true));
        let lost = s.change(change.clone());
        assert!(
            matches!(lost, Err(ChangeError::Offline)),
            "{kind:?} {lost:?}"
        );
        s.fake.break_reading(false);
        s.sent();
        let id = s.change(change).unwrap().unwrap();
        let mut sent = s.sent();
        // It is there, and only had no star yet.
        sent.retain(|(path, _)| !path.ends_with("/favourite"));
        assert_eq!(sent, [], "{kind:?}");
        assert_eq!(s.fake.list(kind).len(), before + 1);
        assert!(s.here(kind, &id).is_some());
    }
    assert!(s.app.unfinished().unwrap().is_empty());

    let add = || SiteChange::AddRelatedWork {
        version: "21".into(),
        work: work("One"),
    };
    s.fake.trouble(Trouble::LoseAfter);
    let id = s.change(add()).unwrap();
    assert_eq!(s.fake.related_work().len(), 1);
    assert_eq!(s.fake.related_work()[0]["relatedWorkId"], json!(id));
    // Not lost, so this is a second one.
    s.change(add()).unwrap();
    assert_eq!(s.fake.related_work().len(), 2);
}

#[test]
fn a_name_that_was_there_already_isnt_ours() {
    let s = setup();
    // Someone else's, and ours never arrived.
    s.fake.trouble(Trouble::LoseBefore);
    let mut version = VersionForm::of(&s.json(RefKind::Version, "21"));
    version.description = "Not theirs".into();
    let change = SiteChange::CreateVersion {
        space: "1".into(),
        version,
    };
    let first = s.change(change.clone());
    assert!(matches!(first, Err(ChangeError::Offline)), "{first:?}");
    let again = s.change(change);
    assert!(matches!(again, Err(ChangeError::Refused { fields, .. }) if fields[0].0 == "name"));
}

#[test]
fn not_there_yet() {
    let s = setup();
    for (change, kind) in [
        (new_sprint("Sprint 11"), RefKind::Sprint),
        (new_board("Board"), RefKind::Board),
    ] {
        let there = s.fake.list(kind).len();
        s.sent();
        s.fake.trouble(Trouble::LoseBefore);
        let started = Utc::now();
        // The one that was there with the same name doesn't count.
        let first = s.change(change.clone());
        let Err(ChangeError::Unsure { again_at }) = first else {
            panic!("{first:?}");
        };
        let wait = again_at - started;
        assert!((TimeDelta::seconds(119)..TimeDelta::seconds(130)).contains(&wait));
        let second = s.change(change.clone());
        assert!(
            matches!(second, Err(ChangeError::Unsure { .. })),
            "{second:?}"
        );
        assert_eq!(s.sent().len(), 1);
        s.time_goes_by(TimeDelta::minutes(3));
        s.change(change).unwrap().unwrap();
        assert_eq!(s.sent().len(), 1);
        assert_eq!(s.fake.list(kind).len(), there + 1);
        assert!(s.app.unfinished().unwrap().is_empty());
    }
}

#[test]
fn another_goal_the_second_time() {
    let s = setup();
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    s.change(new_sprint("Sprint 16")).unwrap_err();
    s.fake.break_reading(false);
    let SiteChange::CreateSprint { board, mut sprint } = new_sprint("Sprint 16") else {
        unreachable!()
    };
    sprint.goal = "Another goal".into();
    let id = s.change(SiteChange::CreateSprint { board, sprint });
    let id = id.unwrap().unwrap();
    assert_eq!(s.fake.list(RefKind::Sprint).len(), 6);
    assert_eq!(s.sprint_form(&id).goal, "Another goal");
}

#[test]
fn what_was_maybe_made_goes_away() {
    let s = setup();
    s.fake.trouble(Trouble::LoseBefore);
    s.change(new_sprint("Sprint 16")).unwrap_err();
    // Sync leaves it alone.
    let rows = s.app.unfinished().unwrap();
    assert!(rows.len() == 1 && rows[0].change == new_sprint("Sprint 16"));
    assert_eq!(rows[0].before, ["", "11", "12", "13", "14", "15"]);
    s.time_goes_by(TimeDelta::minutes(61));
    s.change(new_board("Second")).unwrap();
    assert!(s.app.unfinished().unwrap().is_empty());

    // A refusal leaves nothing behind.
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.change(new_sprint("Sprint 17")).unwrap_err();
    assert!(s.app.unfinished().unwrap().is_empty());
}

#[test]
fn move_sprint() {
    let s = setup();
    let to_front = || SiteChange::MoveSprint {
        board: "3".into(),
        id: 15,
        swaps: vec![14, 13, 12, 11],
    };
    s.sent();
    s.change(to_front()).unwrap();
    assert_eq!(s.sent().len(), 4);
    assert_eq!(s.order(RefKind::Sprint), ["15", "11", "12", "13", "14"]);

    // One goes well, and the next is refused.
    s.fake.before_write(|fake| {
        fake.before_write(|fake| fake.trouble(Trouble::Refuse(400, "No")));
    });
    let back = SiteChange::MoveSprint {
        board: "3".into(),
        id: 15,
        swaps: vec![11, 12, 13, 14],
    };
    assert_eq!(reason(s.change(back.clone())), "No");
    assert_eq!(s.order(RefKind::Sprint), ["11", "15", "12", "13", "14"]);

    // The second swap is lost, but Jira did it.
    let rest = SiteChange::MoveSprint {
        board: "3".into(),
        id: 15,
        swaps: vec![12, 13, 14],
    };
    s.fake.before_write(|fake| {
        fake.before_write(|fake| fake.trouble(Trouble::LoseAfter));
    });
    s.sent();
    s.change(rest).unwrap();
    assert_eq!(s.sent().len(), 3);
    assert_eq!(s.order(RefKind::Sprint), ["11", "12", "13", "14", "15"]);

    // With only one swap, doing it twice would undo it.
    let one = SiteChange::MoveSprint {
        board: "3".into(),
        id: 15,
        swaps: vec![14],
    };
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    let lost = s.change(one.clone());
    assert!(matches!(lost, Err(ChangeError::Offline)), "{lost:?}");
    s.fake.break_reading(false);
    // Another one in between doesn't matter.
    for swaps in [vec![11], vec![11]] {
        let (board, id) = ("3".into(), 12);
        s.change(SiteChange::MoveSprint { board, id, swaps })
            .unwrap();
    }
    s.change(one).unwrap();
    assert_eq!(s.order(RefKind::Sprint), ["11", "12", "13", "15", "14"]);
}

#[test]
fn sync_keeps_my_change() {
    // While sync asks for a list, someone changes something in it and that is stored.
    let cases = [
        (
            RefKind::Filter,
            SiteChange::CreateFilter(filter_form("Mine")),
        ),
        (RefKind::Board, new_board("Second")),
        (RefKind::Version, new_version("2.1")),
        (RefKind::Component, new_component("Orders")),
    ];
    for (kind, change) in cases {
        let mut s = setup();
        // The answer that sync gets is from before the change.
        let (ask, old) = (s.ask.clone(), s.fake.list(kind));
        s.fake.after_references(kind, move |fake| {
            ask.change(&change).unwrap();
            let new = fake.list(kind);
            assert_eq!(new.len(), old.len() + 1);
        });
        s.syncer.refresh_references().unwrap();
        let (here, there) = (s.app.references(kind).unwrap(), s.fake.list(kind));
        assert_eq!(here.len(), there.len());
        assert!(here.iter().all(|it| there.contains(&it.json)), "{kind:?}");
    }

    let mut s = setup();
    let (ask, from) = (s.ask.clone(), s.sprint_form("11"));
    let mut to = from.clone();
    to.goal = "New goal".into();
    s.fake.after_references(RefKind::Sprint, move |_| {
        let edit = SiteChange::EditSprint { id: 11, from, to };
        ask.change(&edit).unwrap();
    });
    s.syncer.refresh_space_lists().unwrap();
    assert_eq!(s.sprint_form("11").goal, "New goal");
}

#[test]
fn an_open_board_shows_the_change() {
    let mut s = setup();
    let configuration = json!({"type": "scrum", "filter": {"id": "41"},
        "columnConfig": {"columns": []}, "ranking": {}});
    let board = "/rest/agile/1.0/board/3";
    s.fake
        .set_answer(&format!("{board}/configuration"), 200, configuration);
    s.fake
        .set_answer(&format!("{board}/quickfilter"), 200, json!({"values": []}));
    s.fake.set_answer(
        "/rest/api/3/project/1/features",
        200,
        json!({"features": [{"feature": "jsw.classic.releases", "state": "ENABLED"},
            {"feature": "jsw.classic.code", "state": "DISABLED"}]}),
    );
    *s.syncer.boards.slot.lock().unwrap() = Some(Some(OpenBoard {
        id: "3".into(),
        asks: Vec::new(),
        spaces: Vec::new(),
    }));
    s.syncer.visit_board().unwrap();
    let settings = |s: &Setup| s.app.board_settings("3").unwrap().unwrap();
    assert!(settings(&s).active_sprints().next().is_none());
    let features = s.app.features("1").unwrap();
    assert!(features.on("jsw.classic.releases") && !features.on("jsw.classic.code"));

    let form = s.sprint_form("11");
    let (from, to) = (form.clone(), form);
    s.change(SiteChange::StartSprint { id: 11, from, to })
        .unwrap();
    s.syncer.visit_board().unwrap();
    assert_eq!(settings(&s).active_sprints().count(), 1);

    // An answer from before a change isn't stored.
    let form = s.sprint_form("12");
    let (ask, from, to) = (s.ask.clone(), form.clone(), form);
    s.fake.after_references(RefKind::Sprint, move |_| {
        let start = SiteChange::StartSprint { id: 12, from, to };
        ask.change(&start).unwrap();
    });
    s.syncer.refresh_board("3").unwrap();
    assert_eq!(settings(&s).active_sprints().count(), 2);

    s.change(SiteChange::DeleteBoard { id: "3".into() })
        .unwrap();
    assert!(s.app.board_settings("3").unwrap().is_none());
}

#[test]
fn features_come_once_a_day() {
    let mut s = setup();
    let path = |space: u64| format!("/rest/api/3/project/{space}/features");
    let answer = json!({"features": [{"feature": "a", "state": "ENABLED"}]});
    s.fake.set_answer(&path(1), 200, answer);
    // The other one fails, and that isn't tried every round.
    let now = Utc::now();
    let asked = |s: &Setup| {
        let requests = s.fake.requests();
        s.fake.forget_requests();
        let all = requests.iter().filter(|line| line.ends_with("/features"));
        all.count()
    };
    s.syncer.fetch_some_features(now).unwrap();
    assert_eq!(asked(&s), 2);
    s.syncer.fetch_some_features(now).unwrap();
    assert_eq!(asked(&s), 0);
    s.syncer
        .fetch_some_features(now + TimeDelta::hours(25))
        .unwrap();
    assert_eq!(asked(&s), 1);
    assert!(s.app.features("1").unwrap().on("a"));
    assert!(s.app.features("2").unwrap() == Features::default());
}

/// The names and states of a company-managed and a team-managed space, as Jira gave them.
#[test]
fn tabs_from_jira() {
    let mut s = setup();
    let classic = ["summary", "list_view", "calendar", "roadmap"];
    let agility = ["summary", "list_view", "calendar"];
    let mut days = 0;
    let mut answer = |s: &mut Setup, kind: &str, names: &[&str], state: &str| {
        let all = names
            .iter()
            .map(|name| json!({"feature": format!("jsw.{kind}.{name}"), "state": state}));
        let answer = json!({"features": all.collect::<Vec<_>>()});
        s.fake
            .set_answer("/rest/api/3/project/1/features", 200, answer);
        days += 2;
        let later = Utc::now() + TimeDelta::days(days);
        s.syncer.fetch_some_features(later).unwrap();
        s.app.features("1").unwrap()
    };
    for (kind, names) in [("classic", &classic[..]), ("agility", &agility[..])] {
        for name in names {
            let full = format!("jsw.{kind}.{name}");
            let features = answer(&mut s, kind, names, "DISABLED");
            assert!(features.off(&[&full]) && !features.on(&full), "{full}");
            assert!(features.off(&["jsw.other", &full]));
            let features = answer(&mut s, kind, names, "ENABLED");
            assert!(!features.off(&[&full]) && features.on(&full), "{full}");
        }
    }
    // Jira doesn't list this one for a team-managed space, so it isn't off.
    let features = answer(&mut s, "agility", &agility, "DISABLED");
    assert!(!features.off(&["jsw.classic.roadmap"]));

    // Without an answer nothing is off.
    for status in [400, 403, 404] {
        let mut s = setup();
        s.fake
            .set_answer("/rest/api/3/project/1/features", status, json!({}));
        s.syncer.fetch_some_features(Utc::now()).unwrap();
        let features = s.app.features("1").unwrap();
        assert!(!features.off(&["jsw.classic.summary", "jsw.agility.summary"]));
    }
}

#[test]
fn deleted_by_someone_else() {
    let s = setup();
    let form = s.sprint_form("11");
    s.fake.remove_from_list(RefKind::Sprint, 11);
    let (from, to) = (form.clone(), form);
    let start = SiteChange::StartSprint { id: 11, from, to };
    assert!(reason(s.change(start)).contains("gone"));
    assert!(s.here(RefKind::Sprint, "11").is_none());

    s.fake.remove_from_list(RefKind::Version, 21);
    let archive = SiteChange::ArchiveVersion {
        id: "21".into(),
        on: true,
    };
    assert!(reason(s.change(archive)).contains("gone"));
    assert!(s.here(RefKind::Version, "21").is_none());

    // Then there is nothing left to delete.
    s.fake.remove_from_list(RefKind::Filter, 41);
    s.fake.remove_from_list(RefKind::Board, 3);
    s.change(SiteChange::DeleteFilter { id: "41".into() })
        .unwrap();
    s.change(SiteChange::DeleteBoard { id: "3".into() })
        .unwrap();
    let remove = SiteChange::RemoveRelatedWork {
        version: "22".into(),
        id: "work-9".into(),
    };
    s.change(remove).unwrap();
    assert!(s.here(RefKind::Filter, "41").is_none());

    // Refused for another reason, so it stays.
    s.fake.trouble(Trouble::Refuse(403, "Not you"));
    let archive = SiteChange::ArchiveVersion {
        id: "22".into(),
        on: true,
    };
    assert_eq!(reason(s.change(archive)), "Not you");
    assert!(s.here(RefKind::Version, "22").is_some());
}

#[test]
fn dead_token() {
    let s = setup();
    s.fake.answer_as_anonymous(true);
    let changes = [
        SiteChange::DeleteFilter { id: "41".into() },
        SiteChange::ArchiveVersion {
            id: "21".into(),
            on: true,
        },
        SiteChange::MoveSprint {
            board: "3".into(),
            id: 12,
            swaps: vec![11],
        },
        new_version("2.1"),
        new_sprint("Sprint 16"),
    ];
    for change in changes {
        let result = s.change(change);
        assert!(matches!(result, Err(ChangeError::SignIn)), "{result:?}");
    }
    assert!(s.here(RefKind::Filter, "41").is_some());
    assert!(s.here(RefKind::Version, "21").is_some());
    assert_eq!(s.order(RefKind::Sprint).len(), 5);
}

#[test]
fn slow_down_and_offline() {
    let s = setup();
    s.fake.fail_next(429, &[("Retry-After", "7")]);
    let archive = || SiteChange::ArchiveVersion {
        id: "21".into(),
        on: true,
    };
    for _ in 0..2 {
        let result = s.change(archive());
        let Err(ChangeError::SlowDown { until }) = result else {
            panic!("{result:?}");
        };
        assert!(until - Utc::now() < TimeDelta::seconds(8));
    }
    s.syncer.client.forget_wait();
    s.fake.trouble(Trouble::LoseBefore);
    assert!(matches!(s.change(archive()), Err(ChangeError::Offline)));
    // After sync stopped.
    s.ask.changing.home.as_ref().unwrap().close();
    assert!(matches!(s.change(archive()), Err(ChangeError::Offline)));
    let nobody = Ask::nobody().change(&archive());
    assert!(matches!(nobody, Err(ChangeError::Offline)));
}

#[test]
fn board_from_spaces() {
    let s = setup();
    let may = json!({"permissions": {"CREATE_SHARED_OBJECTS": {"havePermission": true}}});
    s.fake.set_answer("/rest/api/3/mypermissions", 200, may);
    let change = SiteChange::CreateBoard(BoardForm {
        name: "Both".into(),
        scrum: true,
        from: BoardFrom::Spaces {
            ids: vec!["1".into(), "2".into()],
            filter: None,
        },
        space: None,
    });
    // The filter is made, and the board is refused.
    s.fake.before_write(|fake| {
        fake.before_write(|fake| fake.trouble(Trouble::Refuse(400, "No")));
    });
    assert_eq!(reason(s.change(change.clone())), "No");
    s.sent();
    s.change(change).unwrap();
    let filters = s.app.references(RefKind::Filter).unwrap();
    let filter = filters.iter().find(|it| it.name == "Filter for Both");
    let filter = filter.unwrap();
    assert_eq!(filter.json["jql"], "project in (1, 2) ORDER BY Rank ASC");
    assert_eq!(FilterForm::of(&filter.json).viewers.len(), 2);
    let id: u64 = filter.id.parse().unwrap();
    let body =
        json!({"name": "Both", "type": "scrum", "filterId": id, "location": {"type": "user"}});
    assert_eq!(s.sent(), [("POST /rest/agile/1.0/board".to_string(), body)]);
}

#[test]
fn board_with_the_name_of_a_deleted_one() {
    let s = setup();
    let may = json!({"permissions": {"CREATE_SHARED_OBJECTS": {"havePermission": true}}});
    s.fake.set_answer("/rest/api/3/mypermissions", 200, may);
    let board = |space: &str| {
        SiteChange::CreateBoard(BoardForm {
            name: "Both".into(),
            scrum: false,
            from: BoardFrom::Spaces {
                ids: vec![space.into()],
                filter: None,
            },
            space: None,
        })
    };
    // The filter of the first one is still there, and is about another space.
    for space in ["1", "2", "2"] {
        s.change(board(space)).unwrap();
    }
    let filters = s.app.references(RefKind::Filter).unwrap();
    let mut names: Vec<_> = filters.iter().map(|it| &*it.name).collect();
    names.retain(|it| it.starts_with("Filter for"));
    names.sort();
    assert_eq!(names, ["Filter for Both", "Filter for Both 2"]);
}

#[test]
fn stops_with_sync() {
    let s = setup();
    let handle = SyncHandle::start(s.syncer);
    let ask = handle.ask();
    ask.change(&new_version("2.1")).unwrap();
    handle.stop();
    let after = ask.change(&new_version("2.2"));
    assert!(matches!(after, Err(ChangeError::Offline)));
}

#[test]
fn jira_content_never_in_debug() {
    let error = ChangeError::Refused {
        reason: "Made-up reason".into(),
        fields: vec![("name".into(), "Made-up".into())],
    };
    assert!(!format!("{error:?} {error}").contains("Made-up"));
}

impl Setup {
    fn app_forgets(&self, kind: RefKind, id: &str) {
        let mut store = self.app.again().unwrap();
        store.remove_reference(kind, id).unwrap();
    }
}

#[test]
fn permissions() {
    let mut s = setup();
    let may = |s: &Setup, names: &[&str]| {
        let has = |name: &&str| (name.to_string(), json!({"havePermission": true}));
        let all: Map<String, Value> = names.iter().map(has).collect();
        let path = "/rest/api/3/mypermissions";
        s.fake.set_answer(path, 200, json!({"permissions": all}));
        s.syncer.client.permissions("1").unwrap()
    };
    let cases = [
        ("ADMINISTER_PROJECTS", (true, true, true)),
        ("MANAGE_VERSIONS", (true, true, false)),
        ("ADMINISTER", (true, false, true)),
        ("EDIT_ISSUES", (false, false, false)),
    ];
    for (name, expected) in cases {
        let may = may(&s, &[name]);
        let found = (may.versions, may.delete_versions, may.components);
        assert_eq!(found, expected, "{name}");
        // The same after it was stored.
        let now = Utc::now();
        let store = &mut s.syncer.store;
        store.save_space("1", &[], &Vec::new(), &may, now).unwrap();
        assert_eq!(store.may("1").unwrap(), Some(may));
    }
    let sprints = may(&s, &["MANAGE_SPRINTS_PERMISSION", "CREATE_SHARED_OBJECTS"]);
    assert!(sprints.sprints && sprints.share);
    let (now, store) = (Utc::now(), &mut s.syncer.store);
    store
        .save_space("1", &[], &Vec::new(), &sprints, now)
        .unwrap();
    let one = ["1".to_string()];
    let both = ["1".to_string(), "2".into()];
    assert!(store.may_sprints(&one).unwrap());
    assert!(!store.may_sprints(&both).unwrap());
}

#[test]
fn starting_keeps_the_dates_of_a_colleague() {
    let s = setup();
    let from = s.sprint_form("11");
    let end = "2027-01-25T09:00:00.000Z";
    s.fake
        .set_in_list(RefKind::Sprint, 11, "endDate", json!(end));
    s.change(SiteChange::StartSprint {
        id: 11,
        from: from.clone(),
        to: from.clone(),
    })
    .unwrap();
    assert_eq!(s.fake.list(RefKind::Sprint)[0]["endDate"], end);
    assert_eq!(s.json(RefKind::Sprint, "11")["endDate"], end);

    // You changed it too.
    s.fake
        .set_in_list(RefKind::Sprint, 12, "endDate", json!(end));
    let from = s.sprint_form("12");
    let mut to = from.clone();
    to.end = "2027-01-20T09:00:00Z".parse().ok();
    let start = SiteChange::StartSprint { id: 12, from, to };
    assert!(theirs(s.change(start))["end"].is_string());
    assert_eq!(s.fake.list(RefKind::Sprint)[1]["state"], "future");
}

#[test]
fn a_second_try_that_fails_halfway_makes_no_third() {
    let s = setup();
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    s.change(new_sprint("Sprint 16")).unwrap_err();
    s.fake.break_reading(false);
    let again = SiteChange::CreateSprint {
        board: "3".into(),
        sprint: SprintForm {
            name: "Sprint 16".into(),
            goal: "Another goal".into(),
            ..SprintForm::default()
        },
    };
    s.fake.trouble(Trouble::LoseBefore);
    s.change(again.clone()).unwrap_err();
    let id = s.change(again).unwrap().unwrap();
    assert_eq!(s.fake.list(RefKind::Sprint).len(), 6);
    assert_eq!(s.sprint_form(&id).goal, "Another goal");
    assert!(s.app.unfinished().unwrap().is_empty());
}

#[test]
fn pressed_twice_makes_one() {
    let s = setup();
    for (change, kind) in [
        (new_sprint("Sprint 16"), RefKind::Sprint),
        (new_board("Second"), RefKind::Board),
    ] {
        let before = s.fake.list(kind).len();
        let (sender, second) = mpsc::channel();
        let (ask, again) = (s.ask.clone(), change.clone());
        // The second press comes while Jira is making it.
        s.fake.before_write(move |_| {
            std::thread::spawn(move || sender.send(ask.change(&again).unwrap()));
            std::thread::sleep(std::time::Duration::from_millis(100));
        });
        let first = s.change(change.clone()).unwrap();
        assert_eq!(second.recv().unwrap(), first);
        assert_eq!(s.fake.list(kind).len(), before + 1);
        // Later it's a new one.
        assert_ne!(s.change(change).unwrap(), first);
    }
}

#[test]
fn two_changes_at_once() {
    let s = setup();
    let ask = s.ask.clone();
    s.fake.after_references(RefKind::Version, move |_| {
        ask.change(&new_version("2.1")).unwrap();
    });
    let (id, after) = ("23".into(), None);
    s.change(SiteChange::MoveVersion { id, after }).unwrap();
    assert_eq!(s.app.references(RefKind::Version).unwrap().len(), 4);
    assert_eq!(s.order(RefKind::Version)[0], "23");
}

#[test]
fn asks_again_once_per_round() {
    let mut s = setup();
    let ask = s.ask.clone();
    // Both answers are old by the time they are here.
    s.fake.after_references(RefKind::Filter, move |fake| {
        ask.change(&SiteChange::CreateFilter(filter_form("One")))
            .unwrap();
        let again = ask.clone();
        fake.after_references(RefKind::Filter, move |_| {
            again
                .change(&SiteChange::CreateFilter(filter_form("Two")))
                .unwrap();
        });
    });
    s.syncer.refresh_references().unwrap();
    let requests = s.fake.requests();
    let asked = requests.iter().filter(|it| it.contains("filter/search"));
    assert_eq!(asked.count(), 2);
    assert_eq!(s.app.references(RefKind::Filter).unwrap().len(), 3);
}

#[test]
fn a_filter_shared_twice_is_still_ours() {
    let s = setup();
    let space = Share::Space { id: "1".into() };
    let mut form = filter_form("Mine");
    (form.viewers, form.editors) = (vec![space.clone()], vec![space]);
    let create = SiteChange::CreateFilter(form);
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    s.change(create.clone()).unwrap_err();
    s.fake.break_reading(false);
    let made = s.fake.list(RefKind::Filter)[1]["id"]
        .as_str()
        .unwrap()
        .parse();
    // Jira keeps it only among those who can edit.
    let id: u64 = made.unwrap();
    s.fake
        .set_in_list(RefKind::Filter, id, "sharePermissions", json!([]));
    assert_eq!(s.change(create).unwrap(), Some(id.to_string()));
}

#[test]
fn a_refusal_keeps_its_reason() {
    let s = setup();
    s.fake.trouble(Trouble::Refuse(400, "Not today"));
    s.fake.before_write(|fake| fake.break_reading(true));
    let id = "21".into();
    assert_eq!(reason(s.change(SiteChange::Unrelease { id })), "Not today");
}

#[test]
fn what_jira_cant_show_after_a_change_stays() {
    let s = setup();
    s.fake.before_write(|fake| fake.break_reading(true));
    let (id, to) = ("41".into(), "kim".into());
    s.change(SiteChange::GiveFilter { id, to }).unwrap();
    assert!(s.here(RefKind::Filter, "41").is_some());
}

#[test]
fn an_older_filter_with_the_same_query_isnt_the_new_one() {
    let s = setup();
    s.change(SiteChange::CreateFilter(filter_form("Mine")))
        .unwrap();
    let mut shared = filter_form("Mine");
    shared.viewers = vec![Share::Space { id: "1".into() }];
    s.fake.trouble(Trouble::LoseBefore);
    let create = SiteChange::CreateFilter(shared);
    let lost = s.change(create.clone());
    assert!(matches!(lost, Err(ChangeError::Offline)), "{lost:?}");
    let again = s.change(create);
    assert!(matches!(again, Err(ChangeError::Refused { fields, .. }) if fields[0].0 == "name"));
}

#[test]
fn moving_a_sprint_back_later() {
    let s = setup();
    let swap = || SiteChange::MoveSprint {
        board: "3".into(),
        id: 15,
        swaps: vec![14],
    };
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    s.change(swap()).unwrap_err();
    s.fake.break_reading(false);
    s.ask.changing.memory.lock().unwrap().moving[0].at -= TimeDelta::minutes(3);
    s.change(swap()).unwrap();
    assert_eq!(s.order(RefKind::Sprint), ["11", "12", "13", "14", "15"]);
}

#[test]
fn settle_a_conflict() {
    let form = |name: &str, goal: &str| SprintForm {
        name: name.into(),
        goal: goal.into(),
        ..SprintForm::default()
    };
    let edit = |from, to| SiteChange::EditSprint { id: 11, from, to };
    let change = edit(form("Old", "Old goal"), form("Mine", "My goal"));
    let theirs = json!({"name": "Theirs"});
    let wanted = change.wanted();
    assert_eq!(wanted["name"], "Mine");

    let mine = change.settled(&theirs);
    assert!(mine == edit(form("Theirs", "Old goal"), form("Mine", "My goal")));

    // There is nothing to settle for something new.
    let new = new_sprint("Sprint 9");
    assert!(new.settled(&theirs) == new);
    assert_eq!(new.wanted(), Value::Null);
}

fn role(id: u64) -> Share {
    Share::Role {
        space: "1".into(),
        role: id.to_string(),
    }
}

fn group(id: &str) -> Share {
    Share::Group { id: id.into() }
}

/// Filter 41 with these shares in Jira.
fn shared(s: &Setup, viewers: Value, editors: Value) -> FilterForm {
    s.fake
        .set_in_list(RefKind::Filter, 41, "sharePermissions", viewers);
    s.fake
        .set_in_list(RefKind::Filter, 41, "editPermissions", editors);
    s.sent();
    FilterForm::of(&s.fake.list(RefKind::Filter)[0])
}

fn edit_shares(
    s: &Setup,
    from: &FilterForm,
    viewers: Vec<Share>,
) -> Result<Option<String>, ChangeError> {
    let (id, from) = ("41".into(), from.clone());
    let to = FilterForm {
        viewers,
        ..from.clone()
    };
    s.change(SiteChange::EditFilter { id, from, to })
}

fn viewers(s: &Setup) -> Vec<Share> {
    let there = FilterForm::of(&s.fake.list(RefKind::Filter)[0]).viewers;
    assert!(there == FilterForm::of(&s.json(RefKind::Filter, "41")).viewers);
    there
}

fn admins() -> Value {
    json!({"id": 2, "type": "project", "project": {"id": "1"},
        "role": {"id": 10002, "name": "Admins"}})
}

fn paths(s: &Setup) -> Vec<String> {
    s.sent().into_iter().map(|(path, _)| path).collect()
}

#[test]
fn hidden_shares_stay() {
    let s = setup();
    let hidden = json!([{"id": 1, "type": "project-unknown"}]);
    for (see, change) in [(hidden.clone(), json!([])), (json!([]), hidden.clone())] {
        let from = shared(&s, see.clone(), change.clone());
        let mut viewers = from.viewers.clone();
        viewers.push(group("g"));
        let refused = edit_shares(&s, &from, viewers);
        assert!(reason(refused).contains("in the browser"));
        let mut to = from.clone();
        to.name = "Other".into();
        to.editors.push(group("g"));
        let id = "41".to_string();
        let edit = |to| SiteChange::EditFilter {
            id: id.clone(),
            from: from.clone(),
            to,
        };
        assert!(reason(s.change(edit(to.clone()))).contains("in the browser"));
        assert_eq!(s.sent(), []);
        to.editors = from.editors.clone();
        to.name = format!("Other {}", see.as_array().unwrap().len());
        s.change(edit(to.clone())).unwrap();
        assert_eq!(s.sent()[0].1, json!({"name": to.name}));
    }
}

#[test]
fn reads_a_role() {
    let filter = json!({"sharePermissions": [admins()], "editPermissions": [admins()]});
    let form = FilterForm::of(&filter);
    assert!(form.viewers == [role(10002)] && form.editors == [Share::Hidden]);
}

#[test]
fn share_a_role() {
    let s = setup();
    let old = json!([{"id": 7, "type": "group", "group": {"groupId": "g"}},
        {"id": 8, "type": "group", "group": {"groupId": "h"}}]);
    let from = shared(&s, old, json!([]));
    let mut to = from.clone();
    to.name = "Shared".into();
    to.editors = vec![group("e")];
    to.viewers = vec![role(10002), Share::Person { id: "kim".into() }];
    let id = "41".into();
    s.change(SiteChange::EditFilter { id, from, to }).unwrap();
    let sent = s.sent();
    let first = json!({"name": "Shared",
        "editPermissions": [{"type": "group", "group": {"groupId": "e"}}]});
    let path = "/rest/api/3/filter/41";
    assert_eq!(sent[0], (format!("PUT {path}"), first));
    assert_eq!(sent[1].0, format!("DELETE {path}/permission/7"));
    // That one gave the other a new id.
    assert!(sent[2].0.starts_with(&format!("DELETE {path}/permission/")));
    let added = json!({"type": "projectRole", "projectId": "1", "projectRoleId": "10002"});
    assert_eq!(sent[3], (format!("POST {path}/permission"), added));
    assert_eq!(sent[4].1, json!({"type": "user", "accountId": "kim"}));
    assert_eq!(sent.len(), 5);
    assert!(viewers(&s) == [role(10002), Share::Person { id: "kim".into() }]);

    let from = FilterForm::of(&s.json(RefKind::Filter, "41"));
    let owner = json!({"accountId": "kim"});
    s.fake.set_in_list(RefKind::Filter, 41, "owner", owner);
    let text = reason(edit_shares(&s, &from, vec![group("g")]));
    assert!(text.contains("Only the owner"), "{text}");
    assert_eq!(s.sent(), []);
}

#[test]
fn a_new_filter_for_a_role() {
    let s = setup();
    let mut new = filter_form("New");
    new.viewers = vec![group("g"), role(NOT_YOUR_ROLE)];
    let half = |change| match s.change(change) {
        Err(ChangeError::HalfShared {
            added: true, made, ..
        }) => made,
        other => panic!("{other:?}"),
    };
    let id = half(SiteChange::CreateFilter(new.clone())).unwrap();
    let sent = s.sent();
    let list = json!([{"type": "group", "group": {"groupId": "g"}}]);
    assert_eq!(sent[0].1["sharePermissions"], list);
    let there = s.fake.list(RefKind::Filter);
    assert!(there[1]["id"] == *id && there[1]["favourite"] == true);

    // The next try edits the one that is there, also with another name.
    let from = FilterForm::of(&there[1]);
    let to = FilterForm {
        name: "Newer".into(),
        viewers: vec![group("g"), role(10002)],
        ..new.clone()
    };
    let edit = SiteChange::EditFilter { id, from, to };
    s.change(edit).unwrap();
    let there = s.fake.list(RefKind::Filter);
    assert_eq!((there.len(), &there[1]["name"]), (2, &json!("Newer")));
    assert!(FilterForm::of(&there[1]).viewers == [group("g"), role(10002)]);

    // Another new one never takes the place of one that is half done.
    half(SiteChange::CreateFilter(new.clone())).unwrap();
    new.jql = "project = TWO".into();
    new.viewers.clear();
    let _ = s.change(SiteChange::CreateFilter(new));
    let there = s.fake.list(RefKind::Filter);
    assert_ne!(there[2]["jql"], "project = TWO");
}

#[test]
fn undo_half_shared() {
    let s = setup();
    let from = shared(&s, json!([]), json!([]));
    let tried = FilterForm {
        viewers: vec![group("h"), role(NOT_YOUR_ROLE)],
        ..from.clone()
    };
    let half = edit_shares(&s, &from, tried.viewers.clone());
    assert!(matches!(half, Err(ChangeError::HalfShared { .. })));
    assert!(viewers(&s) == [group("h")]);
    // From what was tried, back to what it was.
    edit_shares(&s, &tried, Vec::new()).unwrap();
    assert!(viewers(&s).is_empty());
}

#[test]
fn half_shared_and_then_private() {
    let s = setup();
    let from = shared(&s, json!([]), json!([]));
    let half = edit_shares(&s, &from, vec![group("h"), role(NOT_YOUR_ROLE)]);
    assert!(matches!(half, Err(ChangeError::HalfShared { .. })));
    let from = FilterForm::of(&s.fake.list(RefKind::Filter)[0]);
    assert!(from.viewers == [group("h")]);
    // Someone makes it private in the browser, and sync hasn't seen that.
    shared(&s, json!([]), json!([]));
    let to = FilterForm {
        jql: "project = NEW".into(),
        ..from.clone()
    };
    let id = "41".into();
    s.change(SiteChange::EditFilter { id, from, to }).unwrap();
    assert_eq!(s.sent()[0].1, json!({"jql": "project = NEW"}));
    assert!(viewers(&s).is_empty());
}

#[test]
fn role_you_are_not_in() {
    let s = setup();
    let mut theirs = admins();
    theirs["role"]["id"] = json!(NOT_YOUR_ROLE);
    let from = shared(&s, json!([theirs]), json!([]));
    edit_shares(&s, &from, vec![role(NOT_YOUR_ROLE), group("g")]).unwrap();
    let path = "POST /rest/api/3/filter/41/permission".to_string();
    assert_eq!(s.sent(), [(path, json!({"type": "group", "groupId": "g"}))]);
    assert!(viewers(&s) == [role(NOT_YOUR_ROLE), group("g")]);
}

#[test]
fn half_shared() {
    let s = setup();
    let old = json!([{"id": 7, "type": "group", "group": {"groupId": "g"}}]);
    let from = shared(&s, old, json!([]));
    let wanted = vec![group("h"), role(NOT_YOUR_ROLE), group("i")];
    match edit_shares(&s, &from, wanted) {
        Err(ChangeError::HalfShared {
            share,
            added,
            reason,
            ..
        }) => {
            assert!(share == role(NOT_YOUR_ROLE) && added);
            assert_eq!(reason, "You aren't in this role");
        }
        other => panic!("{other:?}"),
    }
    assert!(viewers(&s) == [group("h")]);
    // Without that role it works, and it isn't seen as a change by someone else.
    s.sent();
    edit_shares(&s, &from, vec![group("h"), group("i")]).unwrap();
    assert!(viewers(&s) == [group("h"), group("i")]);

    // Someone who should go still sees it, and then nobody new does.
    let from = shared(&s, json!([admins()]), json!([]));
    s.fake.trouble(Trouble::Refuse(400, "Not today"));
    let half = edit_shares(&s, &from, vec![group("h")]);
    assert!(matches!(
        half,
        Err(ChangeError::HalfShared { added: false, .. })
    ));
    assert!(viewers(&s) == [role(10002)]);
    assert_eq!(paths(&s).len(), 1);

    // Someone else shared it since.
    s.fake.set_in_list(
        RefKind::Filter,
        41,
        "sharePermissions",
        json!([{"id": 9, "type": "group", "group": {"groupId": "x"}}]),
    );
    let changed = edit_shares(&s, &from, vec![group("h")]);
    assert!(matches!(changed, Err(ChangeError::Changed { .. })));
}

#[test]
fn editors_can_see() {
    let s = setup();
    let space = Share::Space { id: "1".into() };
    let from = shared(&s, json!([]), json!([]));
    let to = FilterForm {
        viewers: vec![space.clone(), group("g")],
        editors: vec![space],
        ..from.clone()
    };
    let edit = |from: &FilterForm| {
        let (id, from, to) = ("41".into(), from.clone(), to.clone());
        s.change(SiteChange::EditFilter { id, from, to }).unwrap();
        s.sent()
    };
    let list = json!([{"type": "group", "group": {"groupId": "g"}}]);
    assert_eq!(edit(&from)[0].1["sharePermissions"], list);
    let there = FilterForm::of(&s.fake.list(RefKind::Filter)[0]);
    assert_eq!(edit(&there), []);
    assert_eq!(edit(&from), []);
}

#[test]
fn everyone_is_alone() {
    let s = setup();
    let from = shared(&s, json!([admins()]), json!([]));
    let wanted = vec![role(10002), Share::Everyone, group("g")];
    edit_shares(&s, &from, wanted.clone()).unwrap();
    assert_eq!(paths(&s), ["POST /rest/api/3/filter/41/permission"]);
    assert!(viewers(&s) == [Share::Everyone]);

    let from = shared(&s, json!([]), json!([]));
    edit_shares(&s, &from, vec![group("g"), Share::Everyone]).unwrap();
    let everyone = json!({"sharePermissions": [{"type": "authenticated"}]});
    assert_eq!(s.sent()[0].1, everyone);
}

#[test]
fn who_to_share_with() {
    let s = setup();
    let roles = json!([
        {"id": 10002, "name": "Administrators", "translatedName": "Beheerders"},
        {"id": 10003, "name": "atlassian-addons-project-access"},
    ]);
    s.fake
        .set_answer("/rest/api/3/project/1/roledetails", 200, roles);
    let all = s.ask.roles("1").unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!((&*all[0].id, &*all[0].name), ("10002", "Beheerders"));

    let who = |id: &str, kind: &str| json!({"accountId": id, "displayName": id, "accountType": kind, "active": true});
    let people = json!([who("kim", "atlassian"), who("bot", "app")]);
    s.fake.set_answer("/rest/api/3/user/search", 200, people);
    let all = s.ask.people_on_site("k").unwrap();
    assert!(all.len() == 1 && all[0].id == "kim");

    let path = "/rest/api/3/filter/defaultShareScope";
    for (scope, shares) in [
        ("PRIVATE", false),
        ("AUTHENTICATED", true),
        ("GLOBAL", true),
    ] {
        s.fake.set_answer(path, 200, json!({"scope": scope}));
        assert_eq!(s.ask.shares_new_ones().unwrap(), shares);
    }
}

/// Before sync looks at the board again.
#[test]
fn boards_know_a_change_at_once() {
    let mut s = setup();
    let listed = |id: u64| crate::board::Sprint::of(&id.to_string(), "Old", &sprint(id, "future"));
    let column = crate::board::Column {
        name: "Done".into(),
        statuses: Vec::new(),
        min: None,
        max: None,
    };
    let board = |id: &str| crate::board::BoardSettings {
        id: id.into(),
        kind: crate::board::BoardKind::Scrum,
        filter: None,
        filter_id: None,
        sub_filter: None,
        columns: vec![column.clone()],
        limits: crate::board::LimitCounts::None,
        custom_filters: Vec::new(),
        sprints: [11, 12, 13].into_iter().filter_map(listed).collect(),
        backlog: crate::board::Backlog::None,
        rank_field: String::new(),
        estimate: None,
    };
    for id in ["3", "4"] {
        s.app.save_board(&board(id), &[]).unwrap();
    }
    let shown = |s: &Setup, board: &str| {
        let settings = s.app.board_settings(board).unwrap().unwrap();
        let all = settings.sprints.into_iter();
        all.map(|it| (it.id, it.active)).collect::<Vec<_>>()
    };
    let form = s.sprint_form("12");
    let (from, to) = (form.clone(), form);
    s.change(SiteChange::StartSprint { id: 12, from, to })
        .unwrap();
    // On every board that has it, and active ones come first.
    for board in ["3", "4"] {
        assert_eq!(shown(&s, board), [(12, true), (11, false), (13, false)]);
    }
    let mut told = Vec::new();
    while let Ok(event) = s.events.try_recv() {
        if let SyncEvent::BoardChanged { id } = event {
            told.push(id);
        }
    }
    assert!(told.contains(&"3".to_string()) && told.contains(&"4".to_string()));

    // A new one is only on the board where it was made.
    let made = s.change(new_sprint("Sprint 16")).unwrap().unwrap();
    let made: u64 = made.parse().unwrap();
    assert_eq!(shown(&s, "3").last(), Some(&(made, false)));
    assert_eq!(shown(&s, "4").len(), 3);

    s.change(SiteChange::DeleteSprint { id: 11 }).unwrap();
    assert_eq!(shown(&s, "4"), [(12, true), (13, false)]);
    let closed = |s: &Setup| {
        let all = s.app.closed_sprints("4").unwrap().into_iter();
        all.map(|it| it.id).collect::<Vec<_>>()
    };
    assert_eq!(closed(&s), Vec::<u64>::new());

    let up = SiteChange::MoveSprint {
        board: "3".into(),
        id: made,
        swaps: vec![13],
    };
    s.change(up).unwrap();
    let place = |id: u64| shown(&s, "3").iter().position(|it| it.0 == id);
    assert!(place(made) < place(13));

    // One that closes is in the other list right away.
    let done = Reference {
        kind: RefKind::Sprint,
        id: "12".into(),
        name: "Sprint 12".into(),
        json: sprint(12, "closed"),
    };
    s.app.save_references(std::slice::from_ref(&done)).unwrap();
    s.app.show_sprint("12", Some(&done)).unwrap();
    assert_eq!(shown(&s, "4"), [(13, false)]);
    assert_eq!(closed(&s), [12]);

    // Also when sync took it off its own board just before that.
    let mut without = board("3");
    without.sprints.clear();
    s.app.save_board(&without, &[]).unwrap();
    let done = Reference {
        id: "13".into(),
        json: sprint(13, "closed"),
        ..done
    };
    s.app.save_references(std::slice::from_ref(&done)).unwrap();
    s.app.show_sprint("13", Some(&done)).unwrap();
    let all = s.app.closed_sprints("3").unwrap();
    assert!(all.iter().any(|it| it.id == 13));
}
