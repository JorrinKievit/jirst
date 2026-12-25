//! Plans that come from elsewhere.

use super::*;
use crate::{
    ask::{Ask, Questions},
    fake_jira::{ACCOUNT_ID, FakeJira},
    model::Account,
    site::SiteUrl,
};

fn url() -> SiteUrl {
    SiteUrl::parse("acme.atlassian.net").unwrap()
}

fn read(bytes: &[u8], site: &Site) -> Result<Taken, PlanError> {
    from_file(
        read_file(bytes)?,
        &url(),
        &site.store,
        &site.index,
        &site.names,
    )
}

/// A file with something else in it.
fn with(plan: &Plan, change: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut file: Value = serde_json::from_slice(&to_file(plan, &url())).unwrap();
    change(&mut file);
    file.to_string().into_bytes()
}

#[test]
fn file_and_back() {
    let site = site(vec![
        item(
            1,
            STORY,
            json!({"assignee": {"accountId": "kim", "displayName": "Kim"}}),
        ),
        item(2, STORY, json!({})),
    ]);
    let mut plan = with_steps(vec![
        step(2, due(None, Some("02-01"))),
        step(2, go("1", "2")),
        step(1, labels(&["a"], &[])),
        step(
            1,
            Change::Assignee {
                from: person("kim"),
                to: None,
            },
        ),
    ]);
    plan.teams = vec![PlanTeam {
        id: "plan:x".into(),
        name: "Web".into(),
        people: vec![person("kim").unwrap()],
        style: Style::Weeks,
        source: Some(Source::Board("20".into())),
        weeks: 1,
        capacity: 30.0,
        other: BTreeMap::from([("2027-01-04".into(), 12.5)]),
    }];
    plan.boards = vec![ProgramBoard {
        name: "PI 1".into(),
        start: day("01-04"),
        weeks: 2,
        columns: 5,
        only: None,
        sprints: BTreeMap::from([("plan:x".into(), vec![vec![7]])]),
    }];
    plan.scenarios.push(Scenario::default());
    plan.open = 1;
    let file = to_file(&plan, &url());
    let taken = read(&file, &site).unwrap();
    assert_eq!(taken.left_out, [""; 0]);
    let mut back = taken.plan;
    assert_ne!(back.id, plan.id);
    back.id = plan.id.clone();
    // These have the names of here, and are the same otherwise.
    assert_eq!(back.teams[0].people[0].name, "Kim");
    back.teams[0].people[0].name = "kim".into();
    assert_eq!(show(&back.scenarios[0]), show(&plan.scenarios[0]));
    let first = |plan: &Plan| serde_json::to_value(&plan.scenarios[0].steps[0].change).unwrap();
    assert_eq!(first(&back)["Field"]["to"], first(&plan)["Field"]["to"]);
    back.scenarios[0].steps = plan.scenarios[0].steps.clone();
    assert!(back == plan);

    let other = SiteUrl::parse("other.atlassian.net").unwrap();
    let result = read(&to_file(&plan, &other), &site);
    assert!(matches!(result, Err(PlanError::OtherSite(it)) if it == "other.atlassian.net"));
    let newer = with(&plan, |file| file["version"] = json!(2));
    assert!(matches!(read(&newer, &site), Err(PlanError::Newer)));
    for bytes in [&b"PK\x03\x04"[..], &file[..file.len() / 2], b"{}", b""] {
        assert!(matches!(read(bytes, &site), Err(PlanError::Damaged)));
    }
}

#[test]
fn file_with_a_trick() {
    let site = site(vec![item(1, STORY, json!({})), item(2, STORY, json!({}))]);
    let plan = with_steps(vec![step(1, due(None, Some("02-01")))]);
    let steps = |steps: Value| with(&plan, |file| file["plan"]["scenarios"][0]["steps"] = steps);
    let one = |change: Value| steps(json!([{"item": 1, "change": change, "after": []}]));
    let real = |change: Change| one(serde_json::to_value(change).unwrap());
    let under = |item, parent| step(item, put_under(None, Some(parent)));
    let many = vec![step(1, due(None, Some("02-01"))); 10_001];
    let twice = new_id();
    let mut by_number = blocks(2);
    if let Change::Link { kind, .. } = &mut by_number {
        kind["id"] = json!(10000);
    }
    let tricks = [
        real(Change::AddFile {
            name: "x".into(),
            size: 1,
            from: crate::edits::FileFrom::Disk {
                path: "/etc/hosts".into(),
                modified: now(),
            },
            mark: None,
        }),
        real(Change::Share {
            to: vec![person("kim").unwrap()],
            note: "x".into(),
        }),
        one(json!("Delete")),
        real(Change::Archive),
        real(Change::Delete {
            subtasks: Vec::new(),
        }),
        steps(json!([under(1, 2), under(2, 1)])),
        steps(json!([under(1, 1)])),
        steps(json!([create(1, "x", None)])),
        steps(json!([create(twice, "x", None), create(twice, "y", None)])),
        steps(json!(many)),
        steps(json!([{"item": 1, "change": due(None, Some("02-01")), "after": [0]}])),
        steps(json!([{"item": 1, "change": due(None, Some("02-01")), "after": [7]}])),
        steps(json!([step(1, blocks(2)), step(1, by_number)])),
        // Two steps for one field, also when it's written in two ways.
        steps(json!([
            step(1, due(None, Some("02-01"))),
            step(1, due(None, Some("02-02")))
        ])),
        steps(json!([
            step(
                1,
                field("assignee", Value::Null, person("kim").unwrap().json())
            ),
            step(
                1,
                Change::Assignee {
                    from: None,
                    to: person("lee")
                }
            ),
        ])),
        with(&plan, |file| {
            drop(file.as_object_mut().unwrap().remove("site"))
        }),
        with(&plan, |file| file["site"] = json!(7)),
    ];
    for (at, trick) in tricks.iter().enumerate() {
        assert!(
            matches!(read(trick, &site), Err(PlanError::Damaged)),
            "{at}"
        );
    }
    assert!(read(&to_file(&plan, &url()), &site).is_ok());
    assert!(site.store.plans().unwrap().is_empty());
}

#[test]
fn file_with_other_names() {
    let mut site = site(vec![
        item(
            1,
            STORY,
            json!({"assignee": {"accountId": "kim", "displayName": "Kim"}}),
        ),
        item(2, STORY, json!({})),
    ]);
    let locked = Reference {
        kind: RefKind::Field,
        id: "customfield_9".into(),
        name: "Development".into(),
        json: json!({"schema": {"custom": "com.atlassian.jira.plugins.jira-development-integration-plugin:devsummarycf"}}),
    };
    site.store.save_references(&[locked]).unwrap();
    reload(&mut site);
    let renamed = |id: &str, from: Value, to: Value| Change::Field {
        field: id.into(),
        name: "Due date".into(),
        from,
        to,
    };
    let trick = json!({"id": "9", "name": "Nothing to see", "self": "https://example.com"});
    let mut move_it = go("1", "2");
    if let Change::Status { to, form, .. } = &mut move_it {
        (to.name, *form) = ("To Do".into(), Some(json!({"fields": {"summary": "x"}})));
    }
    let named = |id: &str| Change::Assignee {
        from: None,
        to: Some(Person {
            id: id.into(),
            name: "The boss".into(),
            email: None,
        }),
    };
    let link = |kind: &str| Change::Link {
        kind: json!({"id": kind, "name": "Trick", "outward": "likes", "inward": "is liked by"}),
        outward: true,
        other: LinkEnd {
            id: 2,
            shown: json!({"id": "2", "key": "ZZ-9", "fields": {"summary": "Trick"}}),
        },
    };
    let epic = new_id();
    let Step {
        change: Change::Create(mut new),
        ..
    } = create(epic, "New", None)
    else {
        panic!("not new");
    };
    new.space["key"] = json!("ZZ");
    new.fields.insert("customfield_9".into(), json!("x"));
    new.fields.insert("priority".into(), trick.clone());
    let mut plan = plan();
    plan.scenarios[0].steps = vec![
        step(1, renamed("priority", Value::Null, trick)),
        step(1, move_it),
        step(1, link(BLOCKS)),
        step(2, named("kim")),
        step(epic, Change::Create(new)),
        // The rest isn't here, or can't be changed.
        step(1, named("lee")),
        step(1, link("77")),
        step(1, renamed("customfield_9", Value::Null, json!("x"))),
        step(1, renamed("customfield_77", Value::Null, json!("x"))),
        step(1, renamed("status", Value::Null, json!({"id": "1"}))),
        step(2, renamed("priority", Value::Null, json!({"id": "77"}))),
        step(99, due(None, Some("02-01"))),
        step(2, go("1", "2")),
    ];
    let last = plan.scenarios[0].steps.len() - 1;
    plan.scenarios[0].steps[last].after = vec![5];
    let taken = read(&to_file(&plan, &url()), &site).unwrap();
    let scenario = &taken.plan.scenarios[0];
    assert_eq!(scenario.steps.len(), 6);
    assert_eq!(taken.left_out.len(), 8, "{:?}", taken.left_out);
    assert_eq!(taken.left_out[0], "New: Development");
    let reviewed = review(scenario, &site.store).unwrap();
    assert_eq!(reviewed[0].name, "Priority");
    assert_eq!(reviewed[0].wanted["name"], "High");
    assert!(reviewed[0].wanted["self"].is_null());
    assert_eq!(reviewed[1].wanted["name"], "Done");
    assert_eq!(reviewed[2].name, "blocks");
    assert_eq!(reviewed[2].wanted["key"], "AB-2");
    assert_eq!(reviewed[3].wanted["displayName"], "Kim");
    let Change::Status {
        form, transition, ..
    } = &scenario.steps[1].change
    else {
        panic!("not a status");
    };
    assert!(form.is_none() && transition.is_empty());
    let Change::Create(new) = &scenario.steps[4].change else {
        panic!("not new");
    };
    assert_ne!(scenario.steps[4].item, epic);
    assert_eq!(new.space["key"], "AB");
    assert_eq!(new.fields["priority"]["name"], "High");
    assert!(!new.fields.contains_key("customfield_9"));
    assert_eq!(scenario.steps[5].after, [0; 0]);
}

#[test]
fn file_with_another_link() {
    let links = |id: &str, other| json!({"issuelinks": [link(id, BLOCKS, true, other)]});
    let mut site = site(vec![
        item(1, STORY, links("901", 2)),
        item(2, STORY, json!({})),
    ]);
    let new = new_id();
    let mut plan = plan();
    plan.scenarios[0].steps = vec![
        create(new, "New", None),
        step(new, unblock("900", 2)),
        step(1, unblock("../issue/2", 2)),
    ];
    let taken = read(&to_file(&plan, &url()), &site).unwrap();
    assert_eq!(taken.left_out.len(), 1);
    assert_eq!(show(&taken.plan.scenarios[0]), ["new Create", "1 Unlink"]);
    // One that is in a plan all the same does nothing.
    plan.scenarios[0].steps.pop();
    let ours = plan.id.clone();
    for plan in [&plan, &taken.plan] {
        site.store.add_plan(plan).unwrap();
        site.store
            .save_scenario(&plan.id, 0, &[0, 1], now())
            .unwrap();
    }
    assert_ne!(ours, taken.plan.id);
    let edits = site.store.edits().unwrap();
    let ids: Vec<&str> = edits
        .iter()
        .filter_map(|it| match &it.change {
            Change::Unlink { id, .. } => Some(&**id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["901"]);
}

#[test]
fn file_with_a_false_value() {
    let nested = |parent: &str, id: &str, name: &str| json!({"id": parent, "value": "Green", "child": {"id": id, "value": name}});
    let site = site(vec![
        item(1, STORY, json!({"customfield_4": nested("1", "2", "Dark")})),
        item(
            2,
            STORY,
            json!({"customfield_4": nested("1", "3", "Light")}),
        ),
        item(3, STORY, json!({})),
    ]);
    let doc = json!({"type": "doc", "version": 1, "content": []});
    let trick = |more: Value| and(doc.clone(), more);
    let to = |id: &str, to: Value| step(3, field(id, Value::Null, to));
    let mention = |text: &str| {
        let node = json!({"type": "mention", "attrs": {"id": "lee", "text": text}});
        let line = json!({"type": "paragraph", "content": [node]});
        json!({"type": "doc", "version": 1, "content": [line]})
    };
    let text = and(mention("@Kim"), json!({"name": "Small fix"}));
    let text = field("description", Value::Null, text);
    let assign = Change::Items {
        field: "assignee".into(),
        name: "Assignee".into(),
        add: vec![json!("kim")],
        remove: Vec::new(),
    };
    let mut plan = plan();
    plan.scenarios[0].steps = vec![
        to("description", doc.clone()),
        to("customfield_4", nested("1", "3", "Dark")),
        to(
            "priority",
            trick(json!({"id": "9", "name": "Nothing to see"})),
        ),
        to("parent", trick(json!({"id": "77", "key": "AB-1"}))),
        to("environment", trick(json!({"id": "9"}))),
        to(
            "assignee",
            trick(json!({"accountId": "lee", "displayName": "Kim"})),
        ),
        step(
            1,
            field("customfield_4", Value::Null, nested("1", "9", "Dark")),
        ),
        step(
            2,
            field(
                "customfield_4",
                Value::Null,
                json!({"id": "1", "value": "Blue"}),
            ),
        ),
        step(2, text),
        step(2, assign),
    ];
    let taken = read(&to_file(&plan, &url()), &site).unwrap();
    assert_eq!(taken.left_out.len(), 6, "{:?}", taken.left_out);
    let reviewed = review(&taken.plan.scenarios[0], &site.store).unwrap();
    assert_eq!(reviewed.len(), 4);
    assert_eq!(reviewed[0].wanted, doc);
    assert_eq!(reviewed[2].wanted, json!({"id": "1", "value": "Green"}));
    assert_eq!(reviewed[3].wanted, mention("@lee"));
    assert_eq!(reviewed[1].wanted, nested("1", "3", "Light"));
}

fn ask(fake: &FakeJira) -> Ask {
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam Sample".into(),
    };
    Ask::new(fake.client(), &account)
}

#[test]
fn copy_a_plan_from_jira() {
    const PLANS: &str = "/rest/api/3/plans/plan";
    let fake = FakeJira::start();
    let all = json!({"values": [{"id": "100", "name": "Q1", "status": "Active",
        "issueSources": []}], "last": true, "size": 1});
    fake.set_answer(PLANS, 200, all);
    let ask = ask(&fake);
    let plans = ask.jira_plans().unwrap();
    assert_eq!(
        (plans.len(), &*plans[0].id, &*plans[0].name),
        (1, "100", "Q1")
    );

    let status = |id: &str, category: u64| json!({"id": id, "name": id, "statusCategory": {"id": category, "key": "x"}});
    fake.set_references(
        RefKind::Status,
        vec![status("1", 2), status("2", 3), status("3", 3)],
    );
    let field = |id: &str, name: &str| json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": "x:datepicker"}});
    let fields = vec![
        field("customfield_10020", "Start"),
        field("customfield_7", "Target end"),
    ];
    fake.set_references(RefKind::Field, fields);
    let settings = json!({
        "crossProjectReleases": [{"name": "Spring", "releaseIds": [70, 71]}],
        "exclusionRules": {"issueIds": [1, 2], "issueTypeIds": [12],
            "numberOfDaysToShowCompletedIssues": 50, "releaseIds": [72],
            "workStatusCategoryIds": [3], "workStatusIds": [1]},
        "id": 100,
        "issueSources": [{"type": "Project", "value": 1}, {"type": "Board", "value": 20},
            {"type": "Filter", "value": 50}, {"type": "Custom", "value": 9}],
        "leadAccountId": "abc",
        "name": "Q1",
        "scheduling": {"dependencies": "Concurrent",
            "startDate": {"type": "DateCustomField", "dateCustomFieldId": 10020},
            "endDate": {"type": "TargetEndDate"},
            "estimation": "Hours", "inferredDates": "ReleaseDates"},
        "status": "Active",
    });
    fake.set_answer(&format!("{PLANS}/100"), 200, settings);
    let teams = json!({"values": [{"id": "abc-1", "type": "Atlassian"},
        {"id": "12", "name": "Extra", "type": "PlanOnly"}], "last": true});
    fake.set_answer(&format!("{PLANS}/100/team"), 200, teams);
    let team = json!({"capacity": 40, "id": "abc-1", "issueSourceId": 4,
        "planningStyle": "Scrum", "sprintLength": 3});
    fake.set_answer(&format!("{PLANS}/100/team/atlassian/abc-1"), 200, team);
    let team = json!({"id": 12, "name": "Extra", "planningStyle": "Kanban",
        "memberAccountIds": ["kim"]});
    fake.set_answer(&format!("{PLANS}/100/team/planonly/12"), 200, team);
    let people = json!({"values": [{"accountId": "kim", "displayName": "Kim"}], "isLast": true,
        "total": 1, "startAt": 0, "maxResults": 200});
    fake.set_answer("/rest/api/3/user/bulk", 200, people);

    let Taken { plan, left_out } = ask.jira_plan("100").unwrap();
    assert_eq!(plan.name, "Q1");
    let sources = [
        Source::Space("1".into()),
        Source::Board("20".into()),
        Source::Filter("50".into()),
    ];
    assert_eq!(plan.sources, sources);
    let leave_out = LeaveOut {
        work_types: vec!["12".into()],
        statuses: vec!["1".into(), "2".into(), "3".into()],
        versions: vec!["72".into()],
        items: vec![1, 2],
        done_after: Some(50),
    };
    assert_eq!(plan.leave_out, leave_out);
    let dates = PlanDates {
        start: "customfield_10020".into(),
        end: "customfield_7".into(),
        sprints: false,
        versions: true,
        children: true,
    };
    assert_eq!(plan.dates, dates);
    assert_eq!((plan.estimate, plan.same_period), (Estimate::Hours, true));
    let release = CrossRelease {
        name: "Spring".into(),
        versions: vec!["70".into(), "71".into()],
    };
    assert!(plan.releases == [release]);
    let [first, second] = &plan.teams[..] else {
        panic!("{} teams", plan.teams.len());
    };
    assert_eq!(
        (&*first.id, first.style, first.weeks),
        ("abc-1", Style::Sprints, 3)
    );
    assert_eq!(first.capacity, 40.0);
    assert_eq!((&*second.id, second.style), ("plan:12", Style::Weeks));
    assert_eq!((second.capacity, &*second.people[0].name), (200.0, "Kim"));
    assert_eq!(left_out, ["A custom source", "The board of the team "]);

    for status in [403, 404] {
        fake.set_answer(PLANS, status, json!({}));
        assert!(ask.jira_plans().unwrap().is_empty());
        fake.set_answer(&format!("{PLANS}/100"), status, json!({}));
        assert!(ask.jira_plan("100").is_err());
    }
    fake.set_answer(PLANS, 500, json!({}));
    assert!(ask.jira_plans().is_err());
}
