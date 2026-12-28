use serde_json::json;

use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, FakeWiki, OTHER_ID},
    wiki::{Asked, WikiAsk},
};

const BULK: &str = "POST /wiki/api/v2/users-bulk";

fn names_in(found: &Found<Profile>) -> Vec<&str> {
    found.all.iter().map(|it| &*it.name).collect()
}

#[test]
fn person_with_everything() {
    let wiki = FakeWiki::start();
    let kim = profile(&wiki.client(), OTHER_ID).unwrap();
    assert_eq!(kim.name, "Kim Kindly");
    assert_eq!(kim.email.as_deref(), Some("kim@example.com"));
    assert_eq!(kim.zone, Some(chrono_tz::Europe::Amsterdam));
    assert_eq!((kim.standing, kim.is_app), (Standing::Active, false));
}

#[test]
fn person_without_email() {
    let wiki = FakeWiki::start();
    let one = json!({"accountId": "x", "displayName": "Bo", "email": "", "timeZone": null,
        "accountType": "atlassian", "accountStatus": "inactive", "personalSpaceId": "12"});
    wiki.answer_with(BULK, 200, json!({"results": [one]}));
    let it = profile(&wiki.client(), "x").unwrap();
    assert_eq!((it.email, it.zone, it.space), (None, None, Some(12)));
    assert_eq!(it.standing, Standing::Inactive);
}

/// Confluence leaves out an account that is gone, or says that it is closed.
#[test]
fn former_user() {
    let wiki = FakeWiki::start();
    let client = wiki.client();
    let gone = profile(&client, "nobody").unwrap();
    assert_eq!((&*gone.name, gone.standing), (FORMER, Standing::Missing));
    let ids = ["nobody".to_string(), OTHER_ID.to_string()];
    let all = accounts(&client, &ids).unwrap().into_iter();
    let mut all: Vec<_> = all.map(|it| (it.id, it.name)).collect();
    all.sort();
    let named = |id: &str, name: &str| (id.to_string(), name.to_string());
    let mut wanted = vec![named(OTHER_ID, "Kim Kindly"), named("nobody", FORMER)];
    wanted.sort();
    assert_eq!(all, wanted);

    let closed = json!({"accountId": "x", "displayName": "Bo", "email": "bo@example.com",
        "accountStatus": "closed"});
    wiki.answer_with(BULK, 200, json!({"results": [closed]}));
    let it = profile(&client, "x").unwrap();
    assert_eq!((&*it.name, it.email), (FORMER, None));
    assert_eq!(it.standing, Standing::Former);
}

#[test]
fn accounts_of_every_kind() {
    let wiki = FakeWiki::start();
    let all = json!([
        {"accountId": "a", "displayName": "Chat", "accountType": "app"},
        {"accountId": "b", "displayName": "", "publicName": null},
        {"accountId": "c", "displayName": "Bo", "accountStatus": "closed"},
    ]);
    wiki.answer_with(BULK, 200, json!({"results": all}));
    let ids = ["a", "b", "c", "d"].map(String::from);
    let found = accounts(&wiki.client(), &ids).unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|it| (&*it.id, &*it.name, it.is_app, it.is_missing))
        .collect();
    // "b" is there and has no name, so nothing may take the place of the one we know.
    let wanted = [
        ("a", "Chat", true, false),
        ("c", FORMER, false, false),
        ("d", FORMER, false, true),
    ];
    assert_eq!(found, wanted);
}

/// Otherwise everyone would become a former user.
#[test]
fn dead_login_is_no_former_user() {
    let wiki = FakeWiki::start();
    let account = wiki.client().myself().unwrap();
    let ask = WikiAsk::new(wiki.client(), &account);
    wiki.sign_out();
    assert_eq!(ask.ask(|it| profile(it, OTHER_ID)), Err(Asked::SignIn));
    let ids = [OTHER_ID.to_string()];
    assert_eq!(ask.ask(|it| accounts(it, &ids)), Err(Asked::SignIn));
}

#[test]
fn search_by_name() {
    let wiki = FakeWiki::start();
    let client = wiki.client();
    // Without the app.
    let all = search(&client, "", None).unwrap();
    assert_eq!(names_in(&all), ["Sam Sample", "Kim Kindly"]);
    assert_eq!(
        names_in(&search(&client, " kim ", None).unwrap()),
        ["Kim Kindly"]
    );
    let odd = search(&client, r#"a" or type = "user\"#, None).unwrap();
    assert!(odd.all.is_empty() && odd.next.is_none());
}

#[test]
fn groups_and_members() {
    let wiki = FakeWiki::start();
    let client = wiki.client();
    let names =
        |found: Vec<Group>| -> Vec<String> { found.into_iter().map(|it| it.name).collect() };
    let all = groups(&client, "", None).unwrap();
    assert_eq!(names(all.all), ["people", "nobody", "secret people"]);
    let some = groups(&client, "people", None).unwrap();
    assert_eq!(names(some.all), ["people", "secret people"]);
    assert_eq!(names(groups_of(&client, ACCOUNT_ID).unwrap()), ["people"]);
    let inside = members(&client, "g-1", None).unwrap();
    assert_eq!(names_in(&inside), ["Sam Sample", "Kim Kindly"]);
    // Empty isn't the same as gone.
    assert!(members(&client, "g-2", None).unwrap().all.is_empty());
    assert!(matches!(
        members(&client, "g-9", None),
        Err(ApiError::NotFound)
    ));
}

#[test]
fn group_you_may_not_see() {
    let wiki = FakeWiki::start();
    let account = wiki.client().myself().unwrap();
    let ask = WikiAsk::new(wiki.client(), &account);
    assert_eq!(
        ask.ask(|it| members(it, "g-3", None)),
        Err(Asked::NotAllowed)
    );
}

#[test]
fn who_left() {
    let wiki = FakeWiki::start();
    let all = [ACCOUNT_ID, OTHER_ID, "70121:gone"].map(String::from);
    assert_eq!(left(&wiki.client(), &all).unwrap(), ["70121:gone"]);
    // A closed account is still in the answer. Without a status nobody knows.
    let of = |id: &str, status: Value| json!({"accountId": id, "accountStatus": status});
    let answer = json!({"results": [of(ACCOUNT_ID, json!("closed")), of(OTHER_ID, Value::Null)]});
    wiki.answer_with("POST /wiki/api/v2/users-bulk", 200, answer);
    assert_eq!(left(&wiki.client(), &all[..2]).unwrap(), [ACCOUNT_ID]);
    let answer = json!({"results": [
        of(ACCOUNT_ID, json!("unknown")),
        of(OTHER_ID, json!("inactive")),
    ]});
    wiki.answer_with("POST /wiki/api/v2/users-bulk", 200, answer);
    assert_eq!(left(&wiki.client(), &all[..2]).unwrap(), [OTHER_ID]);
}
