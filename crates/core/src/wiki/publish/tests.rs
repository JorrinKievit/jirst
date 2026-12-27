use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use serde_json::{Value, json};

use super::*;
use crate::{
    fake_wiki::{Plan, Trouble, doc},
    wiki::{
        BrowserAnswer, LayerKind,
        edits::{
            NotNow, Remark,
            tests::{Page, live_doc, page, rename_on_site},
        },
        layers::{close, editor, store},
        merge::Choice,
        sync::Part,
    },
};

fn bold(words: &str) -> Value {
    json!({"type": "paragraph", "content": [
        {"type": "text", "text": words, "marks": [{"type": "strong"}]}]})
}

fn p(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

fn blocks(all: &[Value]) -> Value {
    json!({"type": "doc", "version": 1, "content": all})
}

/// What someone has in the browser.
fn in_browser(page: &Page, text: Value) {
    let line = format!("PUT /wiki/api/v2/pages/{}", page.id);
    let body = json!({"id": page.id.to_string(), "status": "draft", "title": "Plan",
        "version": {"number": 1},
        "body": {"representation": "atlas_doc_format", "value": text.to_string()}});
    assert_eq!(page.kim.send(&line, body).0, 200);
}

fn browser(page: &Page) -> Option<Vec<String>> {
    let line = format!(
        "GET /wiki/api/v2/pages/{}?get-draft=true&body-format=atlas_doc_format",
        page.id
    );
    let (status, answer) = page.kim.send(&line, Value::Null);
    let text = answer["body"]["atlas_doc_format"]["value"].as_str()?;
    (status == 200).then(|| words(&serde_json::from_str(text).unwrap()))
}

fn words(doc: &Value) -> Vec<String> {
    crate::wiki::edits::tests::paragraphs(doc)
}

fn has_mark(doc: &Value, mark: &str) -> bool {
    doc.to_string().contains(&format!("\"{mark}\""))
}

fn answer_all(merge: &mut crate::wiki::merge::Merge, choice: Choice) {
    (0..merge.both.len()).for_each(|n| merge.choose(n, choice));
}

#[test]
fn both_changed_different_blocks() {
    let mut page = page(&["a", "b", "c"]);
    page.write(&["a, mine", "b", "c"]);
    let (id, now) = (page.id, page.now());
    page.store().publish(id, "a note", now).unwrap().unwrap();
    let shown = page.store().shown(id).unwrap().unwrap();
    assert_eq!(words(&shown.doc)[0], "a, mine", "it shows at once");
    page.kim.publish(id, doc(&["a", "b", "c, theirs"]));
    page.send();
    assert_eq!(page.site(), ["a, mine", "b", "c, theirs"]);
    assert_eq!(page.versions(), 3);
    assert_eq!(page.on_site()["version"]["message"], "a note");
    page.assert_done();
    assert_eq!(page.store().remarks(id).unwrap(), []);
}

#[test]
fn both_changed_one_block() {
    let mut page = page(&["red", "b"]);
    page.put(&["green", "b"]);
    page.kim.publish(page.id, doc(&["blue", "b"]));
    page.send();
    assert_eq!(page.states(), [WikiState::Conflict]);
    assert_eq!((page.site()[0].as_str(), page.puts()), ("blue", 0));
    assert_eq!(page.draft_words().unwrap(), ["green", "b"]);

    // Kim takes it back, so nothing is asked any more.
    page.kim.publish(page.id, doc(&["red", "b"]));
    page.it.only(Part::Changes);
    assert_eq!(page.site(), ["green", "b"]);
    page.assert_done();
}

#[test]
fn solved_once() {
    let mut page = page(&["red", "b"]);
    page.put(&["green", "b"]);
    let id = page.id;
    page.kim.publish(id, doc(&["blue", "b"]));
    page.send();
    let mut asked = page.store().conflict(id).unwrap().unwrap();
    assert_eq!(page.store().solve(id, &asked).unwrap(), None);
    asked.choose(0, Choice::Mine);
    page.store().solve(id, &asked).unwrap().unwrap();
    assert_eq!(page.states(), [WikiState::Waiting]);
    page.send();
    assert_eq!((page.site()[0].as_str(), page.versions()), ("green", 3));
    page.assert_done();
}

#[test]
fn typed_after_publish() {
    let mut page = page(&["a", "b"]);
    page.put(&["a", "b", "mine"]);
    let id = page.id;
    // Kim is first, while the request is on its way.
    page.kim.clone().publish(id, doc(&["a", "b"]));
    page.it
        .wiki
        .before(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            wiki.other_person().publish(id, doc(&["a", "kim", "b"]));
        });
    page.write(&["a", "b", "mine", "typed on"]);
    page.send();
    assert_eq!(page.site(), ["a", "kim", "b", "mine"]);
    assert_eq!(
        page.draft_words().unwrap(),
        ["a", "kim", "b", "mine", "typed on"]
    );
    page.publish();
    page.send();
    assert_eq!(page.site(), ["a", "kim", "b", "mine", "typed on"]);
    page.assert_done();
}

/// The editor is open, and has letters that aren't stored when the answer comes.
#[test]
fn typed_while_the_answer_comes() {
    let mut page = page(&["a", "b"]);
    let sent = page.put(&["a", "b", "mine"]);
    let id = page.id;
    let on = page.draft().unwrap();
    page.kim.publish(id, doc(&["kim", "a", "b"]));
    page.send();
    assert_eq!(page.store().edit(sent).unwrap(), None);
    let now = page.now();
    let text = Text {
        doc: doc(&["a", "b", "mine", "letters"]),
        ..on.clone()
    };
    let act =
        |all: &mut Vec<_>, site: Option<&Text>| store(all, site, editor(id, Some(on), text, now));
    page.store().change_layers(id, act).unwrap();
    let all = page.store().layers(id).unwrap();
    let expected = ["kim", "a", "b", "mine", "letters"];
    assert_eq!(all.last().unwrap().kind, LayerKind::Editor);
    assert!(all.iter().all(|it| words(&it.text.doc) == expected));
    assert_eq!(all.len(), 2);
}

#[test]
fn answer_lost_after() {
    let mut page = page(&["a"]);
    page.put(&["a", "b"]);
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.send();
    assert_eq!(page.states(), [WikiState::Sending]);
    let edit = page.store().edits().unwrap()[0].id;
    assert_eq!(page.store().drop_edit(edit).unwrap(), Err(NotNow::OnItsWay));
    page.it.restart();
    page.wait(1);
    page.send();
    assert_eq!((page.versions(), page.puts()), (2, 1));
    page.assert_done();
}

/// Not there for a while, and then it goes again. It doesn't count as gone before that.
#[test]
fn request_lost() {
    let mut page = page(&["a"]);
    page.put(&["a", "b"]);
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    page.wait(1);
    page.send();
    assert_eq!((page.versions(), page.puts()), (1, 1));
    page.wait(2);
    page.send();
    assert_eq!((page.versions(), page.puts()), (2, 2));
    page.assert_done();
}

#[test]
fn answer_lost_and_someone_published() {
    let mut page = page(&["a", "b"]);
    page.put(&["a", "b", "mine"]);
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.send();
    page.kim.publish(page.id, doc(&["a, kim", "b", "mine"]));
    page.wait(1);
    page.send();
    assert_eq!(page.site(), ["a, kim", "b", "mine"]);
    assert_eq!((page.versions(), page.puts()), (3, 1));
    page.assert_done();
}

/// The same when it was never there, and Kim's version is the next one.
#[test]
fn request_lost_and_someone_published() {
    let mut page = page(&["a", "b"]);
    page.put(&["a", "b", "mine"]);
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    page.kim.publish(page.id, doc(&["a, kim", "b"]));
    page.wait(1);
    page.send();
    assert_eq!(page.site(), ["a, kim", "b", "mine"]);
    page.assert_done();
}

#[test]
fn dropped_mark() {
    let mut page = page(&["a", "b"]);
    let mut odd = p("a");
    odd["attrs"] = json!({"odd": "yes"});
    page.write_doc(blocks(&[odd, p("b, mine")]));
    page.publish();
    page.send();
    let id = page.id;
    assert_eq!(page.site(), ["a", "b, mine"]);
    assert_eq!(page.states(), []);
    assert_eq!(
        page.store().remarks(id).unwrap(),
        [Remark::ChangedByConfluence]
    );
    let draft = page.draft().unwrap();
    assert_eq!(draft.doc["content"][0]["attrs"]["odd"], "yes");
    page.store().clear_remarks(id).unwrap();
    assert_eq!(page.store().remarks(id).unwrap(), []);
}

#[test]
fn changed_by_confluence() {
    let mut page = page(&["a"]);
    let table = |width: u64| {
        let cell = json!({"type": "tableCell", "attrs": {"colwidth": [width]},
            "content": [p("cell")]});
        json!({"type": "table", "content": [{"type": "tableRow", "content": [cell]}]})
    };
    page.it.wiki.on_save(|doc| {
        let text = doc.to_string().replace("333", "334");
        *doc = serde_json::from_str(&text).unwrap();
    });
    page.write_doc(blocks(&[p("a"), table(333)]));
    page.publish();
    page.send();
    let id = page.id;
    assert_eq!(page.states(), []);
    assert_eq!(
        page.store().remarks(id).unwrap(),
        [Remark::ChangedByConfluence]
    );
    assert_eq!(page.store().conflict(id).unwrap(), None);
    assert!(page.draft().unwrap().doc.to_string().contains("333"));
    assert!(page.it.wiki.text(id).to_string().contains("334"));
}

/// Someone sets a status, which makes a version with the same text.
#[test]
fn status_during_a_draft() {
    let mut page = page(&["a"]);
    page.write(&["a", "words"]);
    let line = format!(
        "PUT /wiki/rest/api/content/{}/state?status=current",
        page.id
    );
    let state = json!({"name": "Ready", "color": "#36B37E"});
    let (status, answer) = page.kim.send(&line, state);
    assert_eq!(status, 200, "{answer}");
    page.it.only(Part::Changes);
    assert_eq!(page.draft_words().unwrap(), ["a", "words"]);
    page.publish();
    page.send();
    assert_eq!(page.site(), ["a", "words"]);
    page.assert_done();
}

#[test]
fn typed_on_in_the_same_paragraph() {
    let mut page = page(&["first line of it. second line.", "b"]);
    page.put(&["first line of it. second line, mine.", "b"]);
    page.write(&["first line of it. second line, mine and more.", "b"]);
    let id = page.id;
    page.it
        .wiki
        .after(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            let text = doc(&["first line of it, kim. second line, mine.", "b"]);
            wiki.other_person().publish(id, text);
        });
    page.finish();
    assert_eq!(page.states(), []);
    let asked = page.store().conflict(id).unwrap().unwrap();
    assert_eq!(asked.both.len(), 1);
    assert_eq!(page.draft_words().unwrap().len(), 2);
    let now = page.now();
    assert_eq!(
        page.store().publish(id, "", now).unwrap(),
        Err(NotNow::SolveFirst)
    );
}

/// My request never arrives, and this account makes a version with less in it elsewhere.
#[test]
fn request_lost_and_i_delete_elsewhere() {
    let mut page = page(&["a", "b", "c"]);
    page.put(&["a", "b", "c", "mine"]);
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    page.it.wiki.publish(page.id, doc(&["a", "c"]));
    page.it.restart();
    page.finish();
    assert_eq!(page.site(), ["a", "c", "mine"]);
    page.assert_done();

    // The same with a tick by this account.
    let task = |state: &str| {
        json!({"type": "taskList", "attrs": {"localId": "l"}, "content": [{"type": "taskItem",
            "attrs": {"localId": "t", "state": state},
            "content": [{"type": "text", "text": "do it"}]}]})
    };
    page.it
        .wiki
        .publish(page.id, blocks(&[p("a"), task("TODO")]));
    page.it.only(Part::Changes);
    page.write_doc(blocks(&[bold("a"), task("TODO")]));
    page.publish();
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    page.it
        .wiki
        .publish(page.id, blocks(&[p("a"), task("DONE")]));
    page.finish();
    let site = page.it.wiki.text(page.id);
    assert!(has_mark(&site, "strong") && has_mark(&site, "DONE"));
}

#[test]
fn request_lost_and_only_formatting() {
    let date = |at: &str| json!({"type": "paragraph", "content": [{"type": "date", "attrs": {"timestamp": at}}]});
    let (monday, friday) = ("1798416000000", "1798761600000");
    for is_live in [false, true] {
        let mut page = if is_live {
            live_doc(&["x"])
        } else {
            page(&["x"])
        };
        page.it
            .wiki
            .publish(page.id, blocks(&[bold("a"), date(monday), bold("b")]));
        page.it.only(Part::Changes);
        page.write_doc(blocks(&[p("a"), date(friday), bold("b")]));
        page.publish();
        page.it.wiki.trouble(Trouble::LoseBefore);
        page.send();
        // In the browser they take the other bold away.
        page.it
            .wiki
            .publish(page.id, blocks(&[bold("a"), date(monday), p("b")]));
        page.finish();
        let id = page.id;
        let site = page.it.wiki.text(id);
        let top = page.draft().map_or(site, |it| it.doc);
        assert!(
            !has_mark(&top, "strong") && has_mark(&top, friday),
            "{is_live} {top}"
        );
        assert_eq!(page.states(), []);
        if page.draft().is_some() {
            page.publish();
            page.finish();
        }
        assert!(!has_mark(&page.it.wiki.text(id), "strong"));
    }
}

#[test]
fn refused_then_shorter() {
    let mut page = page(&["a"]);
    page.put(&["a", "far too long"]);
    let why = "The text is too long";
    page.it.wiki.trouble(Trouble::Refuse(400, why));
    page.send();
    assert_eq!(page.states(), [WikiState::Refused(Why::Said(why.into()))]);
    page.wait(30);
    page.send();
    assert_eq!(page.puts(), 1, "not by itself");
    assert_eq!(page.draft_words().unwrap(), ["a", "far too long"]);
    page.put(&["a", "short"]);
    assert_eq!(page.states(), [WikiState::Waiting]);
    page.send();
    assert_eq!(page.site(), ["a", "short"]);
    page.assert_done();
}

#[test]
fn late_arrival() {
    let mut page = page(&["a", "b", "c"]);
    page.put(&["a", "b", "c", "mine"]);
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    page.wait(3);
    // It comes in just before the second try, and Kim removes a paragraph.
    let id = page.id;
    page.it
        .wiki
        .before(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            assert_eq!(wiki.arrive_late().0, 200);
            wiki.other_person().publish(id, doc(&["a", "c", "mine"]));
        });
    page.finish();
    assert_eq!(page.site(), ["a", "c", "mine"]);
    assert_eq!(page.versions(), 3);
    page.assert_done();
}

#[test]
fn comment_deleted_while_sending() {
    let mut page = page(&["alpha beta", "b"]);
    let id = page.id;
    let comment = page.kim.inline_comment(id, "alpha", "why?");
    page.it.look_open(id);
    page.put(&["alpha beta", "b", "mine"]);
    page.write(&["alpha beta", "b", "mine", "more"]);
    page.it
        .wiki
        .after(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            let line = format!("DELETE /wiki/api/v2/inline-comments/{comment}");
            assert_eq!(wiki.other_person().send(&line, Value::Null).0, 204);
        });
    page.finish();
    page.it.look_open(id);
    assert_eq!(page.states(), []);
    let site = has_mark(&page.it.wiki.text(id), "annotation");
    assert_eq!(has_mark(&page.draft().unwrap().doc, "annotation"), site);
}

/// Its mark is in the text without a new version, and nothing synced in between.
#[test]
fn comment_while_editing() {
    let mut page = page(&["alpha beta", "b"]);
    page.put(&["alpha beta", "b", "mine"]);
    page.kim.inline_comment(page.id, "alpha", "why?");
    page.send();
    assert!(has_mark(&page.it.wiki.text(page.id), "annotation"));
    assert_eq!(page.versions(), 2);
    page.assert_done();
}

#[test]
fn comment_between_get_and_put() {
    for (trouble, restarts) in [(None, false), (Some(Trouble::LoseAfter), true)] {
        let mut page = page(&["alpha beta", "b"]);
        page.put(&["alpha beta", "b", "mine"]);
        let id = page.id;
        page.it
            .wiki
            .before(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
                wiki.other_person().inline_comment(id, "alpha", "why?");
            });
        trouble.into_iter().for_each(|it| page.it.wiki.trouble(it));
        page.send();
        if restarts {
            page.it.restart();
        }
        page.finish();
        assert!(has_mark(&page.it.wiki.text(id), "annotation"), "{restarts}");
        assert_eq!(page.site(), ["alpha beta", "b", "mine"]);
        assert!(has_mark(
            &page.store().text(id).unwrap().unwrap().doc,
            "annotation"
        ));
        page.assert_done();
    }
}

/// What went wrong before the text arrived doesn't count for putting the comment back.
#[test]
fn comment_after_many_tries() {
    let mut page = page(&["alpha beta", "b"]);
    page.put(&["alpha beta", "b", "mine"]);
    let id = page.id;
    let line = format!("GET /wiki/api/v2/pages/{id}");
    for _ in 0..MOST_TIDYING {
        page.it.wiki.trouble_at(&line, Trouble::Refuse(500, "oops"));
        page.send();
        page.wait(6);
    }
    assert_eq!(page.store().edits().unwrap()[0].tries, MOST_TIDYING);
    page.it
        .wiki
        .before(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            wiki.other_person().inline_comment(id, "alpha", "why?");
        });
    page.it.wiki.before(1, "inline-comments", |wiki| {
        wiki.trouble(Trouble::Refuse(500, "oops"));
    });
    page.finish();
    assert!(has_mark(&page.it.wiki.text(id), "annotation"));
    page.assert_done();
}

/// Confluence doesn't take the text with the comment in it, at once or each time.
#[test]
fn comment_that_cant_go_back() {
    for (status, times) in [(400, 1), (500, MOST_TIDYING + 1)] {
        let mut page = page(&["alpha beta", "b"]);
        page.put(&["alpha beta", "b", "mine"]);
        let id = page.id;
        let line = format!("PUT /wiki/api/v2/pages/{id}");
        page.it.wiki.before(1, &line, move |wiki| {
            wiki.other_person().inline_comment(id, "alpha", "why?");
        });
        let again = line.clone();
        page.it.wiki.after(1, &line, move |wiki| {
            for _ in 0..times {
                wiki.trouble_at(&again, Trouble::Refuse(status, "no"));
            }
        });
        page.it.events();
        for _ in 0..=times {
            page.send();
            page.wait(6);
        }
        assert_eq!(page.states(), [], "{status}");
        let told = page.it.events();
        let lost = told.iter().filter_map(|it| match it {
            WikiEvent::CommentsLost(page, marks) => Some((*page, marks.len())),
            _ => None,
        });
        assert_eq!(lost.collect::<Vec<_>>(), [(id, 1)], "{status}");
    }
}

#[test]
fn answer_lost_then_kim_edits_and_adds() {
    let mut page = page(&["a", "b"]);
    page.put(&["a", "b", "mine"]);
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.send();
    page.kim
        .publish(page.id, doc(&["a, kim", "b", "mine", "added"]));
    page.it.restart();
    page.write(&["a", "b", "mine", "and more"]);
    page.publish();
    page.finish();
    let site = page.site();
    for word in ["a, kim", "b", "mine", "added", "and more"] {
        assert_eq!(site.iter().filter(|it| *it == word).count(), 1, "{site:?}");
    }
    page.assert_done();
}

#[test]
fn dropped_attribute_and_comment_between() {
    let mut page = page(&["alpha beta", "b"]);
    let mut odd = p("b");
    odd["attrs"] = json!({"odd": "yes"});
    page.write_doc(blocks(&[p("alpha beta"), odd, p("mine")]));
    page.publish();
    let id = page.id;
    page.it
        .wiki
        .before(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            wiki.other_person().inline_comment(id, "alpha", "why?");
        });
    for _ in 0..2 {
        page.finish();
        assert!(has_mark(&page.it.wiki.text(id), "annotation"));
        let draft = page.draft().unwrap().doc;
        assert!(has_mark(&draft, "odd") && has_mark(&draft, "annotation"));
        page.publish();
    }
}

#[test]
fn publish_label_delete_publish() {
    let mut page = page(&["a", "b"]);
    page.put(&["a", "b", "mine"]);
    page.add("label", "x").unwrap();
    page.put(&["a", "mine"]);
    assert_eq!(page.states().len(), 3);
    page.send();
    assert_eq!(
        (page.site(), page.versions()),
        (vec!["a".into(), "mine".into()], 3)
    );
    page.assert_done();
}

#[test]
fn two_publishes_one_sentence() {
    let mut page = page(&["a"]);
    let picture = json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [
        {"type": "media", "attrs": {"type": "external", "url": "https://example.com/a.png"}}]});
    page.write_doc(blocks(&[p("a sentence"), picture.clone()]));
    page.publish();
    page.add("label", "x").unwrap();
    page.write_doc(blocks(&[p("a sentence that goes on"), picture]));
    page.publish();
    page.send();
    assert_eq!(page.site()[0], "a sentence that goes on");
    assert_eq!(page.states(), []);
    let id = page.id;
    assert_eq!(page.store().conflict(id).unwrap(), None);
}

/// The last one that didn't go out is replaced, with its comment.
#[test]
fn publishing_twice() {
    let mut page = page(&["a"]);
    page.write(&["a", "b"]);
    let (id, now) = (page.id, page.now());
    page.store().publish(id, "first", now).unwrap().unwrap();
    page.put(&["a", "b", "c"]);
    assert_eq!(page.states().len(), 1);
    assert_eq!(
        page.store().publish(id, "", now).unwrap(),
        Err(NotNow::Nothing)
    );
    page.send();
    assert_eq!(page.on_site()["version"]["message"], "first");
    assert_eq!((page.site().len(), page.versions()), (3, 2));
}

#[test]
fn cancel_a_publish() {
    let mut page = page(&["a"]);
    let edit = page.put(&["a", "b"]);
    page.store().drop_edit(edit).unwrap().unwrap();
    let id = page.id;
    assert_eq!(page.store().layers(id).unwrap()[0].kind, LayerKind::Draft);
    page.send();
    assert_eq!((page.puts(), page.draft_words().unwrap().len()), (0, 2));
}

#[test]
fn publish_restrict_publish() {
    for plan in [Plan::Paid, Plan::Free] {
        let mut page = page(&["a"]);
        page.it.wiki.plan(plan);
        page.put(&["a", "public"]);
        page.add("restrict", "").unwrap();
        page.put(&["a", "public", "secret"]);
        page.finish();
        let is_restricted = plan == Plan::Paid;
        let last = page.site().last().unwrap().clone();
        assert_eq!(last, if is_restricted { "secret" } else { "public" });
        assert_eq!(page.states().len(), if is_restricted { 0 } else { 2 });
        let all = page.it.asked("PUT ");
        assert!(all[1].contains("restriction-state"), "{all:?}");
    }
}

#[test]
fn conflict_before_a_restriction() {
    let mut page = page(&["red", "b"]);
    page.it.wiki.plan(Plan::Paid);
    page.put(&["green", "b"]);
    page.add("restrict", "").unwrap();
    page.put(&["green", "b", "secret"]);
    let id = page.id;
    page.kim.publish(id, doc(&["blue", "b"]));
    page.send();
    assert_eq!(page.states()[0], WikiState::Conflict);
    let mut asked = page.store().conflict(id).unwrap().unwrap();
    assert!(!asked.doc.to_string().contains("secret"));
    asked.choose(0, Choice::Each);
    page.store().solve(id, &asked).unwrap().unwrap();
    page.it.wiki.before(1, "restriction-state", move |wiki| {
        assert!(!wiki.text(id).to_string().contains("secret"));
    });
    page.finish();
    assert_eq!(page.site(), ["green", "blue", "b", "secret"]);
    page.assert_done();
}

#[test]
fn dead_login() {
    let mut page = page(&["a"]);
    page.put(&["a", "b"]);
    let id = page.id;
    page.it
        .wiki
        .before(1, &format!("PUT /wiki/api/v2/pages/{id}"), |wiki| {
            wiki.sign_out()
        });
    let halt = page.send_in_vain();
    assert!(matches!(halt, Halt::Asked(Asked::SignIn)));
    assert_eq!(page.states(), [WikiState::Waiting]);
    assert_eq!(page.store().edits().unwrap()[0].tries, 0);
    page.it.wiki.sign_in();
    page.it.restart();
    page.send();
    assert_eq!((page.site().len(), page.versions()), (2, 2));
    page.assert_done();
}

#[test]
fn renamed_meanwhile() {
    let mut page = page(&["a"]);
    page.put(&["a", "b"]);
    rename_on_site(&page, "Better");
    page.send();
    assert_eq!((page.title(), page.site().len()), ("Better".into(), 2));
    page.assert_done();

    page.write_titled(Some("Mine"), doc(&["a", "b", "c"]));
    page.publish();
    rename_on_site(&page, "Theirs");
    page.send();
    assert_eq!(page.states(), [WikiState::Conflict]);
    assert_eq!(page.title(), "Theirs");
}

#[test]
fn my_own_rename() {
    let mut page = page(&["a"]);
    page.write(&["a", "b"]);
    let (id, now) = (page.id, page.now());
    page.store().rename(id, "Better", now).unwrap().unwrap();
    page.publish();
    let shown = page.store().shown(id).unwrap().unwrap();
    assert_eq!(
        (shown.title.as_str(), words(&shown.doc).len()),
        ("Better", 2)
    );
    page.send();
    assert_eq!((page.title(), page.site().len()), ("Better".into(), 2));
    page.assert_done();
}

#[test]
fn unpublished_in_the_browser() {
    let mut page = page(&["a", "b"]);
    in_browser(&page, doc(&["a", "b, browser", "new there"]));
    let edit = page.put(&["a, mine", "b"]);
    page.send();
    assert_eq!((page.states(), page.puts()), (vec![WikiState::Asks], 0));
    let mut changes = page.store().browser_changes(edit).unwrap().unwrap();
    assert_eq!(words(&changes.text.doc), ["a", "b, browser", "new there"]);
    assert_eq!(changes.merge.both.len(), 1);
    let now = page.now();
    let take = |merge: &crate::wiki::merge::Merge, page: &mut Page| {
        page.store()
            .answer_browser(edit, BrowserAnswer::Take(merge), now)
            .unwrap()
    };
    assert!(!take(&changes.merge, &mut page), "a place has no answer");
    answer_all(&mut changes.merge, Choice::Theirs);
    assert!(take(&changes.merge, &mut page));
    page.finish();
    assert_eq!(page.site(), ["a, mine", "b, browser", "new there"]);
    assert_eq!(browser(&page).unwrap(), page.site());
    page.assert_done();
}

/// Someone publishes the old changes in the browser afterwards.
#[test]
fn publish_mine() {
    for is_lost in [false, true] {
        let mut page = page(&["a", "b"]);
        in_browser(&page, doc(&["a", "b", "browser"]));
        let edit = page.put(&["a", "b", "mine"]);
        page.send();
        let now = page.now();
        let store = page.store();
        assert!(
            store
                .answer_browser(edit, BrowserAnswer::Mine, now)
                .unwrap()
        );
        if is_lost {
            page.it.wiki.trouble(Trouble::LoseAfter);
            page.send();
            page.it.restart();
        }
        page.finish();
        assert_eq!(page.site(), ["a", "b", "mine"]);
        page.assert_done();
        let left = browser(&page).unwrap();
        let left: Vec<&str> = left.iter().map(String::as_str).collect();
        page.kim.publish(page.id, doc(&left));
        assert_eq!(page.site(), ["a", "b", "mine"], "{is_lost}");
    }
}

#[test]
fn take_along_then_browser_publishes() {
    for is_lost in [false, true] {
        let mut page = page(&["a", "b"]);
        in_browser(&page, doc(&["a", "b", "browser"]));
        let edit = page.put(&["mine", "a", "b"]);
        page.send();
        let changes = page.store().browser_changes(edit).unwrap().unwrap();
        assert!(changes.merge.both.is_empty());
        let now = page.now();
        let answer = BrowserAnswer::Take(&changes.merge);
        assert!(page.store().answer_browser(edit, answer, now).unwrap());
        if is_lost {
            page.it.wiki.trouble(Trouble::LoseAfter);
            page.send();
            page.it.restart();
        }
        page.finish();
        let left = browser(&page).unwrap();
        let left: Vec<&str> = left.iter().map(String::as_str).collect();
        page.kim.publish(page.id, doc(&left));
        assert_eq!(page.site(), ["mine", "a", "b", "browser"], "{is_lost}");
    }
}

#[test]
fn old_browser_changes() {
    // The browser started from the first version, and Bob published a very different one.
    let mut page = page(&["one sentence", "b", "c"]);
    in_browser(&page, doc(&["one sentence", "b", "c", "browser"]));
    let bobs = ["one sentence by bob", "bob's paragraph", "b", "c"];
    page.kim.publish(page.id, doc(&bobs));
    page.it.only(Part::Changes);
    let edit = page.put(&["one sentence by bob", "bob's paragraph", "b", "c, mine"]);
    page.send();
    let mut changes = page.store().browser_changes(edit).unwrap().unwrap();
    // His paragraph is a question, and his sentence stays, because theirs is only old.
    assert_eq!(changes.merge.both.len(), 1);
    assert_eq!(changes.merge.both[0].theirs, None);
    answer_all(&mut changes.merge, Choice::Mine);
    let now = page.now();
    let answer = BrowserAnswer::Take(&changes.merge);
    assert!(page.store().answer_browser(edit, answer, now).unwrap());
    page.finish();
    let expected = [
        "one sentence by bob",
        "bob's paragraph",
        "b",
        "c, mine",
        "browser",
    ];
    assert_eq!(page.site(), expected);
}

/// The editor was open there once, before Kim published. Nobody typed.
#[test]
fn nothing_new_in_the_browser() {
    let mut page = page(&["a", "b"]);
    in_browser(&page, doc(&["a", "b"]));
    page.kim.publish(page.id, doc(&["a", "b", "kim"]));
    page.put(&["a, mine", "b"]);
    page.send();
    assert_eq!(page.site(), ["a, mine", "b", "kim"]);
    page.assert_done();
}

#[test]
fn browser_changed_after_the_answer() {
    let mut page = page(&["a"]);
    in_browser(&page, doc(&["a", "browser"]));
    let edit = page.put(&["a, mine"]);
    page.send();
    let now = page.now();
    let mine = || BrowserAnswer::Mine;
    assert!(page.store().answer_browser(edit, mine(), now).unwrap());
    in_browser(&page, doc(&["a", "browser and more"]));
    page.wait(11);
    page.send();
    assert_eq!(page.states(), [WikiState::Asks]);
    // More from the same person soon after the answer is under it, and stays theirs.
    let now = page.now();
    assert!(page.store().answer_browser(edit, mine(), now).unwrap());
    in_browser(&page, doc(&["a", "browser and more", "another"]));
    page.send();
    assert_eq!(
        (page.site(), page.states()),
        (vec!["a, mine".into()], vec![])
    );
    assert_eq!(browser(&page).unwrap().last().unwrap(), "another");
    let id = page.id;
    assert_eq!(
        page.store().remarks(id).unwrap(),
        [Remark::OldChangesInBrowser]
    );
}

/// What they type later can be made of words that the page has already.
#[test]
fn known_words_after_the_answer() {
    let was = ["Price is 10", "Do not ship"];
    for later in [
        &["Price is not 10", "Do not ship"][..],
        &["Price is 10", "Do not ship", "Do ship"],
        &["Price is 10", "Do not ship", "Price is 10"],
        &["Price is 10", "Do not ship Do ship"],
        &["Do not ship", "Price is 10"],
    ] {
        for takes in [false, true] {
            let mut page = page(&["Price is", "Do not ship"]);
            in_browser(&page, doc(&was));
            let edit = page.put(&["Price is", "Do not ship", "mine"]);
            page.send();
            let mut changes = page.store().browser_changes(edit).unwrap().unwrap();
            answer_all(&mut changes.merge, Choice::Theirs);
            let answer = match takes {
                true => BrowserAnswer::Take(&changes.merge),
                false => BrowserAnswer::Mine,
            };
            let now = page.now();
            assert!(page.store().answer_browser(edit, answer, now).unwrap());
            in_browser(&page, doc(later));
            page.finish();
            assert_eq!(page.states(), []);
            assert_eq!(browser(&page).unwrap(), later, "{takes}");
            let id = page.id;
            let remarks = page.store().remarks(id).unwrap();
            assert_eq!(remarks, [Remark::OldChangesInBrowser]);
        }
    }
}

#[test]
fn lost_answer_then_a_colleague_deletes() {
    let mut page = page(&["a"]);
    page.kim.publish(page.id, doc(&["a", "b"]));
    page.kim.publish(page.id, doc(&["a", "b", "c"]));
    page.put(&["a", "mine"]);
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.send();
    page.it.restart();
    assert!(page.site().contains(&"mine".into()));
    page.kim.publish(page.id, doc(&["a", "b", "c"]));
    page.finish();
    assert_eq!(page.site(), ["a", "b", "c"]);
    page.assert_done();
}

#[test]
fn page_in_the_trash() {
    let mut page = page(&["a"]);
    let edit = page.put(&["a", "b"]);
    let line = format!("DELETE /wiki/api/v2/pages/{}", page.id);
    assert_eq!(page.kim.send(&line, Value::Null).0, 204);
    page.send();
    assert_eq!(page.states(), [WikiState::Refused(Why::Trashed)]);
    assert_eq!(page.on_site()["status"], "trashed");
    assert_eq!(page.draft_words().unwrap(), ["a", "b"]);
    page.store().restore_and_publish(edit).unwrap();
    page.finish();
    assert_eq!(page.on_site()["status"], "current");
    assert_eq!(page.site(), ["a", "b"]);
    page.assert_done();
}

/// "Restore and publish" is about once, also when the publish still waits for something else.
#[test]
fn in_the_trash_again() {
    let mut page = page(&["red"]);
    let edit = page.put(&["green"]);
    let line = format!("DELETE /wiki/api/v2/pages/{}", page.id);
    assert_eq!(page.kim.send(&line, Value::Null).0, 204);
    page.send();
    page.store().restore_and_publish(edit).unwrap();
    let id = page.id;
    page.it
        .wiki
        .after(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            wiki.other_person().publish(id, doc(&["blue"]));
        });
    page.send();
    assert_eq!(page.states(), [WikiState::Conflict]);
    assert_eq!(page.kim.send(&line, Value::Null).0, 204);
    let mut asked = page.store().conflict(id).unwrap().unwrap();
    asked.choose(0, Choice::Mine);
    page.store().solve(id, &asked).unwrap().unwrap();
    page.finish();
    assert_eq!(page.states(), [WikiState::Refused(Why::Trashed)]);
    assert_eq!(page.on_site()["status"], "trashed");
}

/// The request got lost, and then the page went to the trash. Sending it again would bring it back.
#[test]
fn lost_and_then_in_the_trash() {
    let mut page = page(&["a"]);
    page.put(&["a", "b"]);
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    let line = format!("DELETE /wiki/api/v2/pages/{}", page.id);
    assert_eq!(page.kim.send(&line, Value::Null).0, 204);
    page.finish();
    assert_eq!(page.states(), [WikiState::Refused(Why::Trashed)]);
    assert_eq!(page.on_site()["status"], "trashed");

    let line = format!("{line}?purge=true");
    assert_eq!(page.kim.send(&line, Value::Null).0, 204);
    let edit = page.store().edits().unwrap()[0].id;
    page.store().retry(edit).unwrap();
    page.send();
    assert_eq!(page.states(), [WikiState::Refused(Why::Gone)]);
    assert_eq!(page.draft_words().unwrap(), ["a", "b"]);
}

#[test]
fn not_allowed() {
    let mut page = page(&["a"]);
    page.put(&["a", "b"]);
    page.it.wiki.trouble(Trouble::Refuse(403, "no"));
    page.send();
    assert_eq!(page.states(), [WikiState::Refused(Why::NotAllowed)]);
}

/// Never published, so it has one version until then.
#[test]
fn first_time() {
    for trouble in [None, Some(Trouble::LoseAfter), Some(Trouble::LoseBefore)] {
        let mut page = page(&["a"]);
        let text = json!({"representation": "atlas_doc_format", "value": doc(&["x"]).to_string()});
        let body = json!({"spaceId": page.it.space.to_string(), "status": "draft",
            "title": "New", "body": text});
        let (_, answer) = page.it.wiki.send("POST /wiki/api/v2/pages", body);
        page.id = answer["id"].as_str().unwrap().parse().unwrap();
        page.it.look_open(page.id);
        page.put(&["x", "y"]);
        trouble.into_iter().for_each(|it| page.it.wiki.trouble(it));
        page.finish();
        assert_eq!(page.on_site()["status"], "current", "{trouble:?}");
        assert_eq!(page.site(), ["x", "y"]);
        page.assert_done();
    }
}

/// It was written in the browser, and never published there.
#[test]
fn first_time_without_a_change() {
    let mut page = page(&["a"]);
    let id = page.id;
    let now = page.now();
    let nothing = page.store().publish(id, "", now).unwrap();
    assert_eq!(nothing, Err(NotNow::Nothing), "that one is published");
    let text = json!({"representation": "atlas_doc_format", "value": doc(&["x"]).to_string()});
    let body = json!({"spaceId": page.it.space.to_string(), "status": "draft",
        "title": "New", "body": text});
    let (_, answer) = page.it.wiki.send("POST /wiki/api/v2/pages", body);
    page.id = answer["id"].as_str().unwrap().parse().unwrap();
    page.it.look_open(page.id);
    let edit = page.publish();
    page.store().drop_edit(edit).unwrap().unwrap();
    assert_eq!(page.draft_words(), None);
    // It is open in the editor.
    let (id, now) = (page.id, page.now());
    let act = |all: &mut Vec<_>, site: Option<&Text>| {
        let on = site.unwrap().clone();
        store(all, site, editor(id, Some(on.clone()), on, now));
    };
    page.store().change_layers(id, act).unwrap();
    page.publish();
    let kinds = |page: &mut Page| {
        let all = page.store().layers(id).unwrap();
        all.iter().map(|it| it.kind).collect::<Vec<_>>()
    };
    assert_eq!(kinds(&mut page), [LayerKind::Publish, LayerKind::Editor]);
    page.send();
    assert_eq!(kinds(&mut page), [LayerKind::Editor]);
    page.store().change_layers(id, close).unwrap();
    page.finish();
    assert_eq!(page.on_site()["status"], "current");
    assert_eq!(page.site(), ["x"]);
    page.assert_done();
}

/// Puts words of Kim in what is saved next.
fn kim_types(page: &Page, act: impl Fn(&mut Value) + Send + 'static) -> Arc<AtomicBool> {
    let is_on = Arc::new(AtomicBool::new(true));
    let on = is_on.clone();
    page.it.wiki.on_save(move |doc| {
        if on.load(Relaxed) {
            act(doc);
        }
    });
    is_on
}

#[test]
fn live_doc_answer_has_their_words() {
    let mut page = live_doc(&["one two three", "b"]);
    let is_typing = kim_types(&page, |doc| {
        let text = doc.to_string().replace("one two", "one, kim, two");
        *doc = serde_json::from_str(&text).unwrap();
    });
    page.put(&["one two three four", "b"]);
    page.send();
    assert_eq!(page.site(), ["one, kim, two three four", "b"]);
    page.assert_done();
    is_typing.store(false, Relaxed);
    page.put(&["one, kim, two three four", "b", "more"]);
    page.send();
    assert_eq!(page.site(), ["one, kim, two three four", "b", "more"]);
    page.assert_done();
}

#[test]
fn live_doc_they_delete() {
    let mut page = live_doc(&["a", "b", "c"]);
    let is_typing = kim_types(&page, |doc| {
        doc["content"]
            .as_array_mut()
            .unwrap()
            .retain(|it| *it != p("b"));
    });
    page.put(&["a", "b", "c", "mine"]);
    page.send();
    assert_eq!(page.site(), ["a", "c", "mine"]);
    page.assert_done();
    is_typing.store(false, Relaxed);
    page.put(&["a", "c", "mine", "more"]);
    page.send();
    assert_eq!(page.site(), ["a", "c", "mine", "more"]);
}

#[test]
fn live_doc_same_paragraph() {
    let mut page = live_doc(&["one two three", "b"]);
    let id = page.id;
    page.it
        .wiki
        .after(1, &format!("PUT /wiki/api/v2/pages/{id}"), move |wiki| {
            let text = doc(&["kim. one two three four", "b", "kim's"]);
            wiki.other_person().publish(id, text);
        });
    page.put(&["one two three four", "b"]);
    page.send();
    page.write(&["kim. one two three four five", "b", "kim's"]);
    page.publish();
    page.finish();
    assert_eq!(page.site(), ["kim. one two three four five", "b", "kim's"]);
    page.assert_done();
}

/// Confluence drops it each time, so it stops instead of making versions.
#[test]
fn live_doc_leaves_out() {
    let mut page = live_doc(&["a"]);
    let mut odd = p("a");
    odd["attrs"] = json!({"odd": "yes"});
    page.write_doc(blocks(&[odd, p("mine")]));
    let edit = page.publish();
    page.finish();
    assert_eq!(page.states(), [WikiState::Refused(Why::LeftOut)]);
    assert_eq!(page.site(), ["a", "mine"]);
    assert!(page.puts() <= 3);
    page.store().drop_edit(edit).unwrap().unwrap();
    assert!(has_mark(&page.draft().unwrap().doc, "odd"));
}

/// The second answer is only read later. It still stops then, without a third request.
#[test]
fn live_doc_leaves_out_and_the_answer_waits() {
    let mut page = live_doc(&["a"]);
    let mut odd = p("a");
    odd["attrs"] = json!({"odd": "yes"});
    page.write_doc(blocks(&[odd, p("mine")]));
    page.publish();
    let line = format!("PUT /wiki/api/v2/pages/{}", page.id);
    let read = format!("GET /wiki/api/v2/pages/{}", page.id);
    page.it.wiki.after(2, &line, move |wiki| {
        wiki.trouble_at(&read, Trouble::Refuse(500, "oops"));
    });
    page.send();
    assert_eq!((page.puts(), page.states()), (2, vec![WikiState::Sending]));
    page.finish();
    assert_eq!(page.states(), [WikiState::Refused(Why::LeftOut)]);
    assert_eq!(page.puts(), 2);
}

/// Confluence doesn't take the new text for the browser, so the old changes are still there.
#[test]
fn browser_that_cant_be_tidied() {
    for status in [400, 403] {
        let mut page = page(&["a"]);
        in_browser(&page, doc(&["a", "browser"]));
        let edit = page.put(&["a, mine"]);
        page.send();
        let (id, now) = (page.id, page.now());
        let mine = BrowserAnswer::Mine;
        assert!(page.store().answer_browser(edit, mine, now).unwrap());
        let line = format!("PUT /wiki/api/v2/pages/{id}");
        let next = line.clone();
        page.it.wiki.after(1, &line, move |wiki| {
            wiki.trouble_at(&next, Trouble::Refuse(status, "no"));
        });
        page.finish();
        assert_eq!(
            (page.states(), page.site()),
            (vec![], vec!["a, mine".into()])
        );
        assert_eq!(browser(&page).unwrap(), ["a", "browser"]);
        let remarks = page.store().remarks(id).unwrap();
        assert_eq!(remarks, [Remark::OldChangesInBrowser], "{status}");
    }
}

/// Confluence takes my new paragraph and keeps the one that I removed. Meanwhile I type on.
#[test]
fn half_an_answer_in_a_live_doc() {
    let mut page = live_doc(&["a", "b", "c"]);
    let is_keeping = kim_types(&page, |doc| {
        let all = doc["content"].as_array_mut().unwrap();
        if !all.contains(&p("b")) {
            all.insert(1, p("b"));
        }
    });
    page.put(&["a", "c", "mine"]);
    page.write(&["a", "c", "mine and more"]);
    let id = page.id;
    page.it
        .wiki
        .before(2, &format!("PUT /wiki/api/v2/pages/{id}"), move |_| {
            is_keeping.store(false, Relaxed);
        });
    page.send();
    assert_eq!(page.site(), ["a", "c", "mine"]);
    assert_eq!(page.draft_words().unwrap(), ["a", "c", "mine and more"]);
    page.publish();
    page.finish();
    assert_eq!(page.site(), ["a", "c", "mine and more"]);
    page.assert_done();
}

/// Sync gets a newer version while a request is under way. That goes below it afterwards.
#[test]
fn nothing_moves_below_a_request() {
    let mut page = page(&["a", "b"]);
    page.put(&["a", "b", "mine"]);
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.send();
    let id = page.id;
    let before = page.store().layers(id).unwrap();
    page.kim.publish(id, doc(&["a", "b, kim", "mine"]));
    page.it.only(Part::Texts);
    page.it.look_open(id);
    assert!(page.store().layers(id).unwrap() == before);
    page.finish();
    assert_eq!(page.site(), ["a", "b, kim", "mine"]);
    page.assert_done();
}

/// Others are first each time. It waits for a while, and doesn't bother anyone.
#[test]
fn always_someone_first() {
    let mut page = page(&["a"]);
    page.put(&["a", "mine"]);
    for _ in 0..AGAIN {
        page.it
            .wiki
            .trouble(Trouble::Refuse(409, "Version must be incremented"));
    }
    page.send();
    assert_eq!(
        (page.states(), page.puts()),
        (vec![WikiState::Waiting], AGAIN)
    );
    page.wait(1);
    page.send();
    assert_eq!(page.site(), ["a", "mine"]);
    page.assert_done();
}
