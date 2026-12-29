//! Watching, voting, sharing, and the development of a work item.

use jirst_core::{
    development::{PullRequest, PullRequestState},
    forms::May,
};

use super::{
    link::{begin, wait},
    many::{menu_items, select},
    remove::{allow, menu, says},
    *,
};

const ME: &str = "70121:sam";

fn someone(id: &str, name: &str) -> Person {
    Person {
        id: id.into(),
        name: name.into(),
        email: None,
    }
}

/// Work items 1 and 2 with these fields, and 1 in the panel. Kim and Lee watch and voted.
fn opened(cx: &mut TestAppContext, fields: Value) -> (TestApp<'_>, Arc<Fake>) {
    let mut fields = fields;
    fields["status"] = status(TO_DO).json;
    let items = (1..=2).map(|id| item(id, TO_DO, fields.clone()));
    let mut app = begin(cx, items.collect());
    // Sync does this.
    store(&mut app, |store| store.set_setting("me.id", ME).unwrap());
    let two = || Mutex::new(Some(vec![someone("kim", "Kim"), someone("lee", "Lee")]));
    let fake = Fake {
        people: Mutex::new(vec![someone("zed", "Zed"), someone("kim", "Kim")]),
        watchers: two(),
        voters: two(),
        ..Fake::default()
    };
    let fake = jira(&mut app, fake);
    app.click("card-AB-1");
    wait(&mut app);
    (app, fake)
}

fn watched(count: u64, by_me: bool) -> Value {
    json!({"watches": {"watchCount": count, "isWatching": by_me}})
}

/// Who is in the list that floats.
fn people(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.find_all_by_role(Role::ListItem).into_iter();
        let all = all.filter(|it| it.path().iter().any(|id| id.to_string() == "people"));
        all.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn changes(app: &mut TestApp) -> Vec<Change> {
    let all = edits(app).into_iter();
    all.map(|it| it.change).collect()
}

fn said(app: &mut TestApp) -> String {
    with(app, |shell, _, _| shell.last_said())
}

/// Turns something off for the whole site, as sync does.
fn turn_off(app: &mut TestApp, what: &str) {
    store(app, |store| store.set_setting(what, "false").unwrap());
    news(app, SyncEvent::ReferencesChanged);
}

#[gpui_kit::test]
fn watch(cx: &mut TestAppContext) {
    let (mut app, _) = opened(cx, watched(2, false));
    let me = with(&mut app, |shell, _, _| shell.me());
    assert_eq!(me.id, ME);
    assert!(has_label(&mut app, "Watchers: 2 people watch this"));
    press(&mut app, "w");
    assert!(has_label(&mut app, "Watchers: you and 2 more watch this"));
    let on = Change::Watch {
        person: me.clone(),
        on: true,
    };
    assert_eq!(changes(&mut app), [on]);
    // Taken back before Jira heard of it.
    press(&mut app, "w");
    assert!(has_label(&mut app, "Watchers: 2 people watch this"));

    app.click("watchers");
    wait(&mut app);
    assert_eq!(people(&mut app), ["Kim", "Lee"]);
    click_label(&mut app, "Start watching");
    assert_eq!(people(&mut app), ["Kim", "Lee", &*me.name]);
    app.click("remove-kim");
    assert_eq!(people(&mut app), ["Lee", &*me.name]);
    // The keyboard is on the next one, and not on your own switch.
    press(&mut app, "enter");
    assert_eq!(people(&mut app), [&*me.name]);
    let kim = Change::Watch {
        person: someone("kim", "Kim"),
        on: false,
    };
    assert!(changes(&mut app).contains(&kim));

    // Those who watch aren't a choice.
    app.click("add-watchers");
    wait(&mut app);
    app.wait(assignee::REST);
    assert_eq!(rows(&mut app), ["Zed", "Kim"]);
    type_text(&mut app, "zed");
    app.wait(assignee::REST);
    press(&mut app, "enter");
    wait(&mut app);
    // It is in the list right away, whatever Jira still says.
    let now = people(&mut app);
    assert!(now.contains(&"Zed".to_string()) && !now.contains(&"Kim".to_string()));
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "add-watchers") && is_on_screen(&mut app, "floating"));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "floating"));
    // The eye closes what it opened.
    app.click("watchers");
    wait(&mut app);
    assert!(is_on_screen(&mut app, "floating"));
    app.click("watchers");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "floating"));

    // Several at once.
    select(&mut app, &[1, 2]);
    press(&mut app, "w");
    let mine = changes(&mut app).into_iter();
    let mine =
        mine.filter(|it| matches!(it, Change::Watch { person, on: true } if person.id == ME));
    assert_eq!(mine.count(), 2);
}

#[gpui_kit::test]
fn watch_without_permissions(cx: &mut TestAppContext) {
    let (mut app, fake) = opened(cx, watched(2, true));
    let may = May {
        manage_watchers: false,
        ..May::everything()
    };
    allow(&mut app, may);
    app.click("watchers");
    wait(&mut app);
    assert_eq!(people(&mut app), ["Kim", "Lee"]);
    assert!(!is_on_screen(&mut app, "remove-kim") && !is_on_screen(&mut app, "add-watchers"));
    press(&mut app, "escape");

    let may = May {
        manage_watchers: false,
        see_watchers: false,
        ..May::everything()
    };
    allow(&mut app, may);
    app.click("watchers");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "people"));
    assert!(has_label(&mut app, "Stop watching"));
    press(&mut app, "escape");

    // Without a connection it says so, and watching still works.
    allow(&mut app, May::everything());
    *fake.watchers.lock().unwrap() = None;
    app.click("watchers");
    wait(&mut app);
    assert!(says(&mut app, &why(&ApiError::Offline)));
    click_label(&mut app, "Stop watching");
    assert!(has_label(&mut app, "Start watching"));
}

/// The narrowest panel with the most that can be at its top.
#[gpui_kit::test]
fn fits_when_narrow(cx: &mut TestAppContext) {
    let mut fields = watched(12, true);
    fields["parent"] = json!({"id": "2", "key": "AB-2222", "fields": {"summary": "Above"}});
    let (mut app, _) = opened(cx, fields);
    let wide = is_on_screen(&mut app, "share-item");
    store(&mut app, |store| {
        store.set_setting("app.panel_width", "340").unwrap();
    });
    app.restart();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("card-AB-1");
    wait(&mut app);
    let narrow = is_on_screen(&mut app, "share-item");
    assert!(wide && !narrow && menu(&mut app, 1).contains(&"Share".to_string()));
    app.window(|window, _| {
        let panel = window.find("panel").bounds();
        let (key, eye) = (
            window.within("panel").find("key").bounds(),
            window.find("watchers").bounds(),
        );
        assert!(window.find("close-panel").bounds().right() <= panel.right());
        assert!(window.find("parent").bounds().left() >= panel.left());
        assert!(key.right() <= eye.left());
    });
}

#[gpui_kit::test]
fn many_watchers(cx: &mut TestAppContext) {
    let (mut app, fake) = opened(cx, watched(12, false));
    let all = (0..12).map(|at| someone(&format!("p{at}"), &format!("Person {at}")));
    *fake.watchers.lock().unwrap() = Some(all.collect());
    app.click("watchers");
    wait(&mut app);
    let place = |app: &mut TestApp| {
        app.window(|window, _| {
            let (list, first) = (window.find("people").bounds(), window.find("p0").bounds());
            let rows = f32::from(list.size.height) / f32::from(first.size.height);
            (rows, first.top())
        })
    };
    let (rows, before) = place(&mut app);
    assert_eq!(rows, 8.5);
    press(&mut app, "down");
    assert!(place(&mut app).1 < before);

    // With the keyboard on a cross, it goes to another one, which comes into view.
    press(&mut app, "home");
    app.click("remove-p0");
    press(&mut app, "end");
    app.window(|window, _| {
        let (list, last) = (window.find("people").bounds(), window.find("p11").bounds());
        assert!(last.bottom() <= list.bottom() + gpui_kit::px(1.));
    });
    press(&mut app, "enter");
    let now = people(&mut app);
    assert_eq!(now.len(), 10);
    assert!(now.contains(&"Person 1".to_string()) && !now.contains(&"Person 11".to_string()));
}

/// Jira still has them, so the list does too.
#[gpui_kit::test]
fn refused_watcher(cx: &mut TestAppContext) {
    let (mut app, _) = opened(cx, watched(2, false));
    app.click("watchers");
    wait(&mut app);
    app.click("remove-kim");
    assert_eq!(people(&mut app), ["Lee"]);
    let id = edits(&mut app)[0].id;
    let reason = "No".to_string();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    assert_eq!(people(&mut app), ["Kim", "Lee"]);
}

#[gpui_kit::test]
fn vote(cx: &mut TestAppContext) {
    let votes = json!({"votes": {"votes": 2, "hasVoted": false}});
    let (mut app, _) = opened(cx, votes);
    let all = menu(&mut app, 1);
    assert!(all.contains(&"Add vote, 2 votes".to_string()), "{all:?}");
    assert!(all.contains(&"Show voters".to_string()));
    click_label(&mut app, "Add vote, 2 votes");
    assert_eq!(changes(&mut app), [Change::Vote { on: true }]);
    assert!(menu(&mut app, 1).contains(&"Remove vote, 3 votes".to_string()));
    click_label(&mut app, "Show voters");
    wait(&mut app);
    let me = with(&mut app, |shell, _, _| shell.me().name);
    assert_eq!(people(&mut app), ["Kim", "Lee", &*me]);
    assert!(!is_on_screen(&mut app, "remove-kim"));
    press(&mut app, "escape");

    let may = May {
        see_watchers: false,
        ..May::everything()
    };
    allow(&mut app, may);
    assert!(!menu(&mut app, 1).contains(&"Show voters".to_string()));
}

/// Jira refuses to change the votes of a resolved one.
#[gpui_kit::test]
fn no_vote_when_resolved(cx: &mut TestAppContext) {
    let fields = json!({"votes": {"votes": 1, "hasVoted": true}, "resolution": {"id": "1"}});
    let (mut app, _) = opened(cx, fields);
    let all = menu(&mut app, 1);
    assert!(!all.iter().any(|it| it.contains(" vote,")), "{all:?}");
    assert!(all.contains(&"Show voters, 1 vote".to_string()));
}

#[gpui_kit::test]
fn off_for_the_site(cx: &mut TestAppContext) {
    let mut fields = watched(2, false);
    fields["votes"] = json!({"votes": 2, "hasVoted": false});
    let (mut app, _) = opened(cx, fields);
    turn_off(&mut app, "site.watches");
    assert!(!is_on_screen(&mut app, "watchers"));
    let all = menu(&mut app, 1);
    assert!(!all.contains(&"Watch".to_string()));
    assert!(all.contains(&"Add vote, 2 votes".to_string()));
    press(&mut app, "escape");
    press(&mut app, "w");
    assert_eq!(said(&mut app), "Watching is turned off on this site");
    turn_off(&mut app, "site.votes");
    let all = menu(&mut app, 1);
    assert!(!all.iter().any(|it| it.contains("vote")), "{all:?}");
    press(&mut app, "escape");
    select(&mut app, &[1, 2]);
    press(&mut app, "shift-f10");
    assert!(!menu_items(&mut app).contains(&"Watch".to_string()));
    assert!(edits(&mut app).is_empty());
}

/// Opens the dialog and chooses these people.
fn share_with(app: &mut TestApp, names: &[&str]) {
    app.click("share-item");
    wait(app);
    press(app, "enter");
    wait(app);
    for name in names {
        type_text(app, name);
        app.wait(std::time::Duration::from_millis(300));
        press(app, "enter");
        wait(app);
    }
    if !names.is_empty() {
        press(app, "enter");
        wait(app);
    }
}

#[gpui_kit::test]
fn share(cx: &mut TestAppContext) {
    let (mut app, fake) = opened(cx, json!({}));
    app.click("share-item");
    wait(&mut app);
    assert!(says(&mut app, "Only people who use this site can get this"));
    app.click("copy-shared-link");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert!(copied.unwrap().ends_with("/browse/AB-1"));
    // Nobody is chosen.
    app.click("send-share");
    assert!(says(&mut app, "Choose who gets it") && edits(&mut app).is_empty());
    press(&mut app, "escape");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "send-share"));

    // Jira refuses to send it to yourself, so that is no choice.
    let me = with(&mut app, |shell, _, _| shell.me());
    fake.people.lock().unwrap().push(me.clone());
    app.click("share-item");
    wait(&mut app);
    press(&mut app, "enter");
    wait(&mut app);
    app.wait(assignee::REST);
    assert_eq!(rows(&mut app), ["Zed", "Kim"]);
    press(&mut app, "escape");
    press(&mut app, "escape");
    wait(&mut app);

    share_with(&mut app, &["zed", "kim"]);
    click_label(&mut app, "Message");
    type_text(&mut app, "<b>Look</b>");
    press(&mut app, "secondary-enter");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "send-share"));
    let to = vec![someone("zed", "Zed"), someone("kim", "Kim")];
    let note = "<b>Look</b>".to_string();
    assert_eq!(changes(&mut app), [Change::Share { to, note }]);
    // Nobody has it yet.
    assert_eq!(said(&mut app), "");
    let id = edits(&mut app)[0].id;
    set(&mut app, id, EditState::Sending, false, None);
    assert_eq!(said(&mut app), "");
    set(&mut app, id, EditState::Sent, false, None);
    assert_eq!(said(&mut app), "Sent to 2 people");
}

#[gpui_kit::test]
fn share_unsure(cx: &mut TestAppContext) {
    let (mut app, _) = opened(cx, json!({}));
    share_with(&mut app, &["zed"]);
    app.click("send-share");
    wait(&mut app);
    let id = edits(&mut app)[0].id;
    set(&mut app, id, EditState::Unsure, true, None);
    // The panel says it too.
    assert!(says(&mut app, "Jirst doesn't know if this was sent"));
    assert!(has_label(&mut app, "Don't send: AB-1"));
    click_label(&mut app, "Send again: AB-1");
    assert_eq!(edits(&mut app)[0].state, EditState::Waiting);
    set(&mut app, id, EditState::Unsure, true, None);
    click_label(&mut app, "Don't send: AB-1");
    // That isn't the same as sent.
    assert!(edits(&mut app).is_empty());
    assert_eq!(said(&mut app), "");
}

#[gpui_kit::test]
fn half_written_message(cx: &mut TestAppContext) {
    let (mut app, _) = opened(cx, json!({}));
    share_with(&mut app, &["zed"]);
    press(&mut app, "escape");
    wait(&mut app);
    assert!(says(&mut app, "Discard what you filled in?"));
    assert!(is_on_screen(&mut app, "send-share"));
}

fn develops(app: &mut TestApp, value: Value) {
    let custom = "com.atlassian.jira.plugins.jira-development-integration-plugin:devsummarycf";
    store(app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.retain(|it| it.id != "customfield_9");
        all.push(Reference {
            kind: RefKind::Field,
            id: "customfield_9".into(),
            name: "development".into(),
            json: json!({"id": "customfield_9", "name": "development", "clauseNames": ["x"],
                "schema": {"custom": custom}}),
        });
        store.replace_references(RefKind::Field, &all).unwrap();
        let mut item = item(1, TO_DO, json!({"customfield_9": value}));
        item.updated = Utc::now() + TimeDelta::seconds(5);
        store.save_work_items(&[item]).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
    news(app, changed(&[1]));
    wait(app);
}

#[gpui_kit::test]
fn development_section(cx: &mut TestAppContext) {
    let (mut app, _) = opened(cx, json!({}));
    let zero = "{pullrequest={dataType=pullrequest, state=OPEN, stateCount=0}}";
    for nothing in [json!(null), json!("{}"), json!(""), json!(zero)] {
        develops(&mut app, nothing);
        assert!(!has_label(&mut app, "Development"));
    }
    let summary = json!({
        "pullrequest": {"overall": {"count": 2, "state": "MERGED"}},
        "branch": {"overall": {"count": 1}},
        "build": {"overall": {"count": 2, "failedBuildCount": 1}},
    });
    let all = json!({"cachedValue": {"summary": summary}});
    let short = "{pullrequest={dataType=pullrequest, state=MERGED, stateCount=2}, json=";
    let known = json!(format!("{short}{all}}}"));
    develops(&mut app, known.clone());
    assert!(has_label(&mut app, "Development"));
    for text in ["2 pull requests, merged", "1 branch", "A build failed"] {
        assert!(says(&mut app, text), "{text}");
    }
    assert!(!says(&mut app, "commit"));
    click_label(&mut app, "1 branch, opens in the browser");
    assert!(app.cx.opened_url().unwrap().ends_with("/browse/AB-1"));

    develops(&mut app, json!("{something={new=1}}"));
    let line = app.window(|window, _| {
        let line = window.find(("development", 0usize));
        line.label().map(ToString::to_string)
    });
    assert_eq!(line.as_deref(), Some("Open in browser"));

    let may = May {
        see_development: false,
        ..May::everything()
    };
    allow(&mut app, may);
    develops(&mut app, known);
    assert!(!has_label(&mut app, "Development"));
    assert!(!menu(&mut app, 1).contains(&"Copy git command".to_string()));
}

#[gpui_kit::test]
fn a_pull_request_opens_its_own_page(cx: &mut TestAppContext) {
    let (mut app, fake) = opened(cx, json!({}));
    let one = PullRequest {
        name: "Add the preview".into(),
        url: "https://example.com/pull/4".into(),
        state: Some(PullRequestState::Open),
        is_draft: false,
    };
    *fake.pull_requests.lock().unwrap() = Some(vec![one]);
    let panel = app.shell().read_with(app.cx, |it, _| it.panel().clone());
    let to_ask: Arc<dyn Questions> = fake.clone();
    panel.update(app.cx, |panel, _| panel.questions = Some(to_ask));
    let summary = "{pullrequest={dataType=pullrequest, state=OPEN, stateCount=1}}";
    develops(&mut app, json!(summary));
    let of_jira = "1 pull request, open, opens in the browser";
    assert!(!has_label(&mut app, of_jira));
    click_label(&mut app, "Add the preview, open, opens in the browser");
    assert_eq!(app.cx.opened_url().unwrap(), "https://example.com/pull/4");
}

#[gpui_kit::test]
fn git_command(cx: &mut TestAppContext) {
    let (mut app, _) = opened(cx, json!({"summary": "Quote preview"}));
    menu(&mut app, 1);
    click_label(&mut app, "Copy git command");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.unwrap(), "git checkout -b AB-1-quote-preview");
}
