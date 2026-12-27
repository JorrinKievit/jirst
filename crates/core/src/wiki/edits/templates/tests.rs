use serde_json::json;

use super::*;
use crate::{
    fake_wiki::{FakeWiki, Trouble},
    model::Account,
    store::DbKey,
    wiki::{
        Store,
        templates::{Kind, Variable, body, page, refresh, with_names},
    },
};

struct Setup {
    wiki: FakeWiki,
    space: u64,
    ask: WikiAsk,
    store: Store,
    now: DateTime<Utc>,
    _dir: tempfile::TempDir,
}

fn setup() -> Setup {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    let account = Account {
        account_id: crate::fake_wiki::ACCOUNT_ID.into(),
        display_name: "Sam".into(),
    };
    let ask = WikiAsk::new(wiki.client(), &account);
    let dir = tempfile::tempdir().unwrap();
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&dir.path().join("wiki.db"), &key).unwrap();
    let all = |client: &Client| crate::wiki::calls::spaces::all(client, &account.account_id);
    store.put_spaces(&ask.ask(all).unwrap()).unwrap();
    Setup {
        wiki,
        space,
        ask,
        store,
        now: "2026-12-28T08:00:00Z".parse().unwrap(),
        _dir: dir,
    }
}

const VARS: &str = r#"<at:declarations><at:string at:name="Who" /><at:textarea at:columns="100" at:name="Goal" at:rows="5" /><at:list at:name="Kind"><at:option at:value="Red" /><at:option at:value="Blue" /></at:list></at:declarations><h1>Plan of <at:var at:name="Who" /></h1><p><at:var at:name="Goal" /> is <at:var at:name="Kind" /></p><p><ac:placeholder>Ask <at:var at:name="Who" /></ac:placeholder></p>"#;

impl Setup {
    fn edit(&mut self, id: &str) -> i64 {
        edit(&self.ask, id, &mut self.store).unwrap()
    }

    fn save(&mut self, draft: i64) -> Result<Saved, NoResult> {
        save(&self.ask, draft, &mut self.store, self.now)
    }

    fn put_back(&mut self, draft: i64) -> Result<Saved, NoResult> {
        put_old_back(&self.ask, draft, &mut self.store, self.now)
    }

    fn change(&mut self, draft: i64, act: impl FnOnce(&mut Says)) {
        let done = self
            .store
            .change_template_draft(draft, |it| act(&mut it.says));
        assert!(done.unwrap().is_some());
    }

    fn draft(&self, id: i64) -> Option<TemplateDraft> {
        self.store.template_draft(id).unwrap()
    }

    fn draft_of(&mut self, name: &str, words: &str) -> i64 {
        let mut draft = TemplateDraft::new(Some(self.space), Some(doc(&[words])));
        draft.says.name = name.into();
        self.store.add_template_draft(&draft).unwrap()
    }

    fn there(&self) -> Vec<(String, String)> {
        let all = self.wiki.templates(Some(self.space)).into_iter();
        all.map(|(name, _, _, storage)| (name, storage)).collect()
    }

    fn refresh(&mut self) -> Result<(), NoResult> {
        let space = Some((self.space, "AB"));
        refresh(&self.ask, space, &mut self.store, self.now)
    }

    fn names(&self) -> Vec<String> {
        let kept = self.store.templates(Some(self.space)).unwrap();
        kept.all.into_iter().map(|it| it.name).collect()
    }
}

fn doc(lines: &[&str]) -> Value {
    let lines = lines
        .iter()
        .map(|it| json!({"type": "paragraph", "content": [{"type": "text", "text": it}]}));
    json!({"type": "doc", "version": 1, "content": lines.collect::<Vec<_>>()})
}

fn pair(name: &str, storage: &str) -> (String, String) {
    (name.into(), storage.into())
}

#[test]
fn makes_changes_and_deletes() {
    let mut it = setup();
    let draft = it.draft_of("  Plan ", "one");
    it.change(draft, |says| {
        says.about = "What we plan".into();
        says.labels = vec!["plan".into(), "b".into()];
    });
    let Saved::Done(made) = it.save(draft).unwrap() else {
        panic!()
    };
    let all = it.wiki.templates(Some(it.space));
    let labels = vec!["plan".to_string(), "b".into()];
    assert_eq!(
        all,
        [(
            "Plan".into(),
            "What we plan".into(),
            labels,
            "<p>one</p>".into()
        )]
    );
    assert!(it.draft(draft).is_none());
    assert_eq!(it.names(), ["Plan"], "without asking for the list");

    // Nothing that this person left alone gets lost.
    let draft = it.edit(&made.id);
    assert!(!it.draft(draft).unwrap().is_changed());
    it.change(draft, |says| says.doc = doc(&["two"]));
    assert_eq!(it.edit(&made.id), draft, "goes on with what was begun");
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    let all = it.wiki.templates(Some(it.space));
    assert_eq!(all[0].1, "What we plan");
    assert_eq!((all[0].2.len(), &*all[0].3), (2, "<p>two</p>"));

    delete(&it.ask, &made, &mut it.store).unwrap();
    assert!(it.there().is_empty() && it.names().is_empty());
    // Someone else was first.
    delete(&it.ask, &made, &mut it.store).unwrap();
}

#[test]
fn template_of_the_site() {
    let mut it = setup();
    assert_eq!(it.ask.ask(calls::may_change_site), Ok(true));
    let mut draft = TemplateDraft::new(None, Some(doc(&["one"])));
    draft.says.name = "For all".into();
    let draft = it.store.add_template_draft(&draft).unwrap();
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert_eq!(it.wiki.templates(None).len(), 1);
    it.wiki.forbid("administer application");
    assert_eq!(it.ask.ask(calls::may_change_site), Ok(false));
}

#[test]
fn template_changed_meanwhile() {
    let mut it = setup();
    let id = it
        .wiki
        .template(Some(it.space), "Plan", "<p>one</p><p>two</p>");
    let draft = it.edit(&id);
    it.change(draft, |says| says.doc = doc(&["one", "two mine"]));
    it.wiki
        .change_template(&id, "Plan B", "<p>one theirs</p><p>two</p>");
    // Not the same place, so both stay.
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert_eq!(
        it.there(),
        [pair("Plan B", "<p>one theirs</p><p>two mine</p>")]
    );

    for is_mine in [true, false] {
        it.wiki.change_template(&id, "Plan", "<p>one</p>");
        let draft = it.edit(&id);
        it.change(draft, |says| says.doc = doc(&["mine"]));
        it.wiki.change_template(&id, "Plan", "<p>theirs</p>");
        let Saved::Conflict(theirs) = it.save(draft).unwrap() else {
            panic!()
        };
        assert_eq!(it.there(), [pair("Plan", "<p>theirs</p>")]);
        choose(draft, *theirs, is_mine, &mut it.store).unwrap();
        match is_mine {
            true => {
                assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
                assert_eq!(it.there(), [pair("Plan", "<p>mine</p>")]);
            }
            false => assert!(it.draft(draft).is_none()),
        }
    }
}

#[test]
fn template_answer_lost() {
    // Of a new one.
    let mut it = setup();
    it.wiki.template(Some(it.space), "Other", "<p>one</p>");
    let draft = it.draft_of("Plan", "one");
    it.wiki.trouble(Trouble::LoseAfter);
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert_eq!(it.there().len(), 2);

    // It never arrived, and nobody can tell for two minutes.
    let draft = it.draft_of("Late", "one");
    it.wiki.trouble(Trouble::LoseBefore);
    assert_eq!(it.save(draft).unwrap(), Saved::Unsure);
    it.now += TimeDelta::seconds(100);
    assert_eq!(it.save(draft).unwrap(), Saved::Unsure);
    // What was typed since goes after it.
    it.change(draft, |says| says.doc = doc(&["two"]));
    it.wiki.arrive_late();
    let Saved::Done(late) = it.save(draft).unwrap() else {
        panic!()
    };
    assert_eq!(it.there().len(), 3);
    assert_eq!(it.there()[2], pair("Late", "<p>two</p>"));
    assert!(it.draft(draft).is_none());

    // Of a change that didn't arrive: it goes again later.
    let draft = it.edit(&late.id);
    it.change(draft, |says| says.doc = doc(&["four"]));
    it.wiki.trouble(Trouble::LoseBefore);
    assert_eq!(it.save(draft).unwrap(), Saved::Unsure);
    // This goes along, because the first one didn't arrive.
    it.change(draft, |says| says.doc = doc(&["three"]));
    it.now += TimeDelta::minutes(3);
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert_eq!(it.there()[2], pair("Late", "<p>three</p>"));

    // Confluence can say 500 and have done it.
    let draft = it.edit(&late.id);
    it.change(draft, |says| says.doc = doc(&["four"]));
    it.wiki.trouble(Trouble::DoAndAnswer(500));
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert!(it.draft(draft).is_none());

    // With the same text, only the description tells that it didn't arrive.
    let draft = it.edit(&late.id);
    it.change(draft, |says| says.about = "New".into());
    it.wiki.trouble(Trouble::LoseBefore);
    assert_eq!(it.save(draft).unwrap(), Saved::Unsure);
    it.now += TimeDelta::minutes(3);
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert_eq!(it.wiki.templates(Some(it.space))[2].1, "New");
}

/// What someone sent has the change of someone else in it from then on, whatever comes of it.
#[test]
fn keeps_what_someone_else_did() {
    for puts_back in [false, true] {
        let mut it = setup();
        let id = it
            .wiki
            .template(Some(it.space), "Plan", "<p>one</p><p>two</p>");
        let draft = it.edit(&id);
        it.change(draft, |says| says.doc = doc(&["one", "two mine"]));
        it.wiki
            .change_template(&id, "Plan", "<p>one theirs</p><p>two</p>");
        it.wiki
            .on_template(|it| it.replace("two mine", "two other"));
        assert!(matches!(it.save(draft).unwrap(), Saved::Different(_)));
        let kept = it.draft(draft).unwrap();
        assert_eq!(kept.says.doc, doc(&["one theirs", "two mine"]));
        it.wiki.on_template(|it| it.into());
        let done = match puts_back {
            true => it.put_back(draft),
            false => it.save(draft),
        };
        assert!(matches!(done.unwrap(), Saved::Done(_)));
        let two = if puts_back { "two" } else { "two mine" };
        let wanted = format!("<p>one theirs</p><p>{two}</p>");
        assert_eq!(it.there(), [pair("Plan", &wanted)]);
        assert!(it.draft(draft).is_none());
    }

    // The same when it was refused at first.
    let mut it = setup();
    let id = it
        .wiki
        .template(Some(it.space), "Plan", "<p>one</p><p>two</p>");
    let draft = it.edit(&id);
    it.change(draft, |says| says.doc = doc(&["one", "two mine"]));
    it.wiki
        .change_template(&id, "Plan", "<p>one theirs</p><p>two</p>");
    it.wiki.trouble(Trouble::Refuse(400, "No"));
    assert!(it.save(draft).is_err());
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    let wanted = "<p>one theirs</p><p>two mine</p>";
    assert_eq!(it.there(), [pair("Plan", wanted)]);
}

/// Two quick presses, and one that nobody changed while the site did.
#[test]
fn one_draft_for_one_template() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    let draft = it.edit(&id);
    assert_eq!(it.edit(&id), draft);
    it.wiki.change_template(&id, "Plan", "<p>two</p>");
    let draft = it.edit(&id);
    assert_eq!(it.draft(draft).unwrap().says.doc, doc(&["two"]));
    assert_eq!(it.store.template_drafts().unwrap().len(), 1);
}

#[test]
fn unsent_has_changed_templates() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    let draft = it.edit(&id);
    assert_eq!(it.store.unsent().unwrap(), []);
    it.change(draft, |says| says.doc = doc(&["two"]));
    let all = it.store.unsent().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].title.as_deref(), Some("Plan"));
    // More typing since someone agreed is something else.
    it.change(draft, |says| says.doc = doc(&["three"]));
    assert_ne!(it.store.unsent().unwrap(), all);
}

#[test]
fn one_by_its_id() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    let read = |it: &mut Setup| crate::wiki::templates::one(&it.ask, &id, &mut it.store);
    assert_eq!(read(&mut it).unwrap().name, "Plan");
    it.wiki.change_template(&id, "Plan B", "<p>one</p>");
    assert_eq!(read(&mut it).unwrap().name, "Plan B");
    // Without an answer the copy has it.
    it.wiki.sign_out();
    assert_eq!(read(&mut it).unwrap().name, "Plan B");
}

/// What someone types while it is on its way isn't lost, and doesn't take back what came in.
#[test]
fn typed_while_it_was_sent() {
    let mut it = setup();
    let id = it
        .wiki
        .template(Some(it.space), "Plan", "<p>one</p><p>two</p>");
    let draft = it.edit(&id);
    it.change(draft, |says| says.doc = doc(&["one", "two mine"]));
    it.wiki
        .change_template(&id, "Plan", "<p>one theirs</p><p>two</p>");
    let read = it.draft(draft).unwrap();
    let mut saving = Saving {
        ask: &it.ask,
        draft,
        is_old: false,
        copy: &mut it.store,
        key: Some("AB".into()),
        it: read,
    };
    let typed = |says: &mut Says| says.doc = doc(&["one", "two mine", "three"]);
    saving
        .copy
        .change_template_draft(draft, |it| typed(&mut it.says))
        .unwrap();
    assert!(matches!(saving.save(it.now).unwrap(), Saved::Done(_)));
    assert_eq!(it.there()[0].1, "<p>one theirs</p><p>two mine</p>");
    assert!(it.draft(draft).unwrap().is_changed());
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    let whole = "<p>one theirs</p><p>two mine</p><p>three</p>";
    assert_eq!(it.there()[0].1, whole);
}

/// A screen still has the text from before the change of someone else that saving put in. Whatever
/// becomes of the request, both changes stay, or it asks.
#[test]
fn screen_lacks_what_someone_else_did() {
    // It arrived without an answer, it never arrived, or it was refused. And whether both changes go
    // together.
    for (answer, goes_together) in [
        (0, true),
        (0, false),
        (1, true),
        (1, false),
        (2, true),
        (2, false),
    ] {
        for puts_back in [false, true] {
            let mut it = setup();
            let id = it
                .wiki
                .template(Some(it.space), "Plan", "<p>one</p><p>two</p>");
            let draft = it.edit(&id);
            it.change(draft, |says| says.doc = doc(&["one", "two mine"]));
            if puts_back {
                it.wiki
                    .on_template(|it| it.replace("two mine", "two other"));
                assert!(matches!(it.save(draft).unwrap(), Saved::Different(_)));
                it.wiki.on_template(|it| it.into());
            }
            let two = if puts_back { "two other" } else { "two" };
            let theirs = format!("<p>one theirs</p><p>{two}</p>");
            it.wiki.change_template(&id, "Plan", &theirs);
            let began = it.draft(draft).unwrap().says;
            match answer {
                0 => {
                    it.wiki.trouble(Trouble::LoseAfter);
                    // The look after it doesn't get an answer either.
                    let put = "PUT /wiki/rest/api/template";
                    it.wiki.after(1, put, FakeWiki::sign_out);
                }
                1 => it.wiki.trouble(Trouble::LoseBefore),
                _ => it.wiki.trouble(Trouble::Refuse(400, "No")),
            }
            let done = match puts_back {
                true => it.put_back(draft),
                false => it.save(draft),
            };
            assert!(!matches!(done, Ok(Saved::Done(_))));
            it.wiki.sign_in();
            let mut now = began.clone();
            now.doc = match goes_together {
                true => doc(&["one", "two mine", "three"]),
                false => doc(&["one mine", "two mine"]),
            };
            let typed = |it: &mut TemplateDraft| it.typed(now, &began);
            it.store.change_template_draft(draft, typed).unwrap();
            if answer == 1 {
                it.now += TimeDelta::minutes(3);
            }
            let case = format!("{answer} {goes_together} {puts_back}");
            let done = it.save(draft).unwrap();
            let there = it.there().remove(0).1;
            assert!(there.contains("one theirs"), "{case}: {there}");
            match goes_together {
                true => {
                    assert!(matches!(done, Saved::Done(_)), "{case}");
                    assert!(
                        there.contains("two mine") && there.contains("three"),
                        "{case}: {there}"
                    );
                }
                false => {
                    assert!(matches!(done, Saved::Conflict(_)), "{case}");
                    let kept = it.draft(draft).unwrap().says.doc;
                    assert_eq!(kept, doc(&["one mine", "two mine"]), "{case}");
                }
            }
        }
    }
}

/// Saving took the draft away, and someone typed on meanwhile.
#[test]
fn goes_on_after_it_is_saved() {
    for puts_back in [false, true] {
        let mut it = setup();
        let id = it
            .wiki
            .template(Some(it.space), "Plan", "<p>one</p><p>two</p>");
        let draft = it.edit(&id);
        it.change(draft, |says| says.doc = doc(&["one mine", "two"]));
        if puts_back {
            it.wiki
                .on_template(|it| it.replace("one mine", "one other"));
            assert!(matches!(it.save(draft).unwrap(), Saved::Different(_)));
            it.wiki.on_template(|it| it.into());
        }
        let mut kept = it.draft(draft).unwrap();
        let (done, sent) = match puts_back {
            true => (it.put_back(draft), kept.old.clone().unwrap().says),
            false => (it.save(draft), kept.says.clone()),
        };
        assert!(matches!(done.unwrap(), Saved::Done(_)));
        kept.goes_on(Some(id), sent);
        kept.says.doc = doc(&["one mine", "two more"]);
        it.store.put_template_draft(draft, &kept).unwrap();
        assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
        assert_eq!(it.there()[0].1, "<p>one mine</p><p>two more</p>");
    }
}

#[test]
fn template_came_back_different() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    let draft = it.edit(&id);
    it.change(draft, |says| says.doc = doc(&["two", "three"]));
    it.wiki.on_template(|it| it.replace("<p>three</p>", ""));
    assert!(matches!(it.save(draft).unwrap(), Saved::Different(_)));
    assert_eq!(it.there(), [pair("Plan", "<p>two</p>")]);
    // What this person wrote is still there, and so is what was there before.
    let kept = it.draft(draft).unwrap();
    assert_eq!(kept.says.doc, doc(&["two", "three"]));
    // Refused, or never there: both are still here.
    it.wiki.trouble(Trouble::Refuse(400, "No"));
    assert!(it.put_back(draft).is_err());
    it.wiki.trouble(Trouble::LoseBefore);
    assert_eq!(it.put_back(draft).unwrap(), Saved::Unsure);
    let now = it.draft(draft).unwrap();
    assert_eq!((&now.says, &now.old), (&kept.says, &kept.old));
    assert_eq!(kept.old.unwrap().says.doc, doc(&["one"]));
    it.now += TimeDelta::minutes(3);
    assert!(matches!(it.put_back(draft).unwrap(), Saved::Done(_)));
    assert!(it.draft(draft).is_none());
    assert_eq!(it.there(), [pair("Plan", "<p>one</p>")]);
}

#[test]
fn template_deleted_meanwhile() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    let draft = it.edit(&id);
    it.change(draft, |says| says.doc = doc(&["two"]));
    it.wiki.drop_template(&id);
    assert_eq!(it.save(draft).unwrap(), Saved::Gone);
    make_again(draft, &mut it.store).unwrap();
    assert!(matches!(it.save(draft).unwrap(), Saved::Done(_)));
    assert_eq!(it.there(), [pair("Plan", "<p>two</p>")]);
}

#[test]
fn not_allowed() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    let own = it.wiki.blueprint("DACI", "<p>one</p>");
    let draft = it.edit(&id);
    it.change(draft, |says| says.doc = doc(&["two"]));
    it.wiki.forbid("manage_templates");
    let refused = |it: NoResult| matches!(it, NoResult::Asked(Asked::NotAllowed));
    assert!(refused(it.save(draft).unwrap_err()));
    // It isn't on its way, so it can go at once after a second try.
    assert_eq!(it.draft(draft).unwrap().sent, None);
    let there = it.ask.ask(|client| calls::one(client, &id)).unwrap();
    assert!(refused(delete(&it.ask, &there, &mut it.store).unwrap_err()));
    // Nobody changes those of Confluence itself.
    assert!(refused(edit(&it.ask, &own, &mut it.store).unwrap_err()));
    let there = it.ask.ask(|client| calls::one(client, &own)).unwrap();
    assert!(refused(delete(&it.ask, &there, &mut it.store).unwrap_err()));

    // A dead login isn't a template that is gone.
    it.wiki.sign_out();
    let signed_out = |it: NoResult| matches!(it, NoResult::Asked(Asked::SignIn));
    assert!(signed_out(it.save(draft).unwrap_err()));
    assert!(it.draft(draft).is_some());
}

#[test]
fn what_can_not_be_saved() {
    let mut it = setup();
    it.wiki.template(Some(it.space), "Taken", "<p>one</p>");
    let draft = it.draft_of(" ", "one");
    assert_eq!(it.save(draft).unwrap(), Saved::NoName);
    it.change(draft, |says| says.name = "é".repeat(255));
    assert_eq!(it.save(draft).unwrap(), Saved::LongName);
    it.change(draft, |says| says.name = "Taken".into());
    assert_eq!(it.save(draft).unwrap(), Saved::NameTaken);
    let media = json!({"type": "mediaSingle", "content": [
        {"type": "media", "attrs": {"type": "file", "id": "a", "collection": "b"}}]});
    it.change(draft, |says| {
        says.name = "Free".into();
        says.doc["content"].as_array_mut().unwrap().push(media);
    });
    assert_eq!(it.save(draft).unwrap(), Saved::HasFiles);
    assert_eq!(it.there().len(), 1);
    let space = it.space;
    it.store.remove_spaces(&[space]).unwrap();
    assert_eq!(it.save(draft).unwrap(), Saved::NoSpace);
}

#[test]
fn variable_survives_editing() {
    let mut it = setup();
    let id = it.wiki.template(Some(it.space), "Plan", VARS);
    let draft = it.edit(&id);
    let options = Kind::Choice(vec!["a & b".into(), "c".into()]);
    it.change(draft, |says| {
        let line = &mut says.doc["content"][1]["content"];
        let new = [("New", &options), ("Text", &Kind::Lines)];
        let new = new
            .map(|(name, kind)| json!({"type": "inlineExtension", "attrs": variable(name, kind)}));
        line.as_array_mut().unwrap().extend(new);
    });
    let Saved::Done(saved) = it.save(draft).unwrap() else {
        panic!()
    };
    let one = |name: &str, kind| Variable {
        name: name.into(),
        kind,
    };
    let colours = Kind::Choice(vec!["Red".into(), "Blue".into()]);
    let wanted = [
        one("Who", Kind::Line),
        one("Goal", Kind::Lines),
        one("Kind", colours),
        one("New", options),
        one("Text", Kind::Lines),
    ];
    assert_eq!(saved.variables, wanted);
    for it in &wanted {
        let node = variable(&it.name, &it.kind);
        let read = variable_in(VARIABLE_OF, "variable", &node["parameters"]);
        assert_eq!(read.as_ref(), Some(it));
    }
}

#[test]
fn variables_everywhere() {
    let mut it = setup();
    it.wiki.template(Some(it.space), "Plan", VARS);
    it.refresh().unwrap();
    let template = it.store.templates(Some(it.space)).unwrap().all.remove(0);
    let made = body(&it.ask, &template, &mut it.store).unwrap();
    let today = "2026-12-28".parse().unwrap();
    let answers = [("Who", "JirstAnswer1Here <b>"), ("Goal", "a\nb\n")];
    let answers = answers.map(|(name, it)| (name.to_string(), it.to_string()));
    let done = page(&made, &template, &answers.into(), today);
    let words = |it: &str| json!({"type": "text", "text": it});
    assert_eq!(
        done["content"],
        json!([
            {"type": "heading", "attrs": {"level": 1},
             "content": [words("Plan of JirstAnswer1Here <b>")]},
            {"type": "paragraph",
             "content": [words("a"), {"type": "hardBreak"}, words("b is Red")]},
            {"type": "paragraph", "content": [
                {"type": "placeholder", "attrs": {"text": "Ask JirstAnswer1Here <b>"}}]},
        ])
    );
    // Without answers there is no text without letters, which ADF can't have.
    let done = page(&made, &template, &Default::default(), today);
    assert_eq!(done["content"][1]["content"], json!([words(" is Red")]));
    let shown = adf::plain(&with_names(&made, &template, today));
    assert!(shown.contains("[Goal] is [Kind]"), "{shown}");
}

#[test]
fn offline_used_before() {
    let mut it = setup();
    let text = r#"<p><at:i18n at:key="a.b.goal" /> <at:var at:name="currentDateLozenge" at:rawxhtml="true" /></p>"#;
    it.wiki.says("a.b.goal", "Doel");
    it.wiki.blueprint("DACI", text);
    it.wiki.blueprint("Other", "<p>one</p>");
    it.refresh().unwrap();
    let all = it.store.templates(None).unwrap();
    assert!(!all.is_partial);
    let daci = all.all.iter().find(|it| it.name == "DACI").unwrap();
    let other = all.all.iter().find(|it| it.name == "Other").unwrap();
    let first = body(&it.ask, daci, &mut it.store).unwrap();
    // The list again, with nothing new in it.
    it.refresh().unwrap();
    let nobody = WikiAsk::nobody();
    let made = body(&nobody, daci, &mut it.store).unwrap();
    assert_eq!(made, first);
    let done = page(
        &made,
        daci,
        &Default::default(),
        "2026-12-29".parse().unwrap(),
    );
    let line = &done["content"][0]["content"];
    assert_eq!(line[0]["text"], "Doel ");
    // Of the day that someone uses it.
    assert_eq!(line[1]["attrs"]["timestamp"], "1798502400000");
    let offline = body(&nobody, other, &mut it.store).unwrap_err();
    assert!(matches!(offline, NoResult::Asked(Asked::Offline)));

    // A template that changed is made again.
    let id = daci.id.clone();
    it.wiki.change_template(&id, "DACI", "<p>new</p>");
    it.refresh().unwrap();
    let daci = it.store.template(&id).unwrap().unwrap();
    assert!(body(&nobody, &daci, &mut it.store).is_err());
    let made = body(&it.ask, &daci, &mut it.store).unwrap();
    assert_eq!(made["content"], doc(&["new"])["content"]);
}

#[test]
fn convert_fails() {
    let mut it = setup();
    it.wiki.template(Some(it.space), "Plan", "<p>one</p>");
    it.refresh().unwrap();
    let template = it.store.templates(Some(it.space)).unwrap().all.remove(0);
    it.wiki.converting_fails(true);
    assert!(body(&it.ask, &template, &mut it.store).is_err());
    it.wiki.converting_fails(false);
    assert!(body(&it.ask, &template, &mut it.store).is_ok());
}

#[test]
fn templates_of_a_lost_space() {
    let mut it = setup();
    let space = it.space;
    it.wiki.template(Some(space), "Secret", "<p>one</p>");
    it.wiki.template(None, "Site", "<p>one</p>");
    assert!(it.store.templates(Some(space)).unwrap().is_partial);
    it.refresh().unwrap();
    assert_eq!(it.names(), ["Secret", "Site"]);
    let secret = it.store.templates(Some(space)).unwrap().all.remove(0);
    body(&it.ask, &secret, &mut it.store).unwrap();
    let (ask, now) = (it.ask.clone(), it.now);
    let listed = ask.ask(|it| calls::all(it, ListOf::Space("AB"))).unwrap();
    it.store.remove_spaces(&[space]).unwrap();
    assert_eq!(it.names(), ["Site"]);
    // An answer from before comes in, and someone still had the list open.
    let from = From::Space(space.to_string());
    it.store.set_templates(&from, &listed, now).unwrap();
    it.store.put_template(&secret).unwrap();
    it.store.keep_template_body(&secret, &json!({})).unwrap();
    assert_eq!(it.names(), ["Site"]);
    assert!(it.store.template_body(&secret).unwrap().is_none());
}

#[test]
fn lists_that_did_not_come() {
    let mut it = setup();
    let space = it.space;
    let id = it.wiki.template(Some(space), "One", "<p>one</p>");
    it.wiki.template(None, "Site", "<p>one</p>");
    it.refresh().unwrap();
    it.store.star_template(&id, true).unwrap();
    // One that Jirst can't read isn't gone, and one list that fails leaves the others alone.
    it.wiki.change_template(&id, "One", "<p>broken");
    it.wiki.template(Some(space), "Two", "<p>two</p>");
    let refuse = Trouble::Refuse(500, "no");
    it.wiki.trouble_at("template/blueprint", refuse);
    assert!(it.refresh().is_err());
    let mut names = it.names();
    names.sort();
    assert_eq!(names, ["One", "Site", "Two"]);
    it.wiki.drop_template(&id);
    it.refresh().unwrap();
    assert_eq!(it.names(), ["Two", "Site"]);
    // What only this computer has stays when everything is copied again.
    let draft = it.draft_of("Mine", "one");
    it.store.copy_again().unwrap();
    assert!(it.names().is_empty() && it.draft(draft).is_some());
    assert!(it.store.starred_templates().unwrap().contains(&id));
}
