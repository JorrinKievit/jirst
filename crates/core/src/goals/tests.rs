use std::time::Duration;

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    ask::{FieldKind, FormField, Questions},
    edits::{Change, EditState, NewItem, new_id},
    facts::Index,
    fake_jira::{ACCOUNT_ID, FakeJira, GOALS, PROJECT, goal, home_id, item},
    jql::{Names, parse},
    model::Account,
    query::options,
    rows::{Row, RowsView, rows},
    store::DbKey,
};

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    events: async_channel::Receiver<SyncEvent>,
    _dir: TempDir,
}

/// AB-1 has two goals and a project, and AB-2 has nothing. AB-3 has a goal that is gone.
fn setup() -> Setup {
    let fake = FakeJira::start();
    let field = |id: &str, name: &str, custom: &str, kind: &str| {
        json!({"id": id, "name": name, "clauseNames": [name], "searchable": true,
            "schema": {"type": kind,
                "custom": format!("com.atlassian.jira.plugin.system.customfieldtypes:{custom}")}})
    };
    let fields = vec![
        field(GOALS, "Goals", "goals", "array"),
        field(
            PROJECT,
            "Project[AtlassianProject]",
            "atlas-project",
            "atlas-project",
        ),
    ];
    fake.set_references(RefKind::Field, fields);
    fake.set_homes(vec![
        goal("goal", 1, "Happy crew"),
        goal("goal", 2, "A \"quiet\" boat\\ferry"),
        goal("goal", 3, "More boats"),
        goal("project", 7, "New harbour"),
        goal("project", 8, "Night boats"),
    ]);
    let mut items: Vec<Value> = (1..=3)
        .map(|id| item(id, chrono::Duration::days(1)))
        .collect();
    let ids = |all: &[u64]| -> Vec<Value> {
        all.iter()
            .map(|it| json!({"id": home_id("goal", *it)}))
            .collect()
    };
    items[0]["fields"][GOALS] = json!(ids(&[1, 2]));
    items[0]["fields"][PROJECT] = json!({"id": home_id("project", 7)});
    items[2]["fields"][GOALS] = json!(ids(&[99]));
    fake.set_items(items);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("copy.db"), &DbKey::random().unwrap()).unwrap();
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam Sample".into(),
    };
    let (sender, events) = async_channel::unbounded();
    let mut syncer = Syncer::new(fake.client(), store, account, sender);
    syncer.round().unwrap();
    fake.forget_requests();
    Setup {
        fake,
        syncer,
        events,
        _dir: dir,
    }
}

impl Setup {
    fn value(&self, item: u64, field: &str) -> Value {
        let item = self.syncer.store.work_item(&format!("AB-{item}"));
        item.unwrap().unwrap().fields[field].clone()
    }

    /// The names of the goals of a work item, as people see them.
    fn goals(&self, item: u64) -> Vec<String> {
        let value = self.value(item, GOALS);
        let all = value.as_array().into_iter().flatten();
        all.map(|it| it["name"].as_str().unwrap_or("?").into())
            .collect()
    }

    fn asked(&self) -> usize {
        let all = self.fake.requests();
        all.iter().filter(|it| it.contains("graphql")).count()
    }

    /// Links and unlinks goals, which a search gave.
    fn change(&mut self, item: u64, add: &[u64], remove: &[u64]) {
        let mut all = |all: &[u64]| -> Vec<Value> {
            let ids: Vec<String> = all.iter().map(|it| home_id("goal", *it)).collect();
            let found = self.fake.client().goals_by_id(HomeKind::Goal, &ids);
            let found = found.unwrap();
            // As the answers to questions are kept.
            self.syncer.keep_homes(HomeKind::Goal, &found).unwrap();
            found.iter().map(Goal::json).collect()
        };
        let change = Change::Items {
            field: GOALS.into(),
            name: "Goals".into(),
            add: all(add),
            remove: all(remove),
        };
        self.syncer
            .store
            .add_edit(item, change, Utc::now())
            .unwrap();
    }

    fn send_after(&mut self, seconds: i64) {
        let now = Utc::now() + chrono::TimeDelta::seconds(seconds);
        self.syncer.send_edits(now).unwrap();
    }

    fn states(&self) -> Vec<EditState> {
        let edits = self.syncer.store.edits().unwrap();
        edits.into_iter().map(|it| it.state).collect()
    }

    fn known(&self) -> (Index, Names) {
        let store = &self.syncer.store;
        (
            Index::load(store).unwrap(),
            Names::load(store, ACCOUNT_ID).unwrap(),
        )
    }
}

#[test]
fn goals_of_a_work_item() {
    let mut s = setup();
    assert_eq!(s.goals(1), ["Happy crew", "A \"quiet\" boat\\ferry"]);
    assert_eq!(s.goals(3), ["?"]);
    let project = Goal::read(&s.value(1, PROJECT)).unwrap();
    assert_eq!((&*project.name, &*project.key), ("New harbour", "ABC-7"));
    assert_eq!(project.status.as_deref(), Some("on_track"));
    assert_eq!(project.target, NaiveDate::from_ymd_opt(2027, 3, 31));
    assert_eq!(project.owner.unwrap().name, "Kim");
    // Once a day, also for the one that is gone.
    s.syncer.round().unwrap();
    s.syncer.fetch_homes(Utc::now()).unwrap();
    assert_eq!(s.asked(), 0);
    let mut renamed = goal("goal", 1, "Happier crew");
    renamed["status"] = json!({"value": "at_risk"});
    s.fake.set_homes(vec![renamed]);
    while s.events.try_recv().is_ok() {}
    s.syncer
        .fetch_homes(Utc::now() + chrono::TimeDelta::hours(25))
        .unwrap();
    // One question for the goals, and one for the projects.
    assert_eq!(s.asked(), 2);
    assert_eq!(s.goals(1)[0], "Happier crew");
    assert_eq!(s.value(1, GOALS)[0]["status"], "at_risk");
    let events: Vec<_> = std::iter::from_fn(|| s.events.try_recv().ok()).collect();
    assert!(events.contains(&SyncEvent::ReferencesChanged));
    let keys = vec!["AB-1".to_string()];
    assert!(events.contains(&SyncEvent::WorkItemsChanged { keys }));
}

#[test]
fn new_goal_on_a_work_item_gets_its_name_at_once() {
    let mut s = setup();
    let mut changed = item(2, chrono::Duration::zero());
    changed["fields"][GOALS] = json!([{"id": home_id("goal", 3)}]);
    s.fake.put_item(changed);
    s.syncer.round().unwrap();
    assert_eq!(s.goals(2), ["More boats"]);
}

#[test]
fn link_and_unlink() {
    let mut s = setup();
    s.change(1, &[3], &[1]);
    assert_eq!(s.goals(1), ["A \"quiet\" boat\\ferry", "More boats"]);
    s.fake.forget_requests();
    s.send_after(0);
    let writes = s.fake.writes();
    let [(path, body)] = &writes[..] else {
        panic!("{}", writes.len());
    };
    assert_eq!(path, "POST /gateway/api/graphql");
    let query = body["query"].as_str().unwrap();
    // `goals_linkWorkItem` is refused on a site where Jira itself links goals.
    assert!(query.contains("createRelationships") && query.contains("deleteRelationships"));
    let link = |goal| {
        json!({"relationships": [
        {"from": "ari:cloud:jira:cloud:issue/1", "to": home_id("goal", goal)}]})
    };
    assert_eq!(
        body["variables"],
        json!({"add": link(3), "remove": link(1)})
    );
    assert!(s.states().is_empty());
    assert_eq!(s.goals(1), ["A \"quiet\" boat\\ferry", "More boats"]);

    // Someone else did the same already.
    s.change(1, &[1], &[]);
    let ids = [1, 2, 3].map(|it| json!({"id": home_id("goal", it)}));
    let mut there = s.fake.get_item(1);
    there["fields"][GOALS] = json!(ids);
    s.fake.put_item(there);
    let before = s.fake.writes().len();
    s.send_after(0);
    assert_eq!(s.fake.writes().len(), before);
    assert_eq!(s.goals(1).len(), 3);
}

#[test]
fn lost_connection_looks_at_the_field_first() {
    let mut s = setup();
    s.change(2, &[3], &[]);
    s.fake.trouble(crate::fake_jira::Trouble::LoseAfter);
    s.send_after(0);
    assert_eq!(s.states(), [EditState::Waiting]);
    let before = s.fake.writes().len();
    s.send_after(60);
    assert_eq!(s.fake.writes().len(), before);
    assert!(s.states().is_empty());
    assert_eq!(s.goals(2), ["More boats"]);
}

#[test]
fn jira_hears_of_it_later() {
    let mut s = setup();
    s.fake.links_come_late(true);
    s.change(2, &[3], &[]);
    s.send_after(0);
    // It never looks undone in between, and goes out once.
    assert_eq!(s.states(), [EditState::Sent]);
    assert_eq!(s.goals(2), ["More boats"]);
    s.fake.links_come_late(false);
    s.send_after(60);
    assert!(s.states().is_empty());
    assert_eq!(s.goals(2), ["More boats"]);
    assert_eq!(s.fake.writes().len(), 1);

    // Jira wins when it goes on saying something else.
    s.fake.links_come_late(true);
    s.change(2, &[1], &[]);
    for minutes in 0..6 {
        s.send_after(minutes * 400);
    }
    assert!(s.states().is_empty());
    assert_eq!(s.goals(2), ["More boats"]);
}

#[test]
fn unlink_right_after_linking() {
    let mut s = setup();
    s.fake.links_come_late(true);
    s.change(2, &[3], &[]);
    s.send_after(0);
    s.change(2, &[], &[3]);
    s.send_after(1);
    // Jira doesn't show the goal yet, so the second one has to wait.
    assert_eq!(s.states(), [EditState::Sent, EditState::Waiting]);
    assert!(s.goals(2).is_empty());
    s.fake.links_come_late(false);
    s.send_after(60);
    s.send_after(120);
    assert!(s.states().is_empty());
    assert!(s.goals(2).is_empty());
    assert!(s.fake.get_item(2)["fields"][GOALS].is_null());
}

#[test]
fn partly_refused() {
    let mut s = setup();
    s.fake.refuse_links(Some((400, "PERMISSION_DENIED")));
    s.change(1, &[3], &[1]);
    s.send_after(0);
    assert!(matches!(&s.states()[..], [EditState::Refused { .. }]));
    // The new one is there. The old one couldn't go.
    let all = ["Happy crew", "A \"quiet\" boat\\ferry", "More boats"];
    let item = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
    assert_eq!(item.fields[GOALS].as_array().unwrap().len(), all.len());
    assert_eq!(s.goals(1), all);

    // Jira itself shows the new one later. Unlinking it before that isn't taken for done.
    let mut item = s.fake.get_item(1);
    item["fields"][GOALS] = json!([1, 2].map(|it| json!({"id": home_id("goal", it)})));
    s.fake.put_item(item);
    s.fake.refuse_links(None);
    s.fake.forget_requests();
    s.change(1, &[], &[3]);
    s.send_after(0);
    let sent = s.fake.writes();
    assert!(sent.iter().any(|it| it.0.contains("graphql")
        && it.1["variables"].to_string().contains(&home_id("goal", 3))));
}

#[test]
fn names_come_after_trouble() {
    let mut s = setup();
    let mut item = s.fake.get_item(2);
    item["fields"][GOALS] = json!([{"id": home_id("goal", 3)}]);
    item["fields"]["updated"] = json!("2099-01-01T00:00:00.000+0000");
    s.fake.put_item(item);
    let error = json!({"message": "Down", "extensions": {"statusCode": 503}});
    s.fake
        .answer_homes_with(Some(json!({"errors": [error], "data": null})));
    s.syncer.round().unwrap();
    assert_eq!(s.goals(2), ["?"]);
    s.fake.answer_homes_with(None);
    s.fake.forget_requests();
    s.syncer.round().unwrap();
    assert_eq!(s.asked(), 0);
    s.syncer.homes_not_before = [std::time::Instant::now(); 2];
    s.syncer.round().unwrap();
    assert_eq!(s.goals(2), ["More boats"]);
}

#[test]
fn trouble_inside_an_answer() {
    let of = |status: u16| {
        trouble(&json!({"message": "x",
        "extensions": {"statusCode": status}}))
    };
    // The token itself is fine, or there was no answer like this.
    assert!(of(401) == ApiError::NotAllowed);
    assert!(matches!(of(429), ApiError::SlowDown { .. }));
}

#[test]
fn refused_link() {
    for (kind, start) in [
        ("PERMISSION_DENIED", "You can't link goals"),
        ("INVALID_USER_PERMISSIONS", "This goal is gone"),
        ("SOMETHING_ELSE", "It failed"),
    ] {
        let mut s = setup();
        s.fake.refuse_links(Some((400, kind)));
        s.change(2, &[3], &[]);
        s.send_after(0);
        let states = s.states();
        let [EditState::Refused { reason }] = &states[..] else {
            panic!("{kind}");
        };
        assert!(reason.starts_with(start), "{reason}");
        assert!(s.goals(2).is_empty());
    }
    // Atlassian has trouble itself, so it goes out again.
    let mut s = setup();
    s.fake.refuse_links(Some((503, "DOWN")));
    s.change(2, &[3], &[]);
    s.send_after(0);
    assert_eq!(s.states(), [EditState::Waiting]);
    s.fake.refuse_links(None);
    s.send_after(60);
    assert!(s.states().is_empty());
}

#[test]
fn dead_token_on_graphql() {
    let s = setup();
    s.fake.set_token_valid(false);
    let client = s.fake.client();
    for kind in HomeKind::ALL {
        assert_eq!(client.goals(kind, "boat"), Err(ApiError::SignIn));
        assert_eq!(
            client.goals_by_id(kind, &["x".into()]),
            Err(ApiError::SignIn)
        );
    }
    assert!(client.goal_types().is_err_and(|it| it == ApiError::SignIn));
}

#[test]
fn retry_after_as_a_time() {
    let s = setup();
    let client = s.fake.client();
    let at = Utc::now() + chrono::TimeDelta::minutes(5);
    // Atlassian's own example leaves the seconds out.
    for format in ["%Y-%m-%dT%H:%M:%SZ", "%Y-%m-%dT%H:%MZ"] {
        client.forget_wait();
        let text = at.format(format).to_string();
        s.fake.fail_next(429, &[("Retry-After", &text)]);
        let Err(ApiError::SlowDown { wait }) = client.goals(HomeKind::Goal, "") else {
            panic!("{text}");
        };
        let minutes = Duration::from_secs(230)..Duration::from_secs(301);
        assert!(minutes.contains(&wait), "{wait:?}");
    }
}

#[test]
fn site_without_goals() {
    let mut s = setup();
    let message = "Exception while fetching data: Could not find activation id record";
    let error = json!({"message": message, "extensions": {"statusCode": 500}});
    s.fake
        .answer_homes_with(Some(json!({"errors": [error], "data": null})));
    let Err(ApiError::Refused { messages, .. }) = s.fake.client().goals(HomeKind::Goal, "") else {
        panic!("not refused");
    };
    assert_eq!(messages, ["Your site doesn't use Goals yet"]);
    let projects = s.fake.client().goals(HomeKind::Project, "");
    let own = HomeKind::Project.not_used();
    assert!(matches!(projects, Err(ApiError::Refused { messages, .. }) if messages == [own]));
    // Sync goes on, and leaves it alone for a while.
    s.fake.forget_requests();
    s.syncer.homes_unnamed.insert(home_id("goal", 5));
    s.syncer.round().unwrap();
    s.syncer.round().unwrap();
    assert_eq!(s.asked(), 1);
    // A new project doesn't wait for the goals.
    s.fake.answer_homes_with(None);
    s.syncer.homes_unnamed.insert(home_id("project", 8));
    s.syncer.round().unwrap();
    assert_eq!(s.asked(), 2);
    let projects = s
        .syncer
        .store
        .references(RefKind::AtlassianProject)
        .unwrap();
    assert!(projects.iter().any(|it| it.name == "Night boats"));
}

#[test]
fn search_text_is_quoted() {
    let s = setup();
    let find = |text: &str| -> Vec<String> {
        let found = s.fake.client().goals(HomeKind::Goal, text).unwrap();
        found.into_iter().map(|it| it.name).collect()
    };
    assert_eq!(find("a \"quiet\" boat\\"), ["A \"quiet\" boat\\ferry"]);
    assert_eq!(find("\" OR name LIKE \""), Vec::<String>::new());
    assert_eq!(find(" ").len(), 3);
}

#[test]
fn paste_a_link() {
    let s = setup();
    let find = |kind, text: &str| -> Vec<String> {
        let found = s.fake.client().goals(kind, text).unwrap();
        found.into_iter().map(|it| it.name).collect()
    };
    let goal = "https://home.example.com/o/1/s/2/goal/ABC-3";
    assert_eq!(find(HomeKind::Goal, goal), ["More boats"]);
    let more = format!(" {goal}/updates?tab=1#x ");
    assert_eq!(find(HomeKind::Goal, &more), ["More boats"]);
    assert_eq!(find(HomeKind::Goal, "ABC-1"), ["Happy crew"]);
    assert!(find(HomeKind::Project, goal).is_empty());
    assert_eq!(find(HomeKind::Project, "ABC-8"), ["Night boats"]);
    assert!(find(HomeKind::Goal, "ABC-77").is_empty());
}

#[test]
fn create_goal() {
    let mut s = setup();
    let client = s.fake.client();
    let types = client.goal_types().unwrap();
    let names: Vec<&str> = types.iter().map(|it| &*it.name).collect();
    // A key result needs a goal above it.
    assert_eq!(names, ["Objective", "Dream"]);
    let made = client.create_goal(" Say \"hi\" ", &types[0].id).unwrap();
    assert_eq!(made.name, "Say \"hi\"");
    s.syncer.keep_homes(HomeKind::Goal, &[made]).unwrap();
    s.change(2, &[900], &[]);
    s.send_after(0);
    assert_eq!(s.goals(2), ["Say \"hi\""]);
}

#[test]
fn create_project() {
    let s = setup();
    let client = s.fake.client();
    let made = client.create_project(" New ferry ").unwrap();
    assert_eq!(made.name, "New ferry");
    assert_eq!(HomeKind::of(&made.id), Some(HomeKind::Project));
    // As someone without access to Atlassian Projects gets it, with a 200.
    let error = json!({"message": "Access Denied", "extensions": {"statusCode": 403}});
    let answer = json!({"made": {"success": false, "errors": [error], "home": null}});
    s.fake.answer_homes_with(Some(json!({ "data": answer })));
    let refused = client.create_project("Another").unwrap_err();
    assert!(
        matches!(refused, ApiError::Refused { status: 403, .. }),
        "{refused:?}"
    );
}

#[test]
fn goals_everywhere() {
    let s = setup();
    let (index, names) = s.known();
    // The filter has the names, and its query has the ids, because Jira finds nothing by name.
    let found = options(GOALS, index.iter(), None, &names, &index);
    let found: Vec<_> = found
        .into_iter()
        .map(|it| (it.choice.map(|it| it.name), it.count))
        .collect();
    let name = |name: &str| Some(name.to_string());
    assert_eq!(
        found,
        [
            (name("A \"quiet\" boat\\ferry"), 1),
            (name("Happy crew"), 1),
            (name("Unknown goal"), 1),
            (None, 1),
        ]
    );
    let count = |jql: &str| {
        let bound = parse(jql).unwrap().bind(&names, &index, Utc::now()).ok()?;
        Some(index.iter().filter(|it| bound.matches(it)).count())
    };
    let first = home_id("goal", 1);
    assert_eq!(count(&format!("Goals = \"{first}\"")), Some(1));
    assert_eq!(count(&format!("Goals != \"{first}\"")), Some(1));
    assert_eq!(count("Goals is EMPTY"), Some(1));
    let project = home_id("project", 7);
    assert_eq!(
        count(&format!("\"Project[AtlassianProject]\" = \"{project}\"")),
        Some(1)
    );
    // Only Jira can say what it does with a name.
    assert_eq!(count("Goals = \"Happy crew\""), None);

    let view = RowsView {
        group: Some(GOALS.into()),
        ..RowsView::default()
    };
    let rows = rows(&[1, 2, 3], None, &view, false, &index, &names);
    let groups: Vec<String> = rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Group { name, .. } => Some(name.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups,
        [
            "A \"quiet\" boat\\ferry",
            "Happy crew",
            "Unknown goal",
            "None"
        ]
    );
}

#[test]
fn atlassian_project() {
    let mut s = setup();
    let night = s.fake.client().goals(HomeKind::Project, "night").unwrap();
    let mut set = |to: Value| {
        let from = s.value(1, PROJECT);
        let change = Change::Field {
            field: PROJECT.into(),
            name: "Atlassian project".into(),
            from,
            to,
        };
        s.syncer.store.add_edit(1, change, Utc::now()).unwrap();
        let shown = s.value(1, PROJECT)["name"].clone();
        s.send_after(0);
        assert!(s.states().is_empty());
        let sent = s.fake.writes().pop().unwrap().1;
        (shown, sent["fields"][PROJECT].clone())
    };
    // Jira takes the id alone.
    let id = json!(home_id("project", 8));
    assert_eq!(set(night[0].json()), (json!("Night boats"), id));
    assert_eq!(set(Value::Null), (Value::Null, Value::Null));
    assert!(s.value(1, PROJECT).is_null());
}

#[test]
fn kinds_of_the_fields() {
    let kind = |custom: &str, kind: &str| {
        let schema = json!({"type": kind, "items": "Doelen",
            "custom": format!("com.atlassian.jira.plugin.system.customfieldtypes:{custom}")});
        let field =
            json!({"name": "x", "operations": ["set"], "allowedValues": [], "schema": schema});
        FormField::of("customfield_1", &field).kind
    };
    assert!(kind("goals", "array") == FieldKind::Goals);
    assert!(kind("atlas-project", "atlas-project") == FieldKind::AtlassianProject);
}

#[test]
fn questions_leave_the_names() {
    let mut s = setup();
    let ask = crate::ask::Ask::new(s.fake.client(), &s.syncer.account)
        .leaving(s.syncer.forms.learned.clone(), None);
    let found = ask.goals(HomeKind::Goal, "more").unwrap();
    assert_eq!(found[0].name, "More boats");
    s.syncer.keep_learned().unwrap();
    let known = s.syncer.store.references(RefKind::Goal).unwrap();
    assert!(known.iter().any(|it| it.name == "More boats"));
}

#[test]
fn goals_follow_a_new_work_item() {
    let mut s = setup();
    let found = s.fake.client().goals(HomeKind::Goal, "more").unwrap();
    let id = new_id();
    let new = NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB", "projectTypeKey": "software"}),
        work_type: json!({"id": "10", "name": "Story"}),
        fields: json!({"summary": "New", GOALS: [found[0].json()]})
            .as_object()
            .unwrap()
            .clone(),
        status: crate::edits::StatusRef {
            id: "1".into(),
            name: "To do".into(),
            json: json!({"id": "1", "name": "To do"}),
        },
        chosen: false,
    };
    let edit = Change::Create(new);
    s.syncer.store.add_edit(id, edit, Utc::now()).unwrap();
    // Changed before Jira has it, people see it at once.
    s.change(id, &[1], &[]);
    let shown = s.syncer.store.new_item(id).unwrap().unwrap();
    assert_eq!(shown.fields[GOALS].as_array().unwrap().len(), 2);
    s.fake.forget_requests();
    s.send_after(0);
    let writes = s.fake.writes();
    let made = writes.iter().find(|it| it.0 == "POST /rest/api/3/issue");
    // Jira would take them without a word, and not have them.
    assert!(made.unwrap().1["fields"][GOALS].is_null());
    let links = writes.iter().filter(|it| it.0.contains("graphql"));
    assert_eq!(links.count(), 1);
    assert!(s.states().is_empty());
}
