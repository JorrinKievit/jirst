//! From a scenario to pending edits, and back.

use super::*;
use crate::{edits::Edit, plan::read_plan};

/// Saves a plan and gives its id.
fn keep(site: &mut Site, plan: &Plan) -> String {
    site.store.add_plan(plan).unwrap();
    plan.id.clone()
}

fn stored(site: &Site, id: &str) -> Plan {
    // As after a restart.
    let text = site
        .store
        .again()
        .unwrap()
        .setting(&format!("app.plan.{id}"));
    read_plan(id, &text.unwrap().unwrap()).unwrap()
}

fn save(site: &mut Site, id: &str, scenario: usize, steps: &[usize]) {
    site.store
        .save_scenario(id, scenario, steps, now())
        .unwrap();
}

fn edits(site: &Site) -> Vec<Edit> {
    site.store.again().unwrap().edits().unwrap()
}

fn words(edits: &[Edit]) -> Vec<String> {
    edits.iter().map(|it| it.change.words()).collect()
}

/// What Jira made of a pending edit.
fn created(site: &mut Site, item: u64, id: u64) {
    let all = edits(site);
    let create = all
        .iter()
        .find(|it| it.item == item && matches!(it.change, Change::Create(_)));
    let real = crate::rows::tests::item(id, EPIC, in_space(1));
    site.store.make_real(create.unwrap().id, &real).unwrap();
}

/// A new epic with a story, and a work item of Jira that goes below it.
fn new_work() -> (Plan, u64, u64) {
    let (epic, story) = (new_id(), new_id());
    let plan = with_steps(vec![
        create(epic, "Epic", None),
        create(story, "Story", Some(epic)),
        step(1, put_under(None, Some(epic))),
    ]);
    (plan, epic, story)
}

#[test]
fn review_shows_three_values() {
    let mut site = site(vec![
        item(
            1,
            STORY,
            and(dates("", "01-20"), json!({"labels": ["a", "b"]})),
        ),
        item(2, STORY, dates("", "01-20")),
        item(3, STORY, json!({})),
    ]);
    let (mut plan, epic, story) = new_work();
    let scenario = &mut plan.scenarios[0];
    for step in [
        step(1, due(Some("01-20"), Some("02-01"))),
        step(2, due(Some("01-20"), Some("02-01"))),
        step(1, go("1", "2")),
        step(1, labels(&["c"], &["a"])),
        step(3, blocks(story)),
        step(story, due(None, Some("02-02"))),
    ] {
        scenario.add(step).unwrap();
    }
    scenario.teams.insert(3, "plan:x".into());
    // Someone changed it in Jira since, and here someone changed another one.
    site.store
        .save_work_items(&[item(1, STORY, and(in_space(1), dates("", "01-25")))])
        .unwrap();
    site.store
        .add_edit(2, due(Some("01-20"), Some("01-26")), now())
        .unwrap();

    let all = review(&plan.scenarios[0], &site.store).unwrap();
    let show = |at: usize| {
        let it: &Reviewed = &all[at];
        (
            it.name.as_str(),
            it.was.clone(),
            it.now.clone(),
            it.wanted.clone(),
        )
    };
    let day = |text: &str| json!(format!("2027-{text}"));
    assert_eq!(show(3), (END, day("01-20"), day("01-25"), day("02-01")));
    assert_eq!(show(4), (END, day("01-20"), day("01-26"), day("02-01")));
    let (name, was, is_now, wanted) = show(5);
    assert_eq!(name, "Status");
    assert_eq!(
        (was, wanted["name"].clone()),
        (is_now.clone(), json!("Done"))
    );
    assert_eq!(is_now["id"], "1");
    // Jira has no labels on it any more.
    assert_eq!((show(6).0, show(6).3), ("Labels", json!(["c"])));
    let (name, was, is_now, wanted) = show(7);
    assert_eq!((name, was, is_now), ("blocks", Value::Null, Value::Null));
    assert_eq!(wanted["id"], story.to_string());
    assert_eq!(show(0).3, json!({"name": "Epic"}));

    assert_eq!(all[0].needs, [0; 0]);
    assert_eq!(all[1].needs, [0]);
    assert_eq!(
        (all[2].needs.clone(), all[7].needs.clone()),
        (vec![0], vec![0, 1])
    );
    assert_eq!((all[8].item, all[8].needs.clone()), (story, vec![0, 1]));
    assert_eq!(all[0].item, epic);
    let team = all.last().unwrap();
    assert_eq!((team.step, team.item), (None, 3));
    assert_eq!(team.wanted, json!({"id": "plan:x"}));
}

#[test]
fn save_some() {
    let mut site = site(vec![
        item(1, STORY, dates("", "01-20")),
        item(2, STORY, dates("", "01-20")),
        item(
            3,
            STORY,
            json!({"issuelinks": [link("901", BLOCKS, true, 2)]}),
        ),
        item(4, STORY, json!({})),
    ]);
    let plan = with_steps(vec![
        step(1, due(Some("01-20"), Some("02-01"))),
        step(2, due(Some("01-20"), Some("02-01"))),
        step(1, go("1", "2")),
        step(3, unblock("edit--4", 2)),
        step(4, blocks(1)),
        step(4, unblock("7", 3)),
        step(2, go("1", "2")),
    ]);
    let id = keep(&mut site, &plan);
    let there = item(
        1,
        STORY,
        and(and(in_space(1), status(3)), dates("", "01-25")),
    );
    site.store.save_work_items(&[there]).unwrap();
    save(&mut site, &id, 0, &[0, 2, 3, 4, 5]);
    let left = stored(&site, &id);
    assert_eq!(show(&left.scenarios[0]), ["2 Field", "2 Status"]);
    let all = edits(&site);
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].change.words(), "duedate: 25 Jan 2027 to 1 Feb 2027");
    let Change::Status {
        from, transition, ..
    } = &all[1].change
    else {
        panic!("not a status");
    };
    // The move was from another status, so sync has to look again.
    assert_eq!((&*from.id, &**transition), ("3", ""));
    assert!(matches!(&all[2].change, Change::Unlink { id, .. } if id == "901"));
    assert!(matches!(&all[3].change, Change::Link { .. }));
    let shown = site.store.work_item("AB-1").unwrap().unwrap();
    assert_eq!(shown.fields[END], "2027-02-01");

    // Jira has it already.
    let there = item(
        2,
        STORY,
        and(and(in_space(1), status(2)), dates("", "02-01")),
    );
    site.store.save_work_items(&[there]).unwrap();
    save(&mut site, &id, 0, &[0, 1]);
    assert_eq!(edits(&site).len(), 4);
    assert!(stored(&site, &id).scenarios[0].steps.is_empty());
}

#[test]
fn all_or_nothing() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let plan = with_steps(vec![
        step(1, due(None, Some("02-01"))),
        step(77, due(None, Some("02-01"))),
    ]);
    let id = keep(&mut site, &plan);
    assert!(site.store.save_scenario(&id, 0, &[0, 1], now()).is_err());
    assert!(site.store.save_scenario(&id, 5, &[0], now()).is_err());
    assert!(edits(&site).is_empty());
    assert!(stored(&site, &id) == plan);
}

#[test]
fn deleted_outside_the_plan() {
    for change in [
        Change::Archive,
        Change::Delete {
            subtasks: Vec::new(),
        },
    ] {
        let mut site = site(vec![item(1, STORY, json!({})), item(2, STORY, json!({}))]);
        let plan = with_steps(vec![step(1, due(None, Some("02-01")))]);
        let id = keep(&mut site, &plan);
        site.store.add_edit(1, change, now()).unwrap();
        reload(&mut site);
        assert_eq!(opened(&plan, &site).items, [2]);
        assert_eq!(review(&plan.scenarios[0], &site.store).unwrap().len(), 1);
        let saved = site.store.save_scenario(&id, 0, &[0], now());
        assert!(matches!(saved, Err(EditError::Gone)));
        assert_eq!(edits(&site).len(), 1);
    }
}

#[test]
fn new_work_in_two_scenarios() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let (mut plan, epic, story) = new_work();
    let mut copy = plan.scenarios[0].clone();
    // In the copy it has another name, and the story moves on.
    let Change::Create(new) = &mut copy.steps[0].change else {
        panic!("not new");
    };
    new.fields["summary"] = json!("Other epic");
    copy.add(step(story, due(None, Some("03-01")))).unwrap();
    copy.teams.insert(story, "plan:x".into());
    plan.scenarios.push(copy);
    plan.leave_out.items = vec![epic];
    let id = keep(&mut site, &plan);
    let view = format!("app.plan_view.{id}");
    site.store
        .set_setting(&view, &format!("{{\"open\":[{epic}]}}"))
        .unwrap();

    save(&mut site, &id, 0, &[0, 1, 2]);
    assert_eq!(edits(&site).len(), 3);
    let left = stored(&site, &id);
    assert!(left.scenarios[0].steps.is_empty());
    let copy = &left.scenarios[1];
    assert_eq!(show(copy), ["new Field", "1 Field", "new Field"]);
    assert_eq!(copy.steps[0].change.words(), "Summary: Epic to Other epic");
    assert_eq!(sorted(&copy.had), sorted(&[epic, story]));
    // It opens the same as before, with the work items that wait for Jira.
    let mut second = left.clone();
    second.open = 1;
    second.leave_out.items.clear();
    reload(&mut site);
    let found = opened(&second, &site);
    assert_eq!(sorted(&found.items), sorted(&[1, epic, story]));
    let name = found.index.item(epic).unwrap().get("summary");
    assert!(name == Some(&Fact::Text("Other epic".into())));

    // Still without a connection. The parent is the same already.
    save(&mut site, &id, 1, &[0, 1, 2]);
    let all = edits(&site);
    let creates = all
        .iter()
        .filter(|it| matches!(it.change, Change::Create(_)));
    assert_eq!(creates.count(), 2, "{:?}", words(&all));

    created(&mut site, epic, 500);
    created(&mut site, story, 501);
    let left = stored(&site, &id);
    assert_eq!(left.leave_out.items, [500]);
    assert_eq!(
        left.scenarios[1].teams,
        BTreeMap::from([(501, "plan:x".into())])
    );
    assert!(left.scenarios[1].had.is_empty());
    assert_eq!(
        site.store.setting(&view).unwrap().unwrap(),
        "{\"open\":[500]}"
    );
}

#[test]
fn created_in_the_other_scenario() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let (mut plan, epic, _) = new_work();
    plan.scenarios.push(plan.scenarios[0].clone());
    let id = keep(&mut site, &plan);
    save(&mut site, &id, 0, &[0]);
    created(&mut site, epic, 500);
    let left = stored(&site, &id);
    for scenario in &left.scenarios {
        assert_eq!(show(scenario), ["new Create", "1 Field"]);
        assert_eq!(scenario.steps[0].change.parent(), Some(Some(500)));
        assert_eq!(scenario.steps[1].change.parent(), Some(Some(500)));
    }
}

#[test]
fn discarded_new_work() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let (mut plan, epic, story) = new_work();
    let alone = with_steps(vec![create(epic, "Epic", None)]);
    plan.scenarios.push(alone.scenarios[0].clone());
    plan.scenarios.push(Scenario::default());
    let id = keep(&mut site, &plan);
    save(&mut site, &id, 0, &[0]);
    let left = stored(&site, &id);
    assert_eq!(show(&left.scenarios[0]), ["new Create", "1 Field"]);
    assert!(left.scenarios[1].steps.is_empty());

    let create = edits(&site)[0].id;
    assert!(site.store.discard_edit(create).unwrap());
    assert!(edits(&site).is_empty());
    let back = stored(&site, &id);
    assert_eq!(
        show(&back.scenarios[0]),
        ["new Create", "new Create", "1 Field"]
    );
    let items: Vec<u64> = back.scenarios[0].steps.iter().map(|it| it.item).collect();
    assert_eq!(items, [epic, story, 1]);
    assert_eq!(show(&back.scenarios[1]), ["new Create"]);
    assert_eq!(back.scenarios[1].steps[0].item, epic);
    assert!(back.scenarios.iter().all(|it| it.had.is_empty()));
    assert!(back.scenarios[2].steps.is_empty());
    // And it can go again.
    save(&mut site, &id, 0, &[0, 1, 2]);
    assert_eq!(edits(&site).len(), 3);
}

#[test]
fn discarded_after_a_duplicate() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let (plan, epic, _) = new_work();
    let first = keep(&mut site, &plan);
    save(&mut site, &first, 0, &[0]);
    let mut copy = stored(&site, &first);
    fresh(&mut copy);
    let second = keep(&mut site, &copy);
    let create = edits(&site)[0].id;
    site.store.discard_edit(create).unwrap();
    let both = [&first, &second].map(|id| stored(&site, id).scenarios[0].clone());
    for scenario in &both {
        assert_eq!(show(scenario), ["new Create", "new Create", "1 Field"]);
        let its = Some(Some(scenario.steps[0].item));
        assert_eq!(scenario.steps[1].change.parent(), its);
        assert_eq!(scenario.steps[2].change.parent(), its);
    }
    let [a, b] = both.map(|it| it.steps[0].item);
    assert!(a != b && [a, b].contains(&epic));
    // Each is saved as a work item of its own.
    save(&mut site, &first, 0, &[0]);
    created(&mut site, a, 500);
    save(&mut site, &second, 0, &[0]);
    assert_eq!(edits(&site)[0].item, b);
}

#[test]
fn duplicate_is_fresh() {
    let (mut plan, epic, story) = new_work();
    for step in [
        step(1, blocks(story)),
        step(2, rank(Place::After(epic), "0|z")),
        step(story, due(None, Some("01-20"))),
    ] {
        plan.scenarios[0].add(step).unwrap();
    }
    plan.scenarios[0].teams.insert(story, "plan:x".into());
    plan.leave_out.items = vec![epic, 5];
    let mut copy = plan.clone();
    fresh(&mut copy);
    assert_ne!(copy.id, plan.id);
    let text = serde_json::to_string(&copy).unwrap();
    assert!(!text.contains(&epic.to_string()) && !text.contains(&story.to_string()));
    let steps = &copy.scenarios[0].steps;
    let (epic, story) = (steps[0].item, steps[1].item);
    assert!(is_new(epic) && is_new(story) && epic != story);
    assert_eq!(steps[1].change.parent(), Some(Some(epic)));
    assert_eq!(steps[2].change.parent(), Some(Some(epic)));
    assert_eq!(steps[3].change.names(), [story]);
    assert_eq!(steps[4].change.names(), [epic]);
    assert_eq!(steps[5].item, story);
    assert_eq!(copy.leave_out.items, [epic, 5]);
    assert!(copy.scenarios[0].teams.contains_key(&story));
    assert!(text.contains(&new_key(epic)));
}

#[test]
fn change_during_created() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let (plan, epic, _) = new_work();
    let id = keep(&mut site, &plan);
    save(&mut site, &id, 0, &[0]);
    let named = site.store.change_plan(&id, |plan| {
        plan.name = "Other name".into();
        plan.scenarios[0].steps[1].change.parent()
    });
    assert_eq!(named.unwrap(), Some(Some(epic)));
    created(&mut site, epic, 500);
    let change = step(1, due(None, Some("02-01")));
    let added = site
        .store
        .change_plan(&id, |plan| plan.scenarios[0].add(change));
    added.unwrap().unwrap();
    let left = stored(&site, &id);
    assert_eq!(left.name, "Other name");
    assert_eq!(left.scenarios[0].steps[1].change.parent(), Some(Some(500)));
    assert_eq!(left.scenarios[0].steps.len(), 3);
}

#[test]
fn damaged_plan() {
    let mut site = site(vec![item(1, STORY, json!({}))]);
    let (mut plan, _, _) = new_work();
    plan.id = "ok".into();
    keep(&mut site, &plan);
    let mut share = json!({"version": 1, "plan": plan});
    share["plan"]["scenarios"][0]["steps"][2]["change"] = json!({"AddComment": {"body": {}}});
    let share = share.to_string();
    let bad = [
        ("text", "{\"version\":1,"),
        ("newer", "{\"version\":2,\"plan\":{\"what\":1}}"),
        ("none", "{\"plan\":{}}"),
        ("step", &share),
    ];
    for (id, text) in bad {
        site.store
            .set_setting(&format!("app.plan.{id}"), text)
            .unwrap();
    }
    let all = site.store.plans().unwrap();
    assert_eq!(all.len(), 5);
    for (id, read) in all {
        match (&*id, read) {
            ("ok", read) => assert!(read.unwrap() == plan),
            ("newer", read) => assert!(matches!(read, Err(PlanError::Newer))),
            (_, read) => assert!(matches!(read, Err(PlanError::Damaged))),
        }
    }
    for (id, _) in bad {
        assert!(
            site.store
                .change_plan(id, |plan| plan.name.clear())
                .is_err()
        );
        assert!(site.store.save_scenario(id, 0, &[], now()).is_err());
        let over = Plan {
            id: id.into(),
            ..Plan::default()
        };
        assert!(site.store.add_plan(&over).is_err());
    }
    // One that comes back leaves them alone too.
    save(&mut site, "ok", 0, &[0]);
    let create = edits(&site)[0].id;
    site.store.discard_edit(create).unwrap();
    site.store.empty_trash(now()).unwrap();
    for (id, text) in bad {
        let left = site.store.setting(&format!("app.plan.{id}")).unwrap();
        assert_eq!(left.as_deref(), Some(text));
    }
    assert!(site.store.change_plan("nowhere", |_| ()).is_err());
}

#[test]
fn out_of_the_trash() {
    let mut site = site(Vec::new());
    let mut ids = Vec::new();
    for state in [
        PlanState::Active,
        PlanState::Archived(now() - TimeDelta::days(100)),
        PlanState::Trash(now() - TimeDelta::days(59)),
        PlanState::Trash(now() - TimeDelta::days(61)),
    ] {
        let id = keep(&mut site, &Plan { state, ..plan() });
        site.store
            .set_setting(&format!("app.plan_view.{id}"), "{}")
            .unwrap();
        ids.push(id);
    }
    site.store.empty_trash(now()).unwrap();
    let left: HashSet<String> = site
        .store
        .plans()
        .unwrap()
        .into_iter()
        .map(|it| it.0)
        .collect();
    assert_eq!(left, ids[..3].iter().cloned().collect());
    let view = |id: &str| site.store.setting(&format!("app.plan_view.{id}")).unwrap();
    assert!(view(&ids[3]).is_none() && view(&ids[0]).is_some());
    site.store.delete_plan(&ids[0]).unwrap();
    assert_eq!(site.store.plans().unwrap().len(), 2);
}
