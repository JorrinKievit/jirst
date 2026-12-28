//! Templates on the screen: starting from one, and writing one. What goes to Confluence is tested in
//! the core; what it says is made up here.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use chrono::Utc;
use gpui_kit::TestAppContext;
use jirst_core::wiki::{
    Asked,
    edits::templates::{Saved, Says, Seen, TemplateDraft, variable},
    macros::{NoResult, Reach},
    templates::{From, Kind, Listed, Template, Variable},
};
use serde_json::{Value, json};

use super::{
    copy::Away,
    create_tests::create,
    edit_tests::{editor, stored, words},
    page_tests::{
        click_id, content, go, heading, line, main, on_page, open, settle, text, wiki, with,
    },
    templates::{self, AskTemplates},
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

/// What Confluence would say.
#[derive(Default)]
struct Made {
    all: Mutex<Vec<Template>>,
    /// Those that no list has.
    others: Mutex<Vec<Template>>,
    is_offline: Mutex<bool>,
    /// What saving puts in the draft.
    merged: Mutex<Option<Says>>,
    bodies: Mutex<VecDeque<Result<Value, NoResult>>>,
    saves: Mutex<VecDeque<Result<Saved, NoResult>>>,
    /// The drafts as they were sent.
    sent: Mutex<Vec<TemplateDraft>>,
    asked: Mutex<Vec<String>>,
}

impl AskTemplates for Made {
    fn refresh(&self, _: Option<(u64, String)>, copy: &mut Away) -> Result<(), NoResult> {
        self.asked.lock().unwrap().push("refresh".into());
        if *self.is_offline.lock().unwrap() {
            return Err(Asked::Offline.into());
        }
        let all = self.all.lock().unwrap().clone();
        for from in [From::Space("7".into()), From::Site, From::Blueprint] {
            let templates = all.iter().filter(|it| it.from == from).cloned();
            let listed = Listed {
                templates: templates.collect(),
                unreadable: 0,
            };
            copy.with(|store| store.set_templates(&from, &listed, Utc::now()))?;
        }
        Ok(())
    }

    fn one(&self, id: &str, _: &mut Away) -> Result<Template, NoResult> {
        if *self.is_offline.lock().unwrap() {
            return Err(Asked::Offline.into());
        }
        let others = self.others.lock().unwrap();
        let found = others.iter().find(|it| it.id == id);
        Ok(found.cloned().ok_or(Asked::Gone)?)
    }

    fn body(&self, template: &Template, _: &mut Away) -> Result<Value, NoResult> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("body {}", template.id));
        let made = self.bodies.lock().unwrap().pop_front();
        made.unwrap_or_else(|| Ok(text("", vec![heading("Goal"), line("words")], 1).doc))
    }

    fn may_change_site(&self) -> Result<bool, Asked> {
        Ok(false)
    }

    fn edit(&self, id: &str, copy: &mut Away) -> Result<i64, NoResult> {
        let all = self.all.lock().unwrap().clone();
        let there = all.into_iter().find(|it| it.id == id).ok_or(Asked::Gone)?;
        let says = Says {
            name: there.name,
            about: there.about,
            labels: there.labels,
            doc: text("", vec![line("old")], 1).doc,
        };
        let mut draft = TemplateDraft::new(Some(7), None);
        draft.id = Some(there.id);
        draft.says = says.clone();
        draft.on = Some(Seen {
            says,
            storage: there.storage,
        });
        copy.with(|store| store.add_template_draft(&draft))
    }

    fn save(&self, draft: i64, copy: &mut Away) -> Result<Saved, NoResult> {
        let it = copy.with(|store| store.template_draft(draft))?.unwrap();
        self.sent.lock().unwrap().push(it);
        let answer = self.saves.lock().unwrap().pop_front().unwrap();
        if let Ok(Saved::Done(_)) = answer {
            copy.with(|store| store.drop_template_draft(draft))?;
        }
        if let Some(says) = self.merged.lock().unwrap().take() {
            copy.with(|store| store.change_template_draft(draft, |it| it.says = says))?;
        }
        answer
    }

    fn put_old_back(&self, draft: i64, copy: &mut Away) -> Result<Saved, NoResult> {
        self.asked.lock().unwrap().push("old back".into());
        self.save(draft, copy)
    }

    fn delete(&self, template: &Template, _: &mut Away) -> Result<(), NoResult> {
        let mut asked = self.asked.lock().unwrap();
        asked.push(format!("delete {}", template.id));
        Ok(())
    }
}

fn template(id: &str, name: &str, from: From) -> Template {
    Template {
        id: id.into(),
        name: name.into(),
        about: String::new(),
        labels: vec!["plan".into()],
        from,
        variables: Vec::new(),
        storage: "<p>words</p>".into(),
    }
}

fn start(cx: &mut TestAppContext) -> (TestApp<'_>, Arc<Made>) {
    let mut app = open(cx);
    let made = Arc::new(Made::default());
    let mut own = template("11", "Our plan", From::Space("7".into()));
    own.about = "For each quarter".into();
    let site = template("12", "Minutes", From::Site);
    let own_ones = template("com.x:notes", "Notes", From::Blueprint);
    *made.all.lock().unwrap() = vec![own, site, own_ones];
    let ask = made.clone();
    with(&mut app, |shell, _, _| shell.wiki.templates.ask = Some(ask));
    (app, made)
}

fn chooses(app: &mut TestApp, name: &str) {
    let list = with(app, |shell, _, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).editor.is_some()
    });
    assert!(list);
    click_id(app, "template-search");
    type_text(app, name);
    settle(app);
    press(app, "enter");
    settle(app);
}

fn shown(app: &mut TestApp) -> String {
    words(app)
}

#[gpui_kit::test]
fn a_new_page_starts_from_one(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    // It is there by itself, and the keyboard is in the title.
    assert!(is_on_screen(&mut app, "templates"));
    type_text(&mut app, "Roof");
    chooses(&mut app, "our pl");
    assert!(shown(&mut app).contains("Goal"));
    assert!(!is_on_screen(&mut app, "templates"));
    let title = editor(&mut app);
    let title = app.window(|_, cx| title.read(cx).title_now(cx).to_string());
    assert_eq!(title, "Roof");
    let labels = wiki(&mut app, |store| {
        let edits = store.edits().unwrap().into_iter();
        edits.filter(|it| it.content == id).count()
    });
    assert_eq!(labels, 1, "its label goes along");
    // The list isn't asked again for every page.
    create(&mut app, "Page");
    let asked = made.asked.lock().unwrap().clone();
    assert_eq!(asked.iter().filter(|it| *it == "refresh").count(), 1);
}

#[gpui_kit::test]
fn list_goes_away_when_someone_writes(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx);
    go(&mut app, 2);
    create(&mut app, "Page");
    press(&mut app, "enter");
    type_text(&mut app, "words");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "templates"));
    // The menu has it again, and then it stays while someone writes.
    click_id(&mut app, "more-publishing");
    click_in_menu(&mut app, "Start from a template");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "templates"));

    // What is there only goes when someone says so, and undo brings it back.
    chooses(&mut app, "minutes");
    assert_eq!(shown(&mut app), "words");
    app.click("cancel");
    settle(&mut app);
    assert_eq!(shown(&mut app), "words");
    click_id(&mut app, "use-template");
    settle(&mut app);
    app.click("ok");
    settle(&mut app);
    assert!(shown(&mut app).contains("Goal"));
    press(&mut app, "secondary-z");
    settle(&mut app);
    assert_eq!(shown(&mut app), "words", "one step back");
}

#[gpui_kit::test]
fn asks_the_answers(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    let variables = [
        ("Who", Kind::Line),
        ("Kind", Kind::Choice(vec!["Red".into(), "Blue".into()])),
    ];
    made.all.lock().unwrap()[0].variables = variables
        .into_iter()
        .map(|(name, kind)| Variable {
            name: name.into(),
            kind,
        })
        .collect();
    let body = text(
        "",
        vec![line("Plan of JirstAnswer0Here in JirstAnswer1Here")],
        1,
    );
    made.bodies.lock().unwrap().push_back(Ok(body.doc));
    go(&mut app, 2);
    create(&mut app, "Page");
    chooses(&mut app, "our plan");
    // The keyboard is in the first field, and Enter goes on.
    assert!(is_on_screen(&mut app, "template-form"));
    type_text(&mut app, "Sam");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(shown(&mut app), "Plan of Sam in Red");
}

#[gpui_kit::test]
fn convert_fails(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    let failed = || Err(Asked::Unexpected("a conversion that is FAILED".into()).into());
    made.bodies.lock().unwrap().push_back(failed());
    go(&mut app, 2);
    create(&mut app, "Page");
    chooses(&mut app, "our plan");
    assert!(is_on_screen(&mut app, "template-problem"));
    assert_eq!(shown(&mut app), "", "nothing half in the page");
    // It works the next time.
    click_id(&mut app, "template-again");
    settle(&mut app);
    click_id(&mut app, "use-template");
    settle(&mut app);
    assert!(shown(&mut app).contains("Goal"));
}

fn page_with_a_button(app: &mut TestApp, template: &str) {
    let value = |it: &str| json!({"value": it});
    let button = json!({"type": "extension", "attrs": {
        "extensionType": "com.atlassian.confluence.macro.core",
        "extensionKey": "create-from-template",
        "parameters": {"macroParams": {"templateId": value(template), "templateName": value(template),
            "title": value("Plan of @spaceKey"), "buttonLabel": value("Make a plan")}}}});
    wiki(app, |store| {
        store.put_content(&[content(40, "Plans")]).unwrap();
        store.put_text(40, &text("Plans", vec![button], 1)).unwrap();
    });
    go(app, 40);
    click_label(app, "Make a plan");
    settle(app);
    settle(app);
}

/// Of another space, also when there was no connection at first.
#[gpui_kit::test]
fn button_with_a_template_of_elsewhere(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    let other = template("21", "Of theirs", From::Space("8".into()));
    made.others.lock().unwrap().push(other);
    *made.is_offline.lock().unwrap() = true;
    page_with_a_button(&mut app, "21");
    assert_eq!(shown(&mut app), "");
    *made.is_offline.lock().unwrap() = false;
    click_id(&mut app, "ask-templates-again");
    settle(&mut app);
    settle(&mut app);
    assert!(shown(&mut app).contains("Goal"));
    // The lists are fresh now, and still don't have it.
    page_with_a_button(&mut app, "21");
    assert!(shown(&mut app).contains("Goal"));
}

#[gpui_kit::test]
fn button_of_a_page(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx);
    page_with_a_button(&mut app, "11");
    assert_ne!(main(&mut app), Some(40));
    let title = editor(&mut app);
    let title = app.window(|_, cx| title.read(cx).title_now(cx).to_string());
    assert!(title.starts_with("Plan of "), "{title}");
    let parent = on_page(&mut app, |it, _| it.first.unwrap().spot.parent);
    assert_eq!(parent, Some(40));
    assert!(shown(&mut app).contains("Goal"));
}

fn screen(app: &mut TestApp, space: Option<u64>) {
    with(app, |shell, window, cx| {
        shell.go(templates::screen(space), window, cx);
    });
    settle(app);
}

#[gpui_kit::test]
fn writes_one(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    screen(&mut app, Some(7));
    click_id(&mut app, "new-space-template");
    settle(&mut app);
    // Without a name it stays here.
    type_text(&mut app, "Plan");
    press(&mut app, "enter");
    type_text(&mut app, "For /variable");
    press(&mut app, "enter");
    settle(&mut app);
    type_text(&mut app, "Who");
    press(&mut app, "enter");
    settle(&mut app);
    stored(&mut app);
    let says = |app: &mut TestApp| {
        wiki(app, |store| {
            let mut all = store.template_drafts().unwrap();
            all.pop().map(|it| it.1.says)
        })
    };
    let kept = says(&mut app).unwrap();
    assert_eq!(kept.name, "Plan");
    let wanted = variable("Who", &Kind::Line)["parameters"].clone();
    let inline = &kept.doc["content"][0]["content"];
    assert_eq!(inline[0]["text"], "For ");
    assert_eq!(inline[1]["attrs"]["parameters"], wanted);

    // Someone else has the name. Nothing is lost.
    let mut saves = made.saves.lock().unwrap();
    saves.push_back(Ok(Saved::NameTaken));
    saves.push_back(Ok(Saved::Done(template(
        "13",
        "Plan",
        From::Space("7".into()),
    ))));
    drop(saves);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(has_label(
        &mut app,
        "Name, Another template here has this name"
    ));
    assert!(says(&mut app).is_some());
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(says(&mut app).is_none());
    assert!(is_on_screen(&mut app, "templates"));
    assert_eq!(made.sent.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn conflict_keeps_both_until_someone_chooses(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    screen(&mut app, Some(7));
    with(&mut app, |shell, _, cx| {
        shell.edit_template("11".into(), cx)
    });
    settle(&mut app);
    // It has a name, so the keyboard is in the text.
    type_text(&mut app, "mine ");
    let theirs = Seen {
        says: Says {
            name: "Our plan".into(),
            about: String::new(),
            labels: Vec::new(),
            doc: text("", vec![line("theirs")], 1).doc,
        },
        storage: "<p>theirs</p>".into(),
    };
    let mut saves = made.saves.lock().unwrap();
    saves.push_back(Ok(Saved::Conflict(Box::new(theirs.clone()))));
    saves.push_back(Ok(Saved::Done(template(
        "11",
        "Our plan",
        From::Space("7".into()),
    ))));
    drop(saves);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    click_id(&mut app, "save-mine");
    settle(&mut app);
    let sent = made.sent.lock().unwrap();
    assert_eq!(sent[1].on.as_ref().unwrap().storage, theirs.storage);
    assert!(sent[1].says.doc.to_string().contains("mine"));
}

/// Saving put what someone else did in the draft. The screen may not store its own over that.
#[gpui_kit::test]
fn shows_what_someone_else_did(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    screen(&mut app, Some(7));
    with(&mut app, |shell, _, cx| {
        shell.edit_template("11".into(), cx)
    });
    settle(&mut app);
    type_text(&mut app, "mine ");
    *made.merged.lock().unwrap() = Some(Says {
        name: "Their name".into(),
        about: "For each quarter".into(),
        labels: vec!["plan".into()],
        doc: text("", vec![line("mine old"), line("theirs")], 1).doc,
    });
    let refused = Err(Asked::Offline.into());
    made.saves.lock().unwrap().push_back(refused);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    type_text(&mut app, "more ");
    stored(&mut app);
    let says = wiki(&mut app, |store| {
        store.template_drafts().unwrap().remove(0).1.says
    });
    assert_eq!(says.name, "Their name");
    let doc = says.doc.to_string();
    assert!(doc.contains("theirs") && doc.contains("more "), "{doc}");
}

#[gpui_kit::test]
fn draft_of_a_lost_space(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx);
    wiki(&mut app, |store| {
        let mut draft = TemplateDraft::new(Some(7), None);
        draft.says.name = "Half".into();
        store.add_template_draft(&draft).unwrap();
        store.remove_spaces(&[7]).unwrap();
    });
    screen(&mut app, None);
    assert!(has_label(&mut app, "Go on with Half"));
}

#[gpui_kit::test]
fn only_changes_what_someone_may(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx);
    screen(&mut app, Some(7));
    // Of the space, not of the site and never those of Confluence.
    assert!(has_label(&mut app, "Edit Our plan"));
    assert!(!has_label(&mut app, "Edit Minutes"));
    assert!(!has_label(&mut app, "Delete Notes"));
    assert!(!is_on_screen(&mut app, "new-site-template"));
    click_label(&mut app, "Delete Our plan");
    app.click("cancel");
    settle(&mut app);
    let deleted = |made: &Made| {
        let asked = made.asked.lock().unwrap();
        asked.iter().any(|it| it.starts_with("delete"))
    };
    assert!(!deleted(&made));
    click_label(&mut app, "Delete Our plan");
    app.click("ok");
    settle(&mut app);
    assert!(deleted(&made));
}

#[gpui_kit::test]
fn a_star_stays(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx);
    screen(&mut app, Some(7));
    click_label(&mut app, "Star this template: Minutes");
    settle(&mut app);
    let stars = wiki(&mut app, |store| store.starred_templates().unwrap());
    assert!(stars.contains("12"));
    assert!(has_label(&mut app, "Remove star: Minutes"));
}

#[gpui_kit::test]
fn writes_an_instruction(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx);
    screen(&mut app, Some(7));
    click_id(&mut app, "new-space-template");
    settle(&mut app);
    type_text(&mut app, "Plan");
    press(&mut app, "enter");
    type_text(&mut app, "/instruction");
    press(&mut app, "enter");
    settle(&mut app);
    // It asks for its words.
    type_text(&mut app, "Write the goal");
    press(&mut app, "enter");
    settle(&mut app);
    stored(&mut app);
    let kept = wiki(&mut app, |store| store.template_drafts().unwrap().pop());
    let inline = &kept.unwrap().1.says.doc["content"][0]["content"];
    let wanted = json!({"type": "placeholder", "attrs": {"text": "Write the goal"}});
    assert_eq!(inline[0]["type"], wanted["type"]);
    assert_eq!(inline[0]["attrs"]["text"], wanted["attrs"]["text"]);
}

/// The press goes to the button and not to its row, which would take the keyboard.
#[gpui_kit::test]
fn question_before_deleting_has_the_keyboard(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx);
    screen(&mut app, Some(7));
    click_label(&mut app, "Delete Our plan");
    settle(&mut app);
    assert!(has_label(&mut app, "Delete for good"));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!has_label(&mut app, "Delete for good"));
}
