use super::*;
use crate::{
    fake_wiki::OTHER_ID,
    wiki::{
        Access, Allowed, Kind, Lock, Principal, Restrictions, calls::restrictions::of,
        sync::WikiEvent,
    },
};

fn person(id: &str, may_edit: bool) -> Allowed {
    Allowed {
        who: Principal::Person(id.into()),
        may_edit,
    }
}

fn group(id: &str, may_edit: bool) -> Allowed {
    Allowed {
        who: Principal::Group(id.into()),
        may_edit,
    }
}

fn only(access: Access, all: &[Allowed]) -> Restrictions {
    Restrictions {
        access,
        all: all.to_vec(),
    }
}

impl Page {
    fn there(&self) -> Restrictions {
        of(&self.it.wiki.client(), Kind::Page, self.id).unwrap()
    }

    fn on_the_list(&self) -> Vec<(String, bool)> {
        let all = self.there().all.into_iter();
        let mut all: Vec<_> = all.map(|it| (it.who.key(), it.may_edit)).collect();
        all.sort();
        all
    }

    /// Opens the dialog, and chooses this.
    fn restrict(&mut self, to: &Restrictions) -> Result<Undo, NotNow> {
        let from = self.there();
        self.restrict_from(&from, to, false)
    }

    fn restrict_from(
        &mut self,
        asked: &Restrictions,
        to: &Restrictions,
        locks_out: bool,
    ) -> Result<Undo, NotNow> {
        let (id, now) = (self.id, self.now());
        let from = self.store().restrictions_now(id, asked.clone()).unwrap();
        let both = (&from, to);
        self.store()
            .restrict(id, both, ACCOUNT_ID, locks_out, now)
            .unwrap()
    }

    fn lock(&self) -> Lock {
        let tree = self.it.store().tree(self.it.space).unwrap();
        tree.rows.iter().find(|it| it.id == self.id).unwrap().lock
    }

    /// The requests that changed something, without the site.
    fn changes(&self) -> Vec<String> {
        let all = self.it.wiki.requests().into_iter();
        let all = all.filter(|it| !it.starts_with("GET"));
        let own = format!("/wiki/api/v2/pages/{}", self.id);
        all.map(|it| it.replace(&own, "")).collect()
    }
}

fn paid(paragraphs: &[&str]) -> Page {
    let p = page(paragraphs);
    p.it.wiki.plan(Plan::Paid);
    p
}

fn me(may_edit: bool) -> Allowed {
    person(ACCOUNT_ID, may_edit)
}

fn kim(may_edit: bool) -> Allowed {
    person(OTHER_ID, may_edit)
}

#[test]
fn restricted_before_public() {
    let to = only(Access::Nothing, &[me(true), kim(false)]);
    for plan in [Plan::Paid, Plan::Free] {
        let it = setup();
        it.wiki.plan(plan);
        let text = json!({"representation": "atlas_doc_format", "value": doc(&["a"]).to_string()});
        let body = json!({"spaceId": it.space.to_string(), "status": "draft", "title": "New",
            "body": text});
        let (_, answer) = it.wiki.send("POST /wiki/api/v2/pages", body);
        let id = answer["id"].as_str().unwrap().parse().unwrap();
        let mut p = Page::of(it, id);
        p.it.look_open(id);
        let _ = p.restrict(&to).unwrap();
        p.put(&["a", "secret"]);
        p.it.wiki.forget_requests();
        p.send();
        let status = p.on_site()["status"].clone();
        if plan == Plan::Paid {
            assert_eq!(
                p.changes(),
                ["POST /permissions", "PUT /restriction-state", "PUT "]
            );
            assert_eq!((p.states(), status), (vec![], "current".into()));
            assert_eq!(p.there(), to);
            continue;
        }
        let refused = WikiState::Refused(Why::CantRestrict);
        assert_eq!(p.states(), [refused, WikiState::Waiting]);
        assert_eq!(status, "draft");

        // Another restriction keeps the place in front of the publish.
        let _ = p.restrict(&only(Access::Nothing, &[me(true)])).unwrap();
        p.send();
        assert_eq!(
            (p.states().len(), &p.on_site()["status"]),
            (2, &json!("draft"))
        );
        // Without any, the words go back into the draft.
        let edit = p.store().edits().unwrap()[0].id;
        p.store().drop_edit(edit).unwrap().unwrap();
        p.send();
        assert_eq!(
            (p.states(), &p.on_site()["status"]),
            (vec![], &json!("draft"))
        );
        assert_eq!(p.draft_words().unwrap(), ["a", "secret"]);
    }
}

/// Undoing a restriction that was refused doesn't publish what waited for it either.
#[test]
fn undo_before_public() {
    let mut p = page(&["a"]);
    let undo = p.restrict(&only(Access::Nothing, &[me(true)])).unwrap();
    p.put(&["a", "secret"]);
    p.send();
    assert_eq!(p.states()[0], WikiState::Refused(Why::CantRestrict));
    let _ = p.undo(&undo);
    p.finish();
    assert_eq!((p.states(), p.site()), (vec![], vec!["a".to_string()]));
    assert_eq!(p.draft_words().unwrap(), ["a", "secret"]);
}

/// The same for a page that was restricted a bit already, and before anything went out.
#[test]
fn undo_that_shows_it_to_more_people() {
    let secret = only(Access::Nothing, &[me(true)]);
    let starts = [
        None,
        Some(only(Access::OnlySee, &[me(true)])),
        Some(only(Access::Nothing, &[me(true), kim(false)])),
    ];
    for start in &starts {
        for is_refused in [true, false] {
            let mut p = paid(&["a"]);
            if let Some(start) = start {
                let _ = p.restrict(start).unwrap();
                p.send();
            }
            let undo = p.restrict(&secret).unwrap();
            p.put(&["a", "secret"]);
            if is_refused {
                p.it.wiki.plan(Plan::Free);
                p.send();
                assert_eq!(p.states()[0], WikiState::Refused(Why::CantRestrict));
                p.it.wiki.plan(Plan::Paid);
            }
            let _ = p.undo(&undo);
            p.finish();
            assert_eq!(
                (p.states(), p.site()),
                (vec![], vec!["a".to_string()]),
                "{start:?} {is_refused}"
            );
            assert_eq!(p.draft_words().unwrap(), ["a", "secret"]);
        }
    }
}

/// The same when Confluence may have the restriction, or has it, and not the text.
#[test]
fn undo_after_it_went_out() {
    let secret = only(Access::Nothing, &[me(true)]);
    for is_lost in [true, false] {
        let mut p = paid(&["a"]);
        let undo = p.restrict(&secret).unwrap();
        let edit = p.put(&["a", "secret"]);
        if is_lost {
            p.it.wiki.trouble(Trouble::LoseAfter);
            p.send();
            assert_eq!(p.states(), [WikiState::Sending, WikiState::Waiting]);
        } else {
            // Kim has changes in the browser, so the text waits for an answer about those.
            let line = format!("PUT /wiki/api/v2/pages/{}", p.id);
            let text = json!({"representation": "atlas_doc_format",
                "value": doc(&["a", "kim"]).to_string()});
            let body = json!({"id": p.id.to_string(), "status": "draft", "title": "Plan",
                "body": text, "version": {"number": 1}});
            assert_eq!(p.kim.send(&line, body).0, 200);
            p.send();
            assert_eq!(p.states(), [WikiState::Asks]);
        }
        let _ = p.undo(&undo);
        let now = p.now();
        let answer = crate::wiki::BrowserAnswer::Mine;
        p.store().answer_browser(edit, answer, now).unwrap();
        p.finish();
        assert_eq!((p.states(), p.site()), (vec![], vec!["a".to_string()]));
        assert_eq!(p.there().access, Access::Everyone);
        assert_eq!(p.draft_words().unwrap(), ["a", "secret"]);
    }
}

/// What was for everyone already, or for no more people than now, isn't held.
#[test]
fn undo_leaves_other_words_alone() {
    let mut p = paid(&["a"]);
    p.put(&["a", "public"]);
    let undo = p.restrict(&only(Access::Nothing, &[me(true)])).unwrap();
    let _ = p.undo(&undo);
    p.finish();
    assert_eq!((p.states(), p.site().len()), (vec![], 2));

    let _ = p
        .restrict(&only(Access::Nothing, &[me(true), kim(true)]))
        .unwrap();
    p.put(&["a", "public", "for two"]);
    let _ = p.restrict(&only(Access::Nothing, &[me(true)])).unwrap();
    p.finish();
    assert_eq!((p.states(), p.site().len()), (vec![], 3));
}

/// A new title is a secret too.
#[test]
fn undo_before_a_rename() {
    for is_undo in [true, false] {
        let mut p = page(&["a"]);
        let undo = p.restrict(&only(Access::Nothing, &[me(true)])).unwrap();
        let (id, now) = (p.id, p.now());
        p.store().rename(id, "Secret", now).unwrap();
        p.send();
        let edit = p.store().edits().unwrap()[0].id;
        match is_undo {
            true => {
                let _ = p.undo(&undo);
            }
            false => p.store().drop_edit(edit).unwrap().unwrap(),
        }
        p.finish();
        assert_eq!(p.title(), "Plan");
        assert!(matches!(p.states()[..], [WikiState::Refused(_)]));
        // The person looks at it, and wants it anyway.
        let edit = p.store().edits().unwrap()[0].id;
        p.store().retry(edit).unwrap();
        p.finish();
        assert_eq!((p.states(), p.title()), (vec![], "Secret".into()));
    }
}

/// Who closes a page is on the list first, also when they forgot themselves.
#[test]
fn closing_and_opening() {
    let mut p = paid(&["a"]);
    p.it.only(Part::Extras);
    // The list has nobody, as for a page that was made for me.
    let line = format!("DELETE /wiki/api/v2/pages/{}/permissions", p.id);
    p.it.wiki.send(&line, Value::Null);
    p.it.wiki.forget_requests();
    let undo = p.restrict(&only(Access::Nothing, &[kim(false)])).unwrap();
    assert_eq!(p.lock(), Lock::ForSeeing);
    p.it.wiki.forget_requests();
    p.send();
    assert_eq!(p.changes(), ["POST /permissions", "PUT /restriction-state"]);
    let list = |all: &[(&str, bool)]| -> Vec<(String, bool)> {
        let all = all.iter().map(|(id, edit)| (format!("user:{id}"), *edit));
        all.collect()
    };
    assert_eq!(
        p.on_the_list(),
        list(&[(OTHER_ID, false), (ACCOUNT_ID, true)])
    );
    // Search is behind, and doesn't open it again.
    p.it.wiki.search_lags(Duration::from_secs(20));
    p.it.only(Part::Extras);
    assert_eq!(p.lock(), Lock::ForSeeing);
    p.it.wiki.search_lags(Duration::ZERO);

    // The state opens before this person goes from the list.
    p.it.wiki.forget_requests();
    let _ = p.undo(&undo);
    assert_eq!(p.lock(), Lock::Open);
    p.send();
    let sent = p.changes();
    assert!(
        sent[0].starts_with("DELETE") && sent[0].contains(OTHER_ID),
        "{sent:?}"
    );
    assert_eq!(sent[1], "PUT /restriction-state");
    assert!(
        sent[2].starts_with("DELETE") && sent[2].contains(ACCOUNT_ID),
        "{sent:?}"
    );
    assert_eq!(
        (p.there().access, p.on_the_list()),
        (Access::Everyone, vec![])
    );
    p.it.forget_direct();
    p.it.only(Part::Extras);
    assert_eq!(p.lock(), Lock::Open);
}

#[test]
fn not_lock_yourself_out() {
    let mut p = paid(&["a"]);
    let shut = only(Access::OnlySee, &[kim(true)]);
    // On the list of an open page, and taken off it.
    assert_eq!(p.restrict(&shut), Err(NotNow::LocksYouOut));
    let _ = p
        .restrict(&only(Access::OnlySee, &[me(true), kim(true)]))
        .unwrap();
    p.send();
    for to in [&shut, &only(Access::OnlySee, &[me(false), kim(true)])] {
        assert_eq!(p.restrict(to), Err(NotNow::LocksYouOut));
    }
    // Perhaps this person is in that group. Confluence knows, and nothing is lost.
    let by_group = only(Access::OnlySee, &[kim(true), group("team", true)]);
    let _ = p.restrict(&by_group).unwrap();
    p.send();
    let refused = [WikiState::Refused(Why::LocksYouOut)];
    assert_eq!(p.states(), refused);
    assert_eq!(p.there().all.len(), 3);
    // "Go on".
    let edit = p.store().edits().unwrap()[0].id;
    p.store().restrict_anyway(edit).unwrap();
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.on_the_list().len(), 2);
    let id = p.id;
    let limits = p.store().content(id).unwrap().unwrap().limits.unwrap();
    assert_eq!(limits.edit.people, [OTHER_ID]);

    // Nor can this person see it after this one, and Confluence did all of it.
    let mut p = paid(&["a"]);
    let from = p.there();
    let _ = p
        .restrict_from(&from, &only(Access::Nothing, &[kim(true)]), true)
        .unwrap();
    p.it.wiki.after(3, "/p", |_| {});
    p.send();
    assert_eq!(p.states(), []);
    let there = of(&p.kim.client(), Kind::Page, p.id).unwrap();
    assert_eq!(there, only(Access::Nothing, &[kim(true)]));
}

#[test]
fn taken_off_meanwhile() {
    let mut p = paid(&["a"]);
    let bob = group("bob", false);
    let _ = p
        .restrict(&only(Access::Nothing, &[me(true), kim(true), bob.clone()]))
        .unwrap();
    p.send();
    // The dialog opens, and a colleague takes Bob off and adds others.
    let shown = p.there();
    let line = format!(
        "DELETE /wiki/api/v2/pages/{}/permissions?principal-type=group&principal-id=bob",
        p.id
    );
    assert_eq!(p.kim.send(&line, Value::Null).0, 204);
    let line = format!("POST /wiki/api/v2/pages/{}/permissions", p.id);
    let zoe = json!([{"principalType": "group", "principalId": "zoe"}]);
    let body = json!({"permissions": [{"operation": "read", "principals": zoe}]});
    assert_eq!(p.kim.send(&line, body).0, 200);
    let mut to = shown.clone();
    to.all.push(group("new", true));
    let _ = p.restrict_from(&shown, &to, false).unwrap();
    p.send();
    let list = p.on_the_list();
    let groups: Vec<_> = list.iter().filter(|it| it.0.starts_with("group")).collect();
    assert_eq!(
        groups,
        [
            &("group:new".to_string(), true),
            &("group:zoe".to_string(), false)
        ]
    );
}

/// Changes in a dialog that opens again before the first ones went out.
#[test]
fn two_changes_before_sending() {
    let mut p = paid(&["a"]);
    let _ = p
        .restrict(&only(Access::Nothing, &[me(true), kim(true)]))
        .unwrap();
    // It shows what waits.
    let (id, there) = (p.id, p.there());
    let shown = p.store().restrictions_now(id, there).unwrap();
    assert_eq!(shown.access, Access::Nothing);
    assert_eq!(shown.all.len(), 2);
    let to = only(Access::Nothing, &[me(true), group("team", false)]);
    let undo = p.restrict(&to).unwrap();
    assert_eq!(p.states().len(), 1);
    p.send();
    assert_eq!(p.there(), to);
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(p.there(), only(Access::Nothing, &[me(true), kim(true)]));
}

#[test]
fn free_plan() {
    let mut p = page(&["a"]);
    p.it.only(Part::Extras);
    let _ = p.restrict(&only(Access::OnlySee, &[me(true)])).unwrap();
    p.it.events();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::CantRestrict)]);
    let id = p.id;
    let space = p.store().content(id).unwrap().unwrap().space;
    let told = p.it.events().contains(&WikiEvent::Tree(space));
    assert!(told, "the tree still shows the lock");
    assert!(Why::CantRestrict.to_string().contains("paid plan"));
    assert_eq!(p.lock(), Lock::Open, "nothing changed");
    // A page that is really gone says so.
    let line = format!("DELETE /wiki/api/v2/pages/{}", p.id);
    p.it.wiki.send(&line, Value::Null);
    let edit = p.store().edits().unwrap()[0].id;
    p.store().retry(edit).unwrap();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::Trashed)]);
    p.it.wiki.send(&format!("{line}?purge=true"), Value::Null);
    p.store().retry(edit).unwrap();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::Gone)]);
}

/// Halfway, at each of the requests.
#[test]
fn restricting_and_a_lost_answer() {
    let to = only(Access::Nothing, &[me(true), group("team", false)]);
    for trouble in [Trouble::LoseAfter, Trouble::LoseBefore] {
        for part in ["POST", "PUT"] {
            let mut p = paid(&["a"]);
            let _ = p.restrict(&to).unwrap();
            p.put(&["a", "secret"]);
            p.it.wiki.trouble_at(part, trouble);
            let id = p.id;
            // Nobody else ever sees the secret.
            let other = p.kim.clone();
            p.it.wiki
                .after(1, &format!("PUT /wiki/api/v2/pages/{id} "), move |_| {
                    let line = format!("GET /wiki/api/v2/pages/{id}");
                    assert_eq!(other.send(&line, Value::Null).0, 404);
                });
            p.send();
            p.it.restart();
            p.finish();
            assert_eq!(
                (p.states(), p.there()),
                (vec![], to.clone()),
                "{trouble:?} {part}"
            );
            assert_eq!(p.site(), ["a", "secret"]);
        }
    }
}

#[test]
fn with_those_above() {
    let mut p = paid(&["a"]);
    let parent = p.id;
    let below = p.it.wiki.page(parent, "Below", doc(&["b"]));
    let _ = p.restrict(&only(Access::Nothing, &[me(true)])).unwrap();
    p.it.only(Part::Changes);
    p.it.only(Part::Edits);
    let all = p.store().restrictions(below).unwrap();
    let home =
        p.it.store()
            .space(p.it.space)
            .unwrap()
            .unwrap()
            .home
            .unwrap();
    assert_eq!(
        all.iter().map(|it| it.0).collect::<Vec<_>>(),
        [below, parent, home]
    );
    assert_eq!(all[1].1.as_ref().unwrap().view.people, [ACCOUNT_ID]);
    // One that isn't in the copy isn't open.
    p.store().remove(&[home]).unwrap();
    assert_eq!(p.store().restrictions(below).unwrap()[2], (home, None));
}
