use std::{sync::Arc, time::Duration};

use gpui_kit::{
    TestAppContext,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    board::{BoardKind, BoardSettings},
    model::Reference,
    site_changes::{ChangeError, RelatedWork, SiteChange, Stuck},
    sync::SyncEvent,
};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, changed, click_label, has_label, is_on_screen, item, news, press,
        settings, start, store, type_text,
    },
    create::tests::know,
    edit::tests::{Fake, jira, with},
    testing::TestApp,
};

fn version(id: &str, more: Value) -> Reference {
    let mut json = json!({"id": id, "name": format!("Version {id}"), "projectId": 1,
        "released": false, "archived": false});
    let more = more.as_object().unwrap().clone();
    json.as_object_mut().unwrap().extend(more);
    Reference {
        kind: RefKind::Version,
        id: id.into(),
        name: json["name"].as_str().unwrap().into(),
        json,
    }
}

fn fixed(id: &str) -> Value {
    json!({"fixVersions": [{"id": id, "name": id}]})
}

fn save(app: &mut TestApp, versions: Vec<Reference>) {
    store(app, |store| {
        store
            .replace_references(RefKind::Version, &versions)
            .unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

/// In this order: 71 with four work items, 72, 70 that is released, and 69 in the archive. Work
/// item 5 is done and has none.
fn versions() -> Vec<Reference> {
    vec![
        version(
            "71",
            json!({"releaseDate": "2020-03-02", "startDate": "2020-02-01", "driver": "kim",
            "description": "The ferry\nand the bus",
            "approvers": [
                {"accountId": "kim", "status": "APPROVED"},
                {"accountId": "lee", "status": "DECLINED", "declineReason": "Too early"},
                {"accountId": "nobody", "status": "PENDING"},
            ]}),
        ),
        version("72", json!({})),
        version("70", json!({"released": true, "releaseDate": "2020-01-01"})),
        version("69", json!({"archived": true})),
    ]
}

/// The list of releases is open.
fn open_with(cx: &mut TestAppContext, settings: BoardSettings) -> TestApp<'_> {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    let lee = json!({"accountId": "lee", "displayName": "Lee"});
    let with = |more: Value| {
        let mut fields = fixed("71");
        let more = more.as_object().unwrap().clone();
        fields.as_object_mut().unwrap().extend(more);
        fields
    };
    let items = vec![
        item(1, TO_DO, with(json!({"assignee": kim}))),
        item(2, DOING, with(json!({"assignee": lee}))),
        item(3, DONE, with(json!({}))),
        item(4, DONE, with(json!({}))),
        item(5, DONE, json!({})),
    ];
    let mut app = start(cx, settings, items);
    store(&mut app, |store| {
        store.set_features("1", &["jsw.classic.releases"]).unwrap();
    });
    save(&mut app, versions());
    app
}

fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = open_with(cx, settings("10"));
    app.click("tab-releases");
    app
}

fn answers(app: &mut TestApp, answers: Vec<Result<Option<String>, ChangeError>>) -> Arc<Fake> {
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = answers.into();
    jira(app, fake)
}

fn sent(fake: &Fake) -> SiteChange {
    let mut changes = fake.changes.lock().unwrap();
    assert_eq!(changes.len(), 1);
    changes.remove(0)
}

/// What a screen reader hears of the versions.
fn rows(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let rows = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            let is_row = |id: String| {
                let id = id.strip_prefix("version-").map(String::from);
                id.is_some_and(|id| id.parse::<u32>().is_ok())
            };
            last.is_some_and(is_row)
        });
        rows.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn label(app: &mut TestApp, id: &'static str) -> Option<String> {
    app.window(|window, _| Some(window.try_find(id)?.label()?.to_string()))
}

/// Opens the menu of a version in the list and chooses something.
fn choose(app: &mut TestApp, version: &str, act: &str) {
    app.click(format!("more-{version}"));
    click_label(app, act);
}

/// Opens the page of a version.
fn page(app: &mut TestApp, version: &str) {
    app.click(format!("open-{version}"));
}

#[test]
fn places() {
    let all = ["a", "b", "c", "d"];
    let place = |id, target, is_after| place(&all, id, target, is_after);
    assert_eq!(place("a", "c", true), Some(Some("c".into())));
    assert_eq!(place("d", "b", false), Some(Some("a".into())));
    assert_eq!(place("c", "a", false), Some(None));
    // There already.
    assert_eq!(place("b", "a", true), None);
    assert_eq!(place("b", "c", false), None);
    assert_eq!(place("a", "b", false), None);
    assert_eq!(place("a", "a", true), None);
}

#[gpui_kit::test]
fn list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let first = "Version 71, Unreleased, 1 to do, 1 in progress, 2 done, 2 Mar 2020, Overdue";
    let second = "Version 72, Unreleased, No work items";
    assert_eq!(rows(&mut app), [first, second]);
    assert!(has_label(&mut app, "Driver: Kim"));

    click_label(&mut app, "Released");
    click_label(&mut app, "Archived");
    assert_eq!(rows(&mut app).len(), 4);
    click_label(&mut app, "Unreleased");
    let others = [
        "Version 70, Released, No work items, 1 Jan 2020",
        "Version 69, Archived, No work items",
    ];
    assert_eq!(rows(&mut app), others);

    // In the description, which nothing in these states has.
    click_label(&mut app, "Search versions");
    type_text(&mut app, "FERRY");
    assert!(rows(&mut app).is_empty());
    app.click("show-all-states");
    assert_eq!(rows(&mut app).len(), 4);
    click_label(&mut app, "Search versions");
    type_text(&mut app, "ferry");
    assert_eq!(rows(&mut app), [first]);

    app.click("search-versions");
    press(&mut app, "secondary-a");
    type_text(&mut app, "sion 72");
    assert_eq!(rows(&mut app), [second]);

    save(&mut app, Vec::new());
    assert!(is_on_screen(&mut app, "create-version"));
}

#[gpui_kit::test]
fn long_name(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let name = "Long ".repeat(90);
    save(&mut app, vec![version("71", json!({"name": name}))]);
    let width = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().size.width)
    };
    assert!(width(&mut app, "open-71") < width(&mut app, "version-71") / 2.);
}

#[gpui_kit::test]
fn order(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all = || (0..4).map(|_| Ok(None)).collect();
    let fake = answers(&mut app, all());
    let moved = |fake: &Fake| match sent(fake) {
        SiteChange::MoveVersion { id, after } => (id, after),
        _ => panic!("no move"),
    };
    choose(&mut app, "72", "Move up");
    assert_eq!(moved(&fake), ("72".into(), None));
    choose(&mut app, "71", "Move down");
    assert_eq!(moved(&fake), ("71".into(), Some("72".into())));

    app.window(|window, cx| window.drag_to("version-71", "version-72", cx));
    app.settle();
    assert_eq!(moved(&fake), ("71".into(), Some("72".into())));
    app.window(|window, cx| window.drag_to("version-72", "version-71", cx));
    app.settle();
    assert_eq!(moved(&fake), ("72".into(), None));

    // Without a connection it stays where it is.
    app.sync_says(SyncEvent::Offline);
    app.window(|window, cx| window.drag_to("version-72", "version-71", cx));
    app.settle();
    assert!(fake.changes.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn page_of_a_version(cx: &mut TestAppContext) {
    let mut app = open(cx);
    page(&mut app, "71");
    assert_eq!(label(&mut app, "version-title").unwrap(), "Version 71");
    let text = "1 to do, 1 in progress, 2 done";
    assert_eq!(label(&mut app, "version-progress").unwrap(), text);
    assert_eq!(
        label(&mut app, "version-description").unwrap(),
        "The ferry\nand the bus"
    );
    let shown = |app: &mut TestApp| {
        let ids = 1..=5;
        let is_there = |id: &u64| is_on_screen(app, SharedString::from(format!("item-AB-{id}")));
        ids.filter(is_there).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut app), [1, 2, 3, 4]);
    for (part, items) in [
        ("To do", &[1][..]),
        ("In progress", &[2]),
        ("Done", &[3, 4]),
        ("All", &[1, 2, 3, 4]),
    ] {
        app.click(part);
        assert_eq!(shown(&mut app), items, "{part}");
    }

    // Only when a work item has it.
    assert!(!has_label(&mut app, "Development"));
    let mut field = store(&mut app, |store| store.references(RefKind::Field).unwrap());
    let custom = "com.atlassian.jira.plugins.jira-development-integration-plugin:devsummarycf";
    field.push(Reference {
        kind: RefKind::Field,
        id: "customfield_9".into(),
        name: "Development".into(),
        json: json!({"id": "customfield_9", "name": "Development", "clauseNames": ["x"],
            "schema": {"custom": custom}}),
    });
    store(&mut app, |store| {
        store.replace_references(RefKind::Field, &field).unwrap()
    });
    let develop = |id: u64, value: &str, seconds: i64| {
        let mut fields = fixed("71");
        fields["customfield_9"] = json!(value);
        let mut item = item(id, DONE, fields);
        item.updated += chrono::TimeDelta::seconds(seconds);
        item
    };
    let short = "{pullrequest={dataType=pullrequest, state=MERGED, stateCount=2}}";
    for (items, is_there) in [
        (vec![develop(3, "{}", 1)], false),
        (vec![develop(3, "{}", 2), develop(4, short, 2)], true),
    ] {
        store(&mut app, |store| store.save_work_items(&items).unwrap());
        news(&mut app, SyncEvent::ReferencesChanged);
        news(&mut app, changed(&[3, 4]));
        assert_eq!(has_label(&mut app, "Development"), is_there);
    }

    // The table waits for more than one view before it opens something.
    let ctrl = |app: &mut TestApp| crate::window_tabs::tests::ctrl(app, "item-AB-2");
    ctrl(&mut app);
    let panel = with(&mut app, |shell, _, cx| shell.panel.read(cx).item());
    assert_eq!(panel, None);
    assert_eq!(crate::window_tabs::tests::tabs(&mut app).len(), 2);

    // The panel opens next to it, and changes show.
    app.click("item-AB-2");
    let panel = with(&mut app, |shell, _, cx| shell.panel.read(cx).item());
    assert_eq!(panel, Some(2));
    let mut finished = item(2, DONE, fixed("71"));
    finished.updated += chrono::TimeDelta::seconds(5);
    store(&mut app, |store| {
        store.save_work_items(&[finished]).unwrap()
    });
    news(&mut app, changed(&[2]));
    let text = "1 to do, 0 in progress, 3 done";
    assert_eq!(label(&mut app, "version-progress").unwrap(), text);

    app.click("to-releases");
    assert_eq!(rows(&mut app).len(), 2);
    press(&mut app, "alt-left");
    assert!(is_on_screen(&mut app, "version-page"));
    // Someone deleted it.
    save(&mut app, versions().split_off(1));
    assert!(!is_on_screen(&mut app, "version-page"));
    app.click("to-releases");
    assert_eq!(rows(&mut app).len(), 1);
}

#[gpui_kit::test]
fn related_work(cx: &mut TestAppContext) {
    let work = |id: &str, title: &str| RelatedWork {
        id: Some(id.into()),
        category: "Design".into(),
        title: title.into(),
        url: "https://example.com/a".into(),
    };
    let mut app = open(cx);
    page(&mut app, "72");
    assert_eq!(label(&mut app, "related-failed").unwrap(), OFFLINE);

    let fake = answers(&mut app, vec![Ok(Some("9".into())), Ok(None), Ok(None)]);
    *fake.related.lock().unwrap() = Some(vec![work("8", "Sketches")]);
    app.click("ask-related");
    assert!(is_on_screen(&mut app, "Remove-0"));

    // All three are needed.
    app.click("add-related");
    type_text(&mut app, "Plan");
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "wrong-category"));
    assert!(is_on_screen(&mut app, "wrong-url"));
    type_text(&mut app, "Page");
    click_label(&mut app, "Address");
    type_text(&mut app, "not an address");
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "wrong-url"));
    assert!(fake.changes.lock().unwrap().is_empty());
    press(&mut app, "secondary-a");
    type_text(&mut app, "example.com/plan");
    *fake.related.lock().unwrap() = Some(vec![work("8", "Sketches"), work("9", "Plan")]);
    press(&mut app, "enter");
    let SiteChange::AddRelatedWork { version, work } = sent(&fake) else {
        panic!("not added");
    };
    let expected = ("Plan", "Page", "https://example.com/plan");
    assert_eq!((&*work.title, &*work.category, &*work.url), expected);
    assert_eq!((version.as_str(), work.id), ("72", None));
    // It asked Jira again.
    assert!(is_on_screen(&mut app, "Remove-1"));

    app.click("related-1");
    let opened = app.cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.com/a"));

    click_label(&mut app, "Change Sketches");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Drawings");
    press(&mut app, "enter");
    let SiteChange::EditRelatedWork { work, .. } = sent(&fake) else {
        panic!("not changed");
    };
    assert_eq!((work.id.as_deref(), &*work.title), (Some("8"), "Drawings"));

    click_label(&mut app, "Remove Plan");
    app.click("send");
    let SiteChange::RemoveRelatedWork { id, .. } = sent(&fake) else {
        panic!("not removed");
    };
    assert_eq!(id, "9");

    // Someone doesn't wait for the answer. It still shows once Jira has it.
    fake.changing.lock().unwrap().push_back(Ok(None));
    app.click("add-related");
    for text in ["Third", "Page", "example.com"] {
        type_text(&mut app, text);
        press(&mut app, "tab");
    }
    *fake.related.lock().unwrap() = Some(Vec::new());
    app.window(|window, cx| {
        window.click("send", cx);
        window.press("escape", cx);
    });
    app.settle();
    sent(&fake);
    assert!(!is_on_screen(&mut app, "Remove-0"));
}

#[gpui_kit::test]
fn approvers(cx: &mut TestAppContext) {
    let mut app = open(cx);
    page(&mut app, "71");
    for text in [
        "Kim: Approved",
        "Lee: Declined",
        &format!("{SOMEONE}: Waiting"),
    ] {
        assert!(has_label(&mut app, text), "{text}");
    }
    assert!(is_on_screen(&mut app, "Approvers"));
    app.click("approve");
    let url = "https://example.atlassian.net/projects/AB/versions/71/tab/release-report-all-issues";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    app.click("to-releases");
    page(&mut app, "72");
    assert!(!is_on_screen(&mut app, "Approvers"));
}

#[gpui_kit::test]
fn create_and_edit(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let taken = ChangeError::Refused {
        reason: String::new(),
        fields: vec![("name".into(), "This name is taken".into())],
    };
    let theirs = json!({"name": "Theirs"});
    let fake = answers(
        &mut app,
        vec![
            Err(taken),
            Ok(Some("73".into())),
            Ok(Some("74".into())),
            Err(ChangeError::Changed { theirs }),
            Ok(None),
        ],
    );
    app.click("create-version");
    press(&mut app, "enter");
    assert_eq!(label(&mut app, "wrong-name").unwrap(), "Fill this in");
    type_text(&mut app, "3.0");
    press(&mut app, "enter");
    sent(&fake);
    assert_eq!(label(&mut app, "wrong-name").unwrap(), "This name is taken");
    type_text(&mut app, "3.1");
    assert!(!is_on_screen(&mut app, "wrong-name"));
    press(&mut app, "enter");
    let SiteChange::CreateVersion { space, version } = sent(&fake) else {
        panic!("not created");
    };
    assert_eq!((&*space, &*version.name), ("1", "3.03.1"));
    assert!(version.start.is_none() && version.release.is_none() && version.driver.is_none());
    assert!(!is_on_screen(&mut app, "send"));

    // Everything.
    app.click("create-version");
    type_text(&mut app, "4.0");
    for (field, text) in [("startDate", "2027-01-04"), ("releaseDate", "2027-02-01")] {
        app.click(format!("edit-{field}"));
        type_text(&mut app, text);
        press(&mut app, "tab");
    }
    app.click("edit-driver");
    type_text(&mut app, "Lee");
    press(&mut app, "enter");
    click_label(&mut app, "Description");
    type_text(&mut app, "Boats");
    app.click("send");
    let SiteChange::CreateVersion { version, .. } = sent(&fake) else {
        panic!("not created");
    };
    let day = |text: &str| text.parse().ok();
    assert_eq!(
        (version.start, version.release),
        (day("2027-01-04"), day("2027-02-01"))
    );
    assert_eq!(version.description, "Boats");
    assert_eq!(version.driver.unwrap().id, "lee");

    // Only the name changes, and the line in the description stays.
    choose(&mut app, "71", "Edit…");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Mine");
    press(&mut app, "enter");
    let SiteChange::EditVersion { id, from, to } = sent(&fake) else {
        panic!("not changed");
    };
    let expected = VersionForm {
        name: "Mine".into(),
        ..from.clone()
    };
    assert_eq!((&*id, &*from.name), ("71", "Version 71"));
    assert!(to == expected);
    app.click("use-theirs");
    let SiteChange::EditVersion { to, .. } = sent(&fake) else {
        panic!("not changed");
    };
    assert_eq!(to.name, "Theirs");
}

#[gpui_kit::test]
fn release(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fake = answers(&mut app, (0..4).map(|_| Ok(None)).collect());
    choose(&mut app, "71", "Release…");
    assert_eq!(
        label(&mut app, "about").unwrap(),
        "2 work items aren't done."
    );
    app.click("send");
    let SiteChange::Release { id, date, open_to } = sent(&fake) else {
        panic!("not released");
    };
    let today = Local::now().date_naive();
    assert_eq!((&*id, date, open_to), ("71", today, None));

    app.wait(Duration::from_millis(500));
    app.click("undo-release");
    let SiteChange::Unrelease { id } = sent(&fake) else {
        panic!("not taken back");
    };
    assert_eq!(id, "71");

    // To another one that isn't out yet.
    choose(&mut app, "71", "Release…");
    let open = "Open work items, required: Leave in Version 71";
    click_label(&mut app, open);
    assert!(!has_label(&mut app, "Move to Version 70"));
    click_label(&mut app, "Move to Version 72");
    app.click("send");
    let SiteChange::Release { open_to, .. } = sent(&fake) else {
        panic!("not released");
    };
    assert_eq!(open_to.as_deref(), Some("72"));
    app.wait(Duration::from_millis(500));
    app.click("undo-release");
    assert!(matches!(sent(&fake), SiteChange::Unrelease { .. }));
    let said = release::unreleased("1.0", Some("2.0"));
    assert_eq!(
        said,
        "1.0 is unreleased again. The work items that moved to 2.0 stay there."
    );

    // Without open work there is no question about it.
    choose(&mut app, "72", "Release…");
    assert!(!is_on_screen(&mut app, "about"));
}

#[gpui_kit::test]
fn archive_merge_delete(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fake = answers(&mut app, (0..5).map(|_| Ok(None)).collect());
    choose(&mut app, "72", "Archive");
    let SiteChange::ArchiveVersion { id, on } = sent(&fake) else {
        panic!("not archived");
    };
    assert_eq!((&*id, on), ("72", true));
    click_label(&mut app, "Archived");
    choose(&mut app, "69", "Unarchive");
    assert!(matches!(
        sent(&fake),
        SiteChange::ArchiveVersion { on: false, .. }
    ));

    choose(&mut app, "71", "Merge…");
    let about = "4 work items in Version 71 get the other version. Merging deletes Version 71. \
                 This can't be undone.";
    assert_eq!(label(&mut app, "about").unwrap(), about);
    // Nothing is chosen for them.
    app.click("send");
    assert!(fake.changes.lock().unwrap().is_empty());
    click_label(&mut app, "Merge into, required. Choose one: None");
    click_label(&mut app, "Version 72");
    app.click("send");
    let gone = |fake: &Fake| match sent(fake) {
        SiteChange::DeleteVersion {
            id,
            fix_to,
            affects_to,
        } => (id, fix_to, affects_to),
        _ => panic!("not deleted"),
    };
    let to = Some("72".to_string());
    assert_eq!(gone(&fake), ("71".into(), to.clone(), to.clone()));

    let mut affected = item(6, DONE, json!({"versions": [{"id": "71", "name": "x"}]}));
    affected.updated += chrono::TimeDelta::seconds(5);
    store(&mut app, |store| {
        store.save_work_items(&[affected]).unwrap()
    });
    news(&mut app, changed(&[6]));
    page(&mut app, "71");
    app.click("more-version");
    click_label(&mut app, "Delete…");
    click_label(
        &mut app,
        "Fix version of 4 work items, required: Remove Version 71",
    );
    click_label(&mut app, "Replace with Version 72");
    app.click("send");
    assert_eq!(gone(&fake), ("71".into(), to.clone(), None));
    // Its page is of no use any more.
    assert!(is_on_screen(&mut app, "releases"));

    choose(&mut app, "72", "Merge…");
    let about = "Jirst knows no work items with this version. Merging deletes Version 72. \
                 This can't be undone.";
    assert_eq!(label(&mut app, "about").unwrap(), about);
    press(&mut app, "escape");

    // The count is of all work that changes, and each kind has its own answer.
    app.click("open-71");
    app.click("to-releases");
    choose(&mut app, "71", "Merge…");
    let about = "5 work items in Version 71 get the other version. Merging deletes Version 71. \
                 This can't be undone.";
    assert_eq!(label(&mut app, "about").unwrap(), about);
    press(&mut app, "escape");
    choose(&mut app, "71", "Delete…");
    click_label(
        &mut app,
        "Affected version of 1 work item, required: Remove Version 71",
    );
    click_label(&mut app, "Replace with Version 72");
    app.click("send");
    assert_eq!(gone(&fake), ("71".into(), None, to));

    // Only those who may delete can merge and delete.
    store(&mut app, |store| {
        let may = May {
            manage_versions: false,
            administer_space: false,
            ..May::everything()
        };
        know(store, "1", Vec::new(), &may);
    });
    app.click("more-71");
    assert!(has_label(&mut app, "Archive"));
    assert!(!has_label(&mut app, "Merge…") && !has_label(&mut app, "Delete…"));

    // These stay in the menu, so Escape can still close it.
    press(&mut app, "end");
    press(&mut app, "escape");
    assert!(!has_label(&mut app, "Archive"));
}

#[gpui_kit::test]
fn kanban_release(cx: &mut TestAppContext) {
    let mut settings = settings("10");
    settings.sub_filter = Some("fixVersion in unreleasedVersions() OR fixVersion is EMPTY".into());
    let mut app = open_with(cx, settings);
    let fake = answers(&mut app, vec![Ok(None), Ok(Some("73".into()))]);
    assert!(is_on_screen(&mut app, "card-AB-3"));
    app.click("release");
    assert!(!has_label(&mut app, "Release Version 72…"));
    click_label(&mut app, "Release Version 71…");
    app.click("send");
    assert!(matches!(sent(&fake), SiteChange::Release { .. }));
    let mut all = versions();
    all[0].json["released"] = json!(true);
    save(&mut app, all);
    assert!(!is_on_screen(&mut app, "card-AB-3"));

    app.click("release");
    click_label(&mut app, "New version with 1 work item…");
    type_text(&mut app, "2.1");
    app.click("send");
    let SiteChange::ReleaseFinished {
        space,
        version,
        items,
        date,
    } = sent(&fake)
    else {
        panic!("not released");
    };
    let today = Local::now().date_naive();
    assert_eq!((&*space, &*version.name, items), ("1", "2.1", vec![5]));
    assert_eq!((date, version.release), (today, Some(today)));
}

/// Its work items can be unfinished after someone looked at them, so it starts again.
#[gpui_kit::test]
fn release_of_finished_work_is_not_kept(cx: &mut TestAppContext) {
    let mut app = open_with(cx, settings("10"));
    let items = vec![5];
    let fake = answers(&mut app, vec![Err(ChangeError::EditsFirst { items })]);
    app.click("release");
    click_label(&mut app, "New version with 1 work item…");
    type_text(&mut app, "2.1");
    app.click("send");
    assert!(matches!(sent(&fake), SiteChange::ReleaseFinished { .. }));
    click_label(&mut app, "Open AB-5 Work item 5");
    assert!(!is_on_screen(&mut app, "send") && !is_on_screen(&mut app, "go-on"));
}

#[gpui_kit::test]
fn boards_that_release_nothing(cx: &mut TestAppContext) {
    let mut scrum = settings("10");
    scrum.kind = BoardKind::Scrum;
    let mut app = open_with(cx, scrum);
    assert!(!is_on_screen(&mut app, "release"));
}

#[gpui_kit::test]
fn kanban_release_half(cx: &mut TestAppContext) {
    let mut app = open_with(cx, settings("10"));
    let change = SiteChange::ReleaseFinished {
        space: "1".into(),
        version: VersionForm {
            name: "2.1".into(),
            ..VersionForm::default()
        },
        items: vec![5],
        date: Local::now().date_naive(),
    };
    let row = store(&mut app, |store| {
        store.add_unfinished(&change, None).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    let text = |app: &mut TestApp, row: i64| {
        let line = SharedString::from(format!("releasing-{row}"));
        app.window(|window, _| Some(window.try_find(line)?.label()?.to_string()))
    };
    assert_eq!(text(&mut app, row).unwrap(), "Releasing 2.1…");
    assert!(!is_on_screen(&mut app, "release-anyway"));

    let stuck = Stuck::EditsRefused { items: vec![5] };
    let row = store(&mut app, |store| {
        store.drop_unfinished(row).unwrap();
        store.add_unfinished(&change, Some(&stuck)).unwrap()
    });
    app.restart();
    let half = "Version 2.1 isn't released yet. Jira refused a change to 1 work item:";
    assert_eq!(text(&mut app, row).unwrap(), half);
    assert!(is_on_screen(&mut app, "refused-AB-5"));
    // On the releases too.
    app.click("tab-releases");
    assert_eq!(text(&mut app, row).unwrap(), half);

    let fake = answers(&mut app, vec![Err(ChangeError::Offline), Ok(None)]);
    app.click("release-anyway");
    let first = row;
    assert_eq!(*fake.went_on.lock().unwrap(), [first]);
    // It didn't work, so it can be tried again.
    assert!(is_on_screen(&mut app, "release-anyway"));
    app.click("leave-unreleased");
    assert_eq!(text(&mut app, row), None);
    assert!(store(&mut app, |store| store
        .unfinished()
        .unwrap()
        .is_empty()));

    let row = store(&mut app, |store| {
        store.add_unfinished(&change, Some(&stuck)).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(text(&mut app, row).is_some());
    // As the change itself does.
    store(&mut app, |store| store.drop_unfinished(row).unwrap());
    app.click("release-anyway");
    assert_eq!(*fake.went_on.lock().unwrap(), [first, row]);
    assert_eq!(text(&mut app, row), None);
}

/// Someone releases or deletes the version itself, while its line waits for an answer.
#[gpui_kit::test]
fn nothing_left_to_release(cx: &mut TestAppContext) {
    let mut app = open_with(cx, settings("10"));
    let change = SiteChange::ReleaseFinished {
        space: "1".into(),
        version: VersionForm::default(),
        items: vec![5],
        date: Local::now().date_naive(),
    };
    let stuck = Stuck::EditsRefused { items: vec![5] };
    let mut released = versions();
    released[0].json["released"] = json!(true);
    for now in [released, versions().split_off(1)] {
        save(&mut app, versions());
        let row = store(&mut app, |store| {
            let row = store.add_unfinished(&change, Some(&stuck)).unwrap();
            store.set_made(row, "71").unwrap();
            row
        });
        let line = SharedString::from(format!("releasing-{row}"));
        news(&mut app, SyncEvent::ReferencesChanged);
        assert!(is_on_screen(&mut app, line.clone()));
        save(&mut app, now);
        assert!(!is_on_screen(&mut app, line));
        assert!(store(&mut app, |store| store
            .unfinished()
            .unwrap()
            .is_empty()));
    }
}

#[gpui_kit::test]
fn release_notes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let copied = |app: &mut TestApp| {
        let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
        copied.unwrap()
    };
    choose(&mut app, "71", "Copy release notes as Markdown");
    let browse = "https://example.atlassian.net/browse";
    let expected = format!(
        "# Alpha Version 71\n\n## Story\n\n- [AB-3]({browse}/AB-3) Work item 3\n\
         - [AB-4]({browse}/AB-4) Work item 4\n"
    );
    assert_eq!(copied(&mut app), expected);
    page(&mut app, "71");
    app.click("release-notes");
    click_label(&mut app, "Copy release notes as HTML");
    let link = format!("<li><a href=\"{browse}/AB-3\">AB-3</a> Work item 3</li>");
    assert!(copied(&mut app).contains(&link));
}

#[gpui_kit::test]
fn releases_tab(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.restart();
    assert_eq!(rows(&mut app).len(), 2);
    // A space that turned them off, as team-managed ones have at first.
    for features in [&["-jsw.classic.releases"][..], &[]] {
        store(&mut app, |store| store.set_features("1", features).unwrap());
        app.sync_says(SyncEvent::ReferencesChanged);
        assert!(!is_on_screen(&mut app, "tab-releases"));
    }
    store(&mut app, |store| {
        store.set_features("1", &["jsw.agility.releases"]).unwrap();
        let mut boards = store.references(RefKind::Board).unwrap();
        boards[0].json = json!({"id": 10});
        store.replace_references(RefKind::Board, &boards).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    assert!(!is_on_screen(&mut app, "tab-releases"));
}

/// Only the rows in the window are drawn, and the keyboard gets to all of them.
#[gpui_kit::test]
fn thousands_of_versions(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let many = (1..=3000).map(|id| version(&id.to_string(), json!({})));
    save(&mut app, many.collect());
    let drawn = rows(&mut app);
    assert!((5..100).contains(&drawn.len()), "{}", drawn.len());
    assert!(drawn[0].starts_with("Version 1,"));

    let far = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-48. * 1000.)));
    app.window(|window, cx| window.scroll("versions", far, cx));
    app.settle();
    assert!(!is_on_screen(&mut app, "version-1"));
    click_label(&mut app, "Search versions");
    type_text(&mut app, "version 2999");
    assert_eq!(rows(&mut app).len(), 1);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    assert!(is_on_screen(&mut app, "version-1"));

    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let view = view.downcast::<Releases>().ok().unwrap();
        view.read(cx).row_focus.clone().focus(window, cx);
    });
    press(&mut app, "end");
    assert!(is_on_screen(&mut app, "version-3000"));
    press(&mut app, "up");
    press(&mut app, "enter");
    assert_eq!(label(&mut app, "version-title").unwrap(), "Version 2999");
}

/// The keyboard stays on its version when that moves, or when sync brings one above it.
#[gpui_kit::test]
fn cursor_stays_on_its_version(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let many = |from: usize| (from..=300).map(|id| version(&id.to_string(), json!({})));
    save(&mut app, many(2).collect());
    let _fake = answers(&mut app, vec![Ok(None)]);
    let at = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            let view = shell.screens.view().unwrap();
            let view = view.downcast::<Releases>().ok().unwrap();
            let list = view.read(cx);
            (
                list.cursor,
                list.version_at(list.cursor).unwrap().id.clone(),
            )
        })
    };
    let far = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-48. * 100.)));
    app.window(|window, cx| window.scroll("versions", far, cx));
    app.settle();
    // The first row in the window goes up, out of it.
    choose(&mut app, "102", "Move up");
    assert_eq!(at(&mut app).1, "102");
    assert!(is_on_screen(&mut app, "version-102"));

    let (was, _) = at(&mut app);
    // More than fit in the window, above it.
    let above = (1000..1100).map(|id| version(&id.to_string(), json!({})));
    save(&mut app, above.chain(many(2)).collect());
    // Jira didn't really move it.
    assert_eq!(at(&mut app), (200, "102".into()), "{was}");
    assert!(is_on_screen(&mut app, "version-102"));
}

/// They are read once, until sync brings others. The numbers follow the work items.
#[gpui_kit::test]
fn versions_are_kept(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all = |app: &mut TestApp| with(app, |shell, _, cx| shell.versions("1", cx));
    let first = all(&mut app);
    app.click("tab-releases");
    assert!(Rc::ptr_eq(&first, &all(&mut app)));

    let mut finished = item(1, DONE, fixed("71"));
    finished.updated += chrono::TimeDelta::seconds(5);
    store(&mut app, |store| {
        store.save_work_items(&[finished]).unwrap()
    });
    news(&mut app, changed(&[1]));
    assert_eq!(all(&mut app)[0].counts, [0, 1, 3]);

    save(&mut app, versions().split_off(1));
    let ids: Vec<_> = all(&mut app).iter().map(|it| it.id.clone()).collect();
    assert_eq!(ids, ["72", "70", "69"]);
    assert!(with(&mut app, |shell, _, cx| shell.versions("2", cx)).is_empty());
}
