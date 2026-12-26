use super::super::waiting::Tried;
use super::*;
use crate::{
    dashboards::{KINDS, Setup as GadgetSetup, SetupFrom, SetupState, stored_setup},
    jql::Names,
    reports::Source,
};

fn address(id: &str) -> String {
    let kind = KINDS.iter().find(|kind| kind.id == id).unwrap();
    let plugin = kind.plugin;
    format!("rest/gadgets/1.0/g/{plugin}:{id}/gadgets/some-gadget.xml")
}

fn gadget(id: u64, kind: &str, row: u64, column: u64) -> Value {
    json!({"id": id, "uri": address(kind), "color": "blue", "title": "Een titel",
        "position": {"row": row, "column": column}})
}

const PIE: &str = "pie-chart-gadget";
const LINKS: &str = "quicklinks-gadget";

fn dashboard(id: u64, name: &str) -> Value {
    json!({"id": id.to_string(), "name": name, "description": "Words", "isFavourite": id == 51,
        "isWritable": true, "self": format!("https://x/rest/api/3/dashboard/{id}"),
        "view": format!("/jira/dashboards/{id}"), "owner": {"accountId": ACCOUNT_ID},
        "sharePermissions": [], "editPermissions": []})
}

/// With dashboard 51, which has gadgets 61 to 64 and was opened, and 52.
fn with_dashboards() -> Setup {
    let mut s = setup();
    let all = vec![dashboard(51, "Team"), dashboard(52, "Other")];
    s.fake.set_references(RefKind::Dashboard, all);
    let fields = ["labels", "status"].map(|id| json!({"id": id, "name": id, "clauseNames": [id]}));
    s.fake.set_references(RefKind::Field, fields.into());
    let mut kinds: Vec<Value> = [PIE, LINKS].map(|id| json!({"uri": address(id)})).into();
    kinds.push(json!({"title": "Van iemand", "uri": "rest/gadgets/1.0/g/com.x.y:z/a.xml"}));
    let bubble = "com.atlassian.jira.gadgets:bubble-chart-dashboard-item";
    kinds.push(json!({"title": "Bellen", "moduleKey": bubble}));
    s.fake.set_gadget_kinds(kinds);
    let gadgets = vec![
        gadget(61, PIE, 0, 0),
        gadget(62, PIE, 1, 0),
        gadget(63, PIE, 0, 1),
        gadget(64, LINKS, 1, 1),
    ];
    s.fake.set_gadgets("51", gadgets);
    s.fake.set_gadget_property(61, "config", config());
    s.syncer.refresh_references().unwrap();
    s.syncer.refresh_dashboard("51").unwrap();
    s.news();
    s.fake.forget_requests();
    s
}

fn config() -> Value {
    json!({"projectOrFilterId": "filter-41", "statType": "labels"})
}

impl Setup {
    /// Which dashboards the screen heard about, with `list` for the list.
    fn news(&self) -> Vec<String> {
        let mut all = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            match event {
                SyncEvent::DashboardChanged { id } => all.push(id.unwrap_or("list".into())),
                SyncEvent::ReferencesChanged => all.push("references".into()),
                _ => {}
            }
        }
        all
    }

    fn form(&self, id: &str) -> DashboardForm {
        DashboardForm::of(&self.json(RefKind::Dashboard, id))
    }

    fn gadgets(&self) -> Vec<crate::dashboards::Gadget> {
        let names = Names::load(&self.app, ACCOUNT_ID).unwrap();
        self.app.gadgets("51", &names).unwrap().unwrap()
    }

    /// Such as `61@0,0`, in the order of the screen.
    fn places(&self) -> String {
        let each = self.gadgets().into_iter();
        let each = each.map(|it| format!("{}@{},{}", it.id, it.row, it.column));
        each.collect::<Vec<_>>().join(" ")
    }

    fn asked(&self) -> Vec<String> {
        let all = self.fake.requests();
        self.fake.forget_requests();
        let mut all: Vec<_> = all
            .into_iter()
            .filter(|it| it.contains("dashboard"))
            .collect();
        all.sort();
        all
    }

    /// Stores a change as the screen does.
    fn wait(&mut self, change: &SiteChange, copy: Option<Copied>) -> Waiting {
        let added = self.app.add_waiting("Words", change, copy.as_ref(), now());
        let id = added.unwrap();
        let mut all = self.app.waiting().unwrap().into_iter();
        all.find(|it| it.id == id).unwrap()
    }

    /// Someone else drops this gadget in Jira.
    fn someone_removes(&self, id: u64) {
        let mut all = self.fake.gadgets("51");
        all.retain(|it| it["id"] != id);
        self.fake.set_gadgets("51", all);
    }
}

fn form(name: &str) -> DashboardForm {
    DashboardForm {
        name: name.into(),
        description: String::new(),
        viewers: vec![Share::Everyone],
        editors: vec![Share::Person { id: "kim".into() }],
    }
}

fn add(kind: &str, at: (u16, u16)) -> SiteChange {
    SiteChange::AddGadget {
        dashboard: "51".into(),
        kind: kind.into(),
        at,
    }
}

fn move_to(gadget: u64, to: (u16, u16)) -> SiteChange {
    SiteChange::MoveGadget {
        dashboard: "51".into(),
        gadget,
        to,
    }
}

fn edit(s: &Setup, change: impl FnOnce(&mut DashboardForm)) -> SiteChange {
    let from = s.form("51");
    let mut to = from.clone();
    change(&mut to);
    SiteChange::EditDashboard {
        id: "51".into(),
        from,
        to,
    }
}

#[test]
fn sends_each_change() {
    let s = with_dashboards();
    let person = json!([{"type": "user", "user": {"accountId": "kim"}}]);
    let everyone = json!([{"type": "authenticated"}]);
    let made = json!({"name": "New", "sharePermissions": everyone, "editPermissions": person});
    let id = s
        .change(SiteChange::CreateDashboard(form("New")))
        .unwrap()
        .unwrap();
    assert_eq!(
        s.sent(),
        [("POST /rest/api/3/dashboard".into(), made.clone())]
    );
    assert_eq!(s.form(&id).viewers.len(), 1);
    // As in Jira.
    assert_eq!(s.app.starred_dashboards().unwrap(), ["51", &id]);
    assert_eq!(s.news(), ["list"]);
    // It opens without another question.
    let gadgets = s.app.raw_gadgets(&id).unwrap();
    assert!(gadgets.is_some_and(|it| it.is_empty()));

    let copy = SiteChange::CopyDashboard {
        id: "51".into(),
        to: form("Copy"),
    };
    let ours = json!({"version": 1, "setup": {}, "jira": ""});
    s.fake.set_gadget_property(61, "jirst.setup", ours.clone());
    let copied = s.change(copy).unwrap().unwrap();
    let mut body = made;
    body["name"] = json!("Copy");
    let gadgets = s.fake.gadgets(&copied);
    assert_eq!(gadgets.len(), 4);
    // Jira leaves ours out.
    let first = gadgets[0]["id"].as_u64().unwrap();
    let path = format!("PUT /rest/api/3/dashboard/{copied}/items/{first}/properties/jirst.setup");
    assert_eq!(
        s.sent(),
        [
            ("POST /rest/api/3/dashboard/51/copy".into(), body),
            (path, ours.clone())
        ]
    );
    assert_eq!(s.fake.gadget_property(first, "jirst.setup"), Some(ours));

    s.change(edit(&s, |it| it.name = " Crew ".into())).unwrap();
    let all = json!({"name": "Crew", "description": "Words", "sharePermissions": [],
        "editPermissions": []});
    assert_eq!(s.sent(), [("PUT /rest/api/3/dashboard/51".into(), all)]);
    assert_eq!(s.form("51").name, "Crew");
    s.change(edit(&s, |_| {})).unwrap();
    assert_eq!(s.sent(), []);
    // Someone else changed another field, which stays, and then the same one.
    let change = edit(&s, |it| it.name = "Ours".into());
    s.fake
        .set_in_list(RefKind::Dashboard, 51, "description", json!("Theirs"));
    s.change(change).unwrap();
    assert_eq!(s.sent()[0].1["description"], "Theirs");
    let change = edit(&s, |it| it.name = "Again".into());
    s.fake
        .set_in_list(RefKind::Dashboard, 51, "name", json!("Theirs"));
    assert_eq!(theirs(s.change(change)), json!({"name": "Theirs"}));
    assert_eq!(s.sent(), []);

    s.news();
    let id = s.change(add(PIE, (0, 1))).unwrap().unwrap();
    let body = json!({"uri": address(PIE), "color": "blue", "position": {"row": 0, "column": 1}});
    assert_eq!(
        s.sent(),
        [("POST /rest/api/3/dashboard/51/gadget".into(), body)]
    );
    assert_eq!(s.places(), format!("61@0,0 {id}@0,1 62@1,0 63@1,1 64@2,1"));
    assert_eq!(s.news(), ["list", "51"]);
    let bubble = s
        .change(add("bubble-chart-dashboard-item", (0, 0)))
        .unwrap();
    assert!(s.sent()[0].1["moduleKey"].is_string());
    let remove = |gadget: &str| SiteChange::RemoveGadget {
        dashboard: "51".into(),
        gadget: gadget.parse().unwrap(),
    };
    for id in [bubble.unwrap(), id] {
        s.change(remove(&id)).unwrap();
        let path = format!("DELETE /rest/api/3/dashboard/51/gadget/{id}");
        assert_eq!(s.sent(), [(path, Value::Null)]);
    }
    assert_eq!(s.places(), "61@0,0 63@0,1 62@1,0 64@1,1");

    s.change(move_to(61, (1, 1))).unwrap();
    let put = "PUT /rest/api/3/dashboard/51/gadget/61".to_string();
    let body = json!({"position": {"row": 1, "column": 1}});
    assert_eq!(s.sent(), [(put.clone(), body)]);
    assert_eq!(s.places(), "62@0,0 63@0,1 61@1,1 64@2,1");
    // Moving didn't lose what is stored with it.
    let gadgets = s.gadgets();
    let moved = gadgets.iter().find(|it| it.id == 61).unwrap();
    let from = |it: &crate::dashboards::Gadget| match &it.setup {
        SetupState::Ready { from, .. } => Some(*from),
        SetupState::Asks { .. } => None,
    };
    assert_eq!(from(moved), Some(SetupFrom::Jira));

    let dress = |title: &str| SiteChange::EditGadget {
        dashboard: "51".into(),
        gadget: 61,
        title: title.into(),
        colour: Some(GadgetColour::Purple),
    };
    s.change(dress(" Labels ")).unwrap();
    assert_eq!(
        s.sent(),
        [(put.clone(), json!({"title": "Labels", "color": "purple"}))]
    );
    s.change(dress("")).unwrap();
    assert_eq!(s.sent(), [(put, json!({"color": "purple"}))]);
    let gadgets = s.gadgets();
    let dressed = gadgets.iter().find(|it| it.id == 61).unwrap();
    assert_eq!(dressed.title.as_deref(), Some("Labels"));
    assert!(dressed.colour == GadgetColour::Purple);

    // Not one of this site, so Jira would show an error in it.
    for kind in ["heat-map-gadget", "z", ""] {
        assert!(reason(s.change(add(kind, (0, 0)))).contains("doesn't have"));
    }
    assert_eq!(s.sent(), []);

    let delete = || SiteChange::DeleteDashboard { id: "51".into() };
    s.change(delete()).unwrap();
    assert_eq!(s.sent()[0].0, "DELETE /rest/api/3/dashboard/51");
    assert!(s.here(RefKind::Dashboard, "51").is_none());
    assert!(s.app.raw_gadgets("51").unwrap().is_none());
    // Jira gives 400 for one that is gone.
    s.change(delete()).unwrap();
}

#[test]
fn shares() {
    let s = with_dashboards();
    let set = |shares: Value| {
        s.fake
            .set_in_list(RefKind::Dashboard, 51, "sharePermissions", shares);
        let now = s
            .syncer
            .client
            .one(RefKind::Dashboard, "51")
            .unwrap()
            .unwrap();
        let mut app = s.app.again().unwrap();
        app.save_references(&[now]).unwrap();
    };
    set(json!([{"type": "loggedin"}]));
    assert!(s.form("51").viewers == [Share::Everyone]);
    s.change(edit(&s, |it| it.name = "Crew".into())).unwrap();
    let sent = s.sent().remove(0).1;
    assert_eq!(sent["sharePermissions"], json!([{"type": "authenticated"}]));
    assert!(s.form("51").viewers == [Share::Everyone]);

    // Everything goes to Jira, so what can't be sent back would be lost.
    for hidden in [
        json!({"type": "project-unknown"}),
        json!({"type": "project", "project": {"id": "1"}, "role": {"id": 5}}),
    ] {
        set(json!([{"type": "loggedin"}, hidden]));
        let result = s.change(edit(&s, |it| it.name = "Other".into()));
        assert!(reason(result).contains("in the browser"));
        assert_eq!(s.sent(), []);
    }
    // Everyone and someone more is everyone, also to Jira.
    set(json!([]));
    let more = |it: &mut DashboardForm| {
        it.viewers = vec![Share::Space { id: "1".into() }, Share::Everyone];
    };
    s.change(edit(&s, more)).unwrap();
    let sent = s.sent().remove(0).1;
    assert_eq!(sent["sharePermissions"], json!([{"type": "authenticated"}]));
    // Jira says that it worked, and drops it.
    set(json!([]));
    let result = s.change(edit(&s, |it| it.editors.push(Share::Everyone)));
    assert!(reason(result).contains("everyone"));
    let mut new = form("New");
    new.editors = vec![Share::Everyone];
    assert!(s.change(SiteChange::CreateDashboard(new)).is_err());
    assert_eq!(s.sent(), []);
}

#[test]
fn public_dashboard() {
    let s = with_dashboards();
    let shares = json!([{"id": 1, "type": "global"}]);
    s.fake
        .set_in_list(RefKind::Dashboard, 51, "sharePermissions", shares);
    let change = {
        let from = DashboardForm::of(&s.fake.list(RefKind::Dashboard)[0]);
        assert!(from.viewers == [Share::Public]);
        assert!(from.viewers != [Share::Everyone]);
        let mut to = from.clone();
        to.description = "More".into();
        let id = "51".into();
        SiteChange::EditDashboard { id, from, to }
    };
    s.change(change).unwrap();
    assert_eq!(
        s.sent()[0].1["sharePermissions"],
        json!([{"type": "global"}])
    );
    assert!(s.form("51").viewers == [Share::Public]);
}

#[test]
fn place_that_is_gone() {
    let s = with_dashboards();
    let someone = "Someone changed this dashboard";
    s.someone_removes(64);
    assert!(reason(s.change(add(LINKS, (2, 1)))).contains(someone));
    assert_eq!(s.places(), "61@0,0 63@0,1 62@1,0");
    s.someone_removes(63);
    assert!(reason(s.change(move_to(61, (1, 1)))).contains(someone));
    assert_eq!(s.places(), "61@0,0 62@1,0");
    // The gadget itself is gone.
    s.someone_removes(62);
    assert!(reason(s.change(move_to(62, (0, 0)))).contains(someone));
    assert_eq!(s.places(), "61@0,0");
    // Nobody changed anything, so then it's what Jira says.
    assert!(reason(s.change(move_to(61, (7, 1)))).contains("row does not exist"));
    // Someone else was first.
    s.someone_removes(61);
    let remove = SiteChange::RemoveGadget {
        dashboard: "51".into(),
        gadget: 61,
    };
    s.change(remove).unwrap();
    assert_eq!(s.places(), "");
}

#[test]
fn made_but_no_answer() {
    let mut s = with_dashboards();
    let new = || SiteChange::CreateDashboard(form("New"));
    let count = || s.fake.list(RefKind::Dashboard).len();
    s.fake.trouble(Trouble::LoseAfter);
    s.change(new()).unwrap().unwrap();
    assert_eq!(count(), 3);
    // The connection stays away for a while.
    s.fake.remove_from_list(RefKind::Dashboard, 501);
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    assert!(matches!(s.change(new()), Err(ChangeError::Offline)));
    s.fake.break_reading(false);
    s.sent();
    s.change(new()).unwrap().unwrap();
    assert_eq!((s.sent(), count()), (vec![], 3));

    let count = |s: &Setup| s.fake.gadgets("51").len();
    s.fake.trouble(Trouble::LoseAfter);
    let first = s.change(add(PIE, (0, 0))).unwrap();
    assert_eq!(count(&s), 5);
    let row = s.wait(&add(PIE, (0, 0)), None);
    s.fake.trouble(Trouble::LoseAfter);
    s.fake.before_write(|fake| fake.break_reading(true));
    assert!(matches!(
        s.change(add(PIE, (0, 0))),
        Err(ChangeError::Offline)
    ));
    s.fake.break_reading(false);
    s.sent();
    let second = s.change(add(PIE, (0, 0))).unwrap();
    assert_eq!((s.sent(), count(&s)), (vec![], 6));
    assert!(first.is_some() && second.is_some() && first != second);
    // That one worked, so this is another one.
    s.app.finish_waiting(&row, None).unwrap();
    s.wait(&add(PIE, (0, 0)), None);
    s.change(add(PIE, (0, 0))).unwrap();
    assert_eq!(count(&s), 7);
}

#[test]
fn set_up() {
    let s = with_dashboards();
    let chosen = GadgetSetup {
        source: Some(Source::Space("1".into())),
        field: Some("status".into()),
        ..GadgetSetup::default()
    };
    let mine = |on: bool| {
        let mut app = s.app.again().unwrap();
        app.set_my_setup(61, on.then_some(&chosen)).unwrap();
    };
    let look = || match s.gadgets().remove(0).setup {
        SetupState::Ready { setup, from } => (json!(setup), from),
        SetupState::Asks { .. } => panic!("it asks"),
    };
    assert_eq!(look().1, SetupFrom::Jira);
    mine(true);
    let set_up = |setup: &GadgetSetup| SiteChange::SetUpGadget {
        dashboard: "51".into(),
        gadget: 61,
        setup: setup.clone(),
    };
    s.change(set_up(&chosen)).unwrap();
    let path = "PUT /rest/api/3/dashboard/51/items/61/properties/jirst.setup";
    let body = json!({"version": 1, "setup": chosen, "jira": stored_setup(&chosen, Some(&config()))["jira"]});
    assert_eq!(s.sent(), [(path.into(), body.clone())]);
    assert_eq!(s.fake.gadget_property(61, "jirst.setup"), Some(body));
    assert_eq!(s.fake.gadget_property(61, "config"), Some(config()));
    // The own one is gone, because this is newer.
    assert_eq!(look(), (json!(chosen), SetupFrom::Jirst));
    assert_eq!(s.news(), ["list", "51"]);

    // Someone changes it in the browser later.
    let mut s = s;
    let newer = json!({"projectOrFilterId": "filter-41", "statType": "assignees"});
    s.fake.set_gadget_property(61, "config", newer);
    s.syncer.refresh_dashboard("51").unwrap();
    let from = |s: &Setup| match s.gadgets().remove(0).setup {
        SetupState::Ready { from, .. } => from,
        SetupState::Asks { .. } => panic!("it asks"),
    };
    // This site has no such field, so ours stays.
    assert_eq!(from(&s), SetupFrom::JirstBeforeJira);

    s.sent();
    let long = GadgetSetup {
        text: Some(crate::dashboards::Text::Html("x".repeat(33_000))),
        ..GadgetSetup::default()
    };
    s.fake.forget_requests();
    assert!(reason(s.change(set_up(&long))).contains("too long"));
    assert!(s.fake.requests().is_empty());
}

#[test]
fn list_and_gadgets() {
    let mut s = with_dashboards();
    assert_eq!(s.order(RefKind::Dashboard), ["51", "52"]);
    let open = |s: &Setup, id: Option<&str>| {
        *s.syncer.dashboards.slot.lock().unwrap() = Some(id.map(String::from));
    };
    let property =
        |id: u64, name: &str| format!("GET /rest/api/3/dashboard/51/items/{id}/properties/{name}");
    // Nobody can set quick links up.
    let mut expected = vec!["GET /rest/api/3/dashboard/51/gadget".to_string()];
    for id in 61..=63 {
        expected.extend([property(id, "config"), property(id, "jirst.setup")]);
    }
    s.syncer.visit_dashboard().unwrap();
    assert!(s.asked().is_empty());
    open(&s, Some("51"));
    s.syncer.visit_dashboard().unwrap();
    assert_eq!(s.asked(), expected);
    assert!((2..=4).contains(&s.fake.most_at_once()));
    // Nothing changed, and it isn't time yet.
    assert!(s.news().is_empty());
    s.syncer.visit_dashboard().unwrap();
    assert!(s.asked().is_empty());
    s.syncer
        .dashboards
        .time_goes_by(std::time::Duration::from_secs(5 * 60));
    s.fake
        .set_gadget_property(62, "jirst.setup", json!({"version": 1}));
    s.syncer.visit_dashboard().unwrap();
    assert_eq!(s.asked(), expected);
    assert_eq!(s.news(), ["51"]);
    // The same one again is a new try.
    open(&s, Some("51"));
    s.syncer.visit_dashboard().unwrap();
    assert_eq!(s.asked(), expected);
    open(&s, None);
    s.syncer
        .dashboards
        .time_goes_by(std::time::Duration::from_secs(5 * 60));
    s.syncer.visit_dashboard().unwrap();
    assert!(s.asked().is_empty());

    // A list from before a change here doesn't take its place.
    let ask = s.ask.clone();
    s.fake.after_references(RefKind::Dashboard, move |_| {
        ask.change(&SiteChange::DeleteDashboard { id: "52".into() })
            .unwrap();
    });
    s.syncer.refresh_references().unwrap();
    assert_eq!(s.order(RefKind::Dashboard), ["51"]);
}

#[test]
fn opens_offline() {
    let mut s = with_dashboards();
    s.fake.break_reading(true);
    assert_eq!(s.gadgets().len(), 4);
    let names = Names::load(&s.app, ACCOUNT_ID).unwrap();
    assert!(s.app.gadgets("52", &names).unwrap().is_none());
    *s.syncer.dashboards.slot.lock().unwrap() = Some(Some("52".into()));
    s.syncer.visit_dashboard().unwrap();
    assert!(s.app.gadgets("52", &names).unwrap().is_none());
    // It comes soon after the connection is back.
    s.fake.break_reading(false);
    s.syncer
        .dashboards
        .time_goes_by(std::time::Duration::from_secs(5));
    s.syncer.visit_dashboard().unwrap();
    assert!(s.app.gadgets("52", &names).unwrap().unwrap().is_empty());
}

#[test]
fn gone_or_not_shared() {
    let mut s = with_dashboards();
    s.fake.answer_as_anonymous(true);
    let failed = s.syncer.refresh_dashboard("51");
    assert!(matches!(
        failed,
        Err(crate::sync::SyncError::Api(ApiError::SignIn))
    ));
    assert!(s.here(RefKind::Dashboard, "51").is_some());
    s.fake.answer_as_anonymous(false);
    s.fake.remove_from_list(RefKind::Dashboard, 51);
    s.syncer.refresh_dashboard("51").unwrap();
    assert!(s.here(RefKind::Dashboard, "51").is_none());
    assert_eq!(s.news(), ["list", "51"]);
}

#[test]
fn boards_of_gadgets_stay_fresh() {
    let mut s = with_dashboards();
    let burndown = gadget(65, "greenhopper-gadget-sprint-burndown", 2, 0);
    s.fake.set_gadgets("51", vec![burndown]);
    let config = json!({"rapidViewId": "3", "sprintId": "auto"});
    s.fake.set_gadget_property(65, "config", config);
    *s.syncer.dashboards.slot.lock().unwrap() = Some(Some("51".into()));
    s.syncer.visit_dashboard().unwrap();
    let asked = s.fake.requests();
    assert!(
        asked.iter().any(|it| it.contains("/board/3/configuration")),
        "{asked:?}"
    );
}

#[test]
fn one_gadget_that_fails() {
    let mut s = with_dashboards();
    let state = |s: &Setup, id: u64| {
        let gadgets = s.gadgets();
        let gadget = gadgets.into_iter().find(|it| it.id == id).unwrap();
        matches!(gadget.setup, SetupState::Ready { .. })
    };
    // One that was here keeps its setup, and a new one doesn't pretend that it has none.
    let mine = "assigned-to-me-gadget";
    let mut gadgets = s.fake.gadgets("51");
    gadgets.extend([gadget(65, mine, 2, 0), gadget(66, mine, 3, 0)]);
    s.fake.set_gadgets("51", gadgets);
    for (part, there) in [
        ("items/61/properties/config", 66),
        ("items/65/properties/config", 66),
    ] {
        s.fake.break_path(Some((part, 500)));
        assert!(s.syncer.refresh_dashboard("51").is_err());
        assert!(state(&s, 61) && state(&s, there), "{part}");
    }
    s.app.db.execute("DELETE FROM dashboard", []).unwrap();
    assert!(s.syncer.refresh_dashboard("51").is_err());
    assert!(state(&s, 61) && state(&s, 66) && !state(&s, 65));
    s.fake.break_path(None);
    s.syncer.refresh_dashboard("51").unwrap();
    assert!(state(&s, 65));
}

#[test]
fn slow_down_lets_the_rest_go_first() {
    let mut s = with_dashboards();
    *s.syncer.dashboards.slot.lock().unwrap() = Some(Some("51".into()));
    // The list of gadgets comes in, and then Jira wants us to wait.
    s.fake.break_path(Some(("items/63/", 429)));
    assert!(s.syncer.visit_dashboard().is_err());
    s.syncer.client.forget_wait();
    s.fake.break_path(None);
    s.asked();
    // It waits until the rest of the round is done.
    s.syncer.dashboards.start_round();
    s.syncer.visit_dashboard().unwrap();
    assert!(s.asked().is_empty());
    s.syncer.dashboards.last = false;
    s.syncer.visit_dashboard().unwrap();
    let asked = s.asked();
    // What came in before doesn't come again.
    assert!(asked.iter().any(|it| it.contains("items/63/")), "{asked:?}");
    assert!(
        !asked.iter().any(|it| it.contains("items/61/")),
        "{asked:?}"
    );
    s.syncer.dashboards.start_round();
    assert!(!s.syncer.dashboards.last);
}

#[test]
fn another_board_comes_at_once() {
    let mut s = with_dashboards();
    *s.syncer.dashboards.slot.lock().unwrap() = Some(Some("51".into()));
    s.syncer.visit_dashboard().unwrap();
    let asks_board = |s: &Setup| {
        let asked = s.fake.requests();
        s.fake.forget_requests();
        asked.iter().any(|it| it.contains("/board/3/configuration"))
    };
    assert!(!asks_board(&s));
    let set_up = SiteChange::SetUpGadget {
        dashboard: "51".into(),
        gadget: 61,
        setup: GadgetSetup {
            source: Some(Source::Board("3".into())),
            field: Some("status".into()),
            ..GadgetSetup::default()
        },
    };
    s.change(set_up).unwrap();
    assert!(s.commands.try_iter().any(|it| it == Command::Now));
    s.syncer.visit_dashboard().unwrap();
    assert!(asks_board(&s));
    s.syncer.visit_dashboard().unwrap();
    assert!(!asks_board(&s));
}

#[test]
fn a_new_setup_during_a_slow_down_stays() {
    let mut s = with_dashboards();
    *s.syncer.dashboards.slot.lock().unwrap() = Some(Some("51".into()));
    s.fake.break_path(Some(("items/63/", 429)));
    assert!(s.syncer.visit_dashboard().is_err());
    s.syncer.client.forget_wait();
    s.fake.break_path(None);
    let setup = GadgetSetup {
        source: Some(Source::Space("1".into())),
        field: Some("status".into()),
        ..GadgetSetup::default()
    };
    let set_up = SiteChange::SetUpGadget {
        dashboard: "51".into(),
        gadget: 61,
        setup: setup.clone(),
    };
    s.change(set_up).unwrap();
    s.syncer.visit_dashboard().unwrap();
    let there = s.gadgets().remove(0).setup;
    assert!(
        matches!(there, SetupState::Ready { setup: it, from: SetupFrom::Jirst } if it == setup)
    );
}

#[test]
fn a_new_gadget_doesnt_pretend() {
    let s = with_dashboards();
    let mine = "assigned-to-me-gadget";
    s.fake.set_gadget_kinds(vec![json!({"uri": address(mine)})]);
    let mut all = s.fake.gadgets("51");
    all.push(gadget(65, mine, 2, 0));
    s.fake.set_gadgets("51", all);
    let made = s.change(add(mine, (0, 0))).unwrap().unwrap();
    let is_ready = |id: u64| {
        let gadgets = s.gadgets();
        let gadget = gadgets.iter().find(|it| it.id == id).unwrap();
        matches!(gadget.setup, SetupState::Ready { .. })
    };
    // Nobody knows yet what a colleague chose for theirs.
    assert!(is_ready(made.parse().unwrap()) && !is_ready(65));
}

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp_millis(1_766_000_000_000).unwrap()
}

/// What someone sees at once isn't lost when Jirst stops.
#[test]
fn changes_that_wait_are_stored() {
    let mut s = with_dashboards();
    let copy = Copied {
        setup: Some(GadgetSetup::default()),
        title: "Pie".into(),
        colour: GadgetColour::Red,
    };
    let first = s.wait(&add(PIE, (0, 0)), Some(copy));
    let second = s.wait(&move_to(61, (1, 0)), None);
    let waiting = s.app.again().unwrap().waiting().unwrap();
    assert!(waiting == [first.clone(), second.clone()]);

    // One of a newer Jirst doesn't keep the others from Jira.
    let newer = s.wait(&move_to(62, (0, 0)), None);
    let sql = r#"UPDATE waiting_change SET copy = '{"new": 1}' WHERE id = ?1"#;
    s.app.db.execute(sql, [newer.id]).unwrap();
    assert!(s.app.waiting().unwrap() == waiting);
    assert_eq!(first.dashboard, "51");

    // The copy comes after what waited already.
    s.app.finish_waiting(&first, Some(70)).unwrap();
    let left = s.app.waiting().unwrap();
    assert!(left[0] == second);
    let is_copy = |change: &SiteChange, nth: usize| match (change, nth) {
        (SiteChange::SetUpGadget { gadget: 70, .. }, 1) => true,
        (
            SiteChange::EditGadget {
                gadget: 70,
                title,
                colour: Some(GadgetColour::Red),
                ..
            },
            2,
        ) => title == "Pie",
        _ => false,
    };
    assert_eq!(left.len(), 3);
    assert!(is_copy(&left[1].change, 1) && is_copy(&left[2].change, 2));

    // A refused title says nothing about places, and a refused move does.
    let third = s.wait(&move_to(62, (0, 0)), None);
    s.app.refuse_waiting(&left[2]).unwrap();
    assert_eq!(s.app.waiting().unwrap().len(), 3);
    s.app.refuse_waiting(&second).unwrap();
    let left = s.app.waiting().unwrap();
    assert!(left.len() == 1 && !left.contains(&third));
}

/// Jirst stopped after Jira made the gadget and before it heard that.
#[test]
fn a_new_gadget_after_a_restart() {
    let mut s = with_dashboards();
    let new = add(PIE, (0, 0));
    s.wait(&new, None);
    let mut tried = Tried {
        at: Utc::now(),
        before: s.gadgets().iter().map(|it| it.id).collect(),
    };
    s.app.set_before_adding(&new, Some(&tried)).unwrap();
    // It can still arrive, so it isn't sent again yet.
    let again = s.change(new.clone());
    assert!(matches!(again, Err(ChangeError::Unsure { again_at }) if again_at > Utc::now()));
    // A colleague set this one up, so it isn't ours.
    let mut all = s.fake.gadgets("51");
    all.push(gadget(89, PIE, 4, 0));
    s.fake.set_gadgets("51", all.clone());
    s.fake.set_gadget_property(89, "config", config());
    assert!(s.change(new.clone()).is_err());
    all.push(gadget(90, PIE, 5, 0));
    s.fake.set_gadgets("51", all.clone());
    assert_eq!(s.change(new.clone()).unwrap().as_deref(), Some("90"));
    assert!(s.sent().is_empty());

    // After a while it never came.
    all.pop();
    let mut s = with_dashboards();
    s.fake.set_gadgets("51", all.clone());
    s.fake.set_gadget_property(89, "config", config());
    s.wait(&new, None);
    tried.at -= MAY_STILL_COME;
    s.app.set_before_adding(&new, Some(&tried)).unwrap();
    // Someone can have set ours up, so a second one could be too many.
    assert!(matches!(
        s.change(new.clone()),
        Err(ChangeError::Refused { .. })
    ));
    assert!(s.sent().is_empty());
    all.pop();
    s.fake.set_gadgets("51", all.clone());
    assert!(s.change(new.clone()).is_ok() && s.sent().len() == 1);

    // This one certainly didn't arrive, so a new one of someone else isn't ours.
    let mut s = with_dashboards();
    s.wait(&new, None);
    s.fake.trouble(Trouble::Refuse(429, "Slow down"));
    assert!(s.change(new.clone()).is_err());
    assert!(s.app.before_adding(&new).unwrap().is_none());
}

/// Discarding a later one leaves the moves before it.
#[test]
fn only_later_moves_go_along() {
    let mut s = with_dashboards();
    let rows = [(1, 0), (2, 0), (0, 0)].map(|to| s.wait(&move_to(61, to), None));
    s.app.refuse_waiting(&rows[1]).unwrap();
    assert!(s.app.waiting().unwrap() == [rows[0].clone()]);
}

/// The dialogs don't wait for the others.
#[test]
fn what_a_dialog_did_counts() {
    let mut s = with_dashboards();
    let set_up = |gadget| SiteChange::SetUpGadget {
        dashboard: "51".into(),
        gadget,
        setup: GadgetSetup::default(),
    };
    for change in [set_up(61), set_up(62), move_to(61, (1, 0))] {
        s.wait(&change, None);
    }
    let left = |s: &Setup| s.app.waiting().unwrap().len();
    s.change(set_up(61)).unwrap();
    assert_eq!(left(&s), 2);
    let remove = SiteChange::RemoveGadget {
        dashboard: "51".into(),
        gadget: 61,
    };
    s.change(remove).unwrap();
    assert!(s.app.waiting().unwrap()[0].change == set_up(62) && left(&s) == 1);
}
