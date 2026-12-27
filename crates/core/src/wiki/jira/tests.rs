use chrono::Weekday;

use super::*;
use crate::{
    adf::plain,
    dashboards::Shared,
    edits::{NewItem, StatusRef, new_id},
    fake_wiki::{Trouble, doc},
    jql::tests::Site as JiraSite,
    reports::Days,
    sync::FIRST_COPY_DONE,
    wiki::{
        LayerKind,
        comments::letters,
        edits::{
            WikiState,
            tests::{Page, page},
        },
        sync::Part,
    },
};

fn site() -> SiteUrl {
    SiteUrl::parse("example").unwrap()
}

fn words(doc: &Value, text: &str) -> Words {
    let all: String = letters(doc).into_iter().collect();
    let start = all[..all.find(text).unwrap()].chars().count();
    Words::select(doc, start..start + text.chars().count()).unwrap()
}

fn line(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

fn cell(kind: &str, blocks: Value) -> Value {
    json!({"type": kind, "attrs": {}, "content": blocks})
}

fn row(cells: Vec<Value>) -> Value {
    json!({"type": "tableRow", "content": cells})
}

fn text(content: Vec<Value>) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

fn card(key: &str) -> Value {
    json!({"type": "inlineCard", "attrs": {"url": format!("{}/browse/{key}", site())}})
}

/// The letters of these words.
fn at(doc: &Value, text: &str) -> Range<usize> {
    words(doc, text).letters(doc).unwrap()
}

fn summaries(doc: &Value, on: &str) -> Vec<String> {
    let all = lines_around(doc, &at(doc, on), &[], &site());
    all.into_iter().map(|it| it.summary).collect()
}

#[test]
fn link_goes_behind_the_words() {
    let bold = json!({"type": "text", "text": "the totals", "marks": [{"type": "strong"}]});
    let first = json!({"type": "paragraph", "content": [
        {"type": "text", "text": "Fix "}, bold, {"type": "text", "text": " soon"}]});
    let doc = text(vec![line("Before"), first, line("After")]);
    // In the middle of a piece, and over two of them.
    for (on, before) in [("Fix the to", "the to"), ("the totals", "the totals")] {
        let with = with_link(&doc, &words(&doc, on), "https://a.example/browse/AB-1").unwrap();
        let all = with["content"][1]["content"].as_array().unwrap();
        let card = all
            .iter()
            .position(|it| it["type"] == "inlineCard")
            .unwrap();
        assert_eq!(all[card - 1]["text"], before);
        assert_eq!(all[card - 1]["marks"][0]["type"], "strong");
        // Other words keep their place.
        assert_eq!(letters(&with), letters(&doc));
        assert!(has_link(&with, "https://a.example/browse/AB-1"));
        assert!(!has_link(&with, "https://a.example/browse/AB-12"));
    }
    let changed = text(vec![line("Something else")]);
    assert!(with_link(&changed, &words(&doc, "totals"), "x").is_none());
}

#[test]
fn lines_of_a_list() {
    let item = |blocks: Vec<Value>| json!({"type": "listItem", "content": blocks});
    let inner = json!({"type": "bulletList", "content": [
        item(vec![line("Inner one")]), item(vec![line("Inner two")])]});
    let broken = json!({"type": "paragraph", "content": [{"type": "text", "text": "Two"},
        {"type": "hardBreak"}, {"type": "text", "text": "lines"}, card("AB-7")]});
    let list = json!({"type": "bulletList", "content": [
        item(vec![line("One"), line("More about it"), inner]),
        item(vec![line("")]), item(vec![broken])]});
    let doc = text(vec![line("Before"), list]);
    assert_eq!(summaries(&doc, "One"), ["One", "Two lines"]);
    // Over several items too, and otherwise the innermost list.
    assert_eq!(
        summaries(&doc, "OneMore about itInner"),
        ["One", "Two lines"]
    );
    assert_eq!(summaries(&doc, "ner two"), ["Inner one", "Inner two"]);
    assert_eq!(summaries(&doc, "Before"), Vec::<String>::new());
    assert_eq!(summaries(&doc, "BeforeOne"), Vec::<String>::new());
    let all = lines_around(&doc, &at(&doc, "One"), &[], &site());
    assert_eq!(
        all.iter().map(|it| it.has_item).collect::<Vec<_>>(),
        [false, true]
    );

    let task = |text: &str| {
        json!({"type": "taskItem", "attrs": {"localId": text},
        "content": [{"type": "text", "text": text}]})
    };
    let tasks = json!({"type": "taskList", "content": [task("Call"), task("Write")]});
    assert_eq!(summaries(&text(vec![tasks]), "Write"), ["Call", "Write"]);
}

#[test]
fn lines_of_a_table() {
    let plain = |text: &str| cell("tableCell", json!([line(text)]));
    let name = |text: &str| cell("tableHeader", json!([line(text)]));
    let mut tall = plain("Both");
    tall["attrs"]["rowspan"] = json!(2.0);
    let mut wide = plain("Everything");
    wide["attrs"]["colspan"] = json!(2);
    let table = json!({"type": "table", "content": [
        row(vec![name("Who"), name("What")]),
        row(vec![tall, plain("Sums")]),
        // The first cell of the row is from above.
        row(vec![plain("Rounding")]),
        row(vec![name("Kim"), cell("tableCell", json!([line(""), line("Dates")]))]),
        row(vec![wide]),
    ]});
    let doc = text(vec![table]);
    let what = ["Sums", "Rounding", "Dates", "Everything"];
    assert_eq!(summaries(&doc, "Rounding"), what);
    // From the names of the columns too.
    assert_eq!(summaries(&doc, "What"), what);
    assert_eq!(summaries(&doc, "Both"), ["Both", "Kim", "Everything"]);
}

/// A second work item for the same row would be one too many in Jira.
#[test]
fn rows_with_a_work_item() {
    let plain = |blocks: Value| cell("tableCell", blocks);
    let has = |doc: &Value, on: &str| {
        let all = lines_around(doc, &at(doc, on), &[], &site()).into_iter();
        all.map(|it| it.has_item).collect::<Vec<_>>()
    };
    let one = json!({"type": "inlineExtension", "attrs": {"extensionKey": "jira",
        "extensionType": "com.atlassian.confluence.macro.core",
        "parameters": {"macroParams": {"key": {"value": "AB-8"}}}}});
    let in_line = |it: Value| json!({"type": "paragraph", "content": [it]});
    let mut tall = plain(json!([line("Tall")]));
    tall["attrs"]["rowspan"] = json!(2);
    let table = json!({"type": "table", "content": [
        row(vec![plain(json!([line("Linked")])), plain(json!([in_line(card("AB-7"))]))]),
        row(vec![plain(json!([line("Macro")])), plain(json!([in_line(one.clone())]))]),
        row(vec![tall, plain(json!([line("a")]))]),
        row(vec![plain(json!([in_line(card("AB-9"))]))]),
        row(vec![plain(json!([line("Free")])), plain(json!([line("b")]))]),
    ]});
    assert_eq!(has(&text(vec![table]), "Free"), [true, true, true, false]);

    let item = |blocks: Vec<Value>| json!({"type": "listItem", "content": blocks});
    let below = in_line(card("AB-7"));
    let inner = json!({"type": "bulletList", "content": [item(vec![line("Inner"), below])]});
    let list = json!({"type": "bulletList", "content": [
        item(vec![line("Above"), inner]), item(vec![line("Has"), in_line(one)])]});
    let doc = text(vec![list]);
    assert_eq!(has(&doc, "Above"), [false, true]);
    assert_eq!(has(&doc, "Inner"), [true]);

    // One in a cell that goes on in the next row counts for both.
    let mut tall = plain(json!([in_line(card("AB-7"))]));
    tall["attrs"]["rowspan"] = json!(2);
    let table = json!({"type": "table", "content": [
        row(vec![plain(json!([line("One")])), tall]),
        row(vec![plain(json!([line("Two")]))]),
        row(vec![plain(json!([line("Three")])), plain(json!([line("c")]))]),
    ]});
    assert_eq!(has(&text(vec![table]), "Two"), [true, true, false]);
}

/// The work item is made, and its link waits or was refused.
#[test]
fn rows_whose_link_is_coming() {
    let has = |doc: &Value, on: &str, coming: &str| {
        let coming = [words(doc, coming)];
        let all = lines_around(doc, &at(doc, on), &coming, &site()).into_iter();
        all.map(|it| it.has_item).collect::<Vec<_>>()
    };
    let plain = |words: &str| cell("tableCell", json!([line(words)]));
    let table = json!({"type": "table", "content": [
        row(vec![plain("First thing"), plain("Kim")]),
        row(vec![plain("Second thing"), plain("Sam")]),
    ]});
    let doc = text(vec![table]);
    assert_eq!(has(&doc, "First", "First thing"), [true, false]);
    // Also when it is from another cell of the row.
    assert_eq!(has(&doc, "First", "Sam"), [false, true]);
    let item = |blocks: Vec<Value>| json!({"type": "listItem", "content": blocks});
    let inner = json!({"type": "bulletList", "content": [item(vec![line("Inner")])]});
    let list = json!({"type": "bulletList", "content": [
        item(vec![line("Above"), inner]), item(vec![line("Below")])]});
    let doc = text(vec![list]);
    assert_eq!(has(&doc, "Above", "Inner"), [false, false]);
    assert_eq!(has(&doc, "Above", "Below"), [false, true]);
}

// Until there is a key.

fn new_item() -> NewItem {
    let status = json!({"id": "1", "name": "To Do", "statusCategory": {"key": "new"}});
    NewItem {
        space: json!({"id": "1", "key": "AB", "name": "Alpha"}),
        work_type: json!({"id": "10", "name": "Task", "subtask": false}),
        fields: serde_json::Map::from_iter([("summary".to_string(), json!("Fix it"))]),
        status: StatusRef::of(&status).unwrap(),
        chosen: false,
    }
}

thread_local! {
    static KEY: crate::store::DbKey = crate::store::DbKey::random().unwrap();
}

fn jira_with(dir: &tempfile::TempDir, count: usize) -> (Jira, Vec<(u64, i64)>) {
    let mut jira = Jira::open(&dir.path().join("jira.db"), &KEY.with(Clone::clone)).unwrap();
    let doc = text(vec![line("Fix it")]);
    let from = FromPage {
        page: 7,
        words: words(&doc, "Fix it"),
    };
    let ids: Vec<u64> = (0..count).map(|_| new_id()).collect();
    let all: Vec<_> = ids.iter().map(|id| (*id, from.clone())).collect();
    jira.link_later(&all).unwrap();
    for id in &ids {
        let change = Change::Create(new_item());
        jira.add_edit(*id, change, Utc::now()).unwrap();
    }
    let edits = jira.edits().unwrap();
    let edit = |id: &u64| edits.iter().find(|it| it.item == *id).unwrap().id;
    let all = ids.iter().map(|id| (*id, edit(id))).collect();
    (jira, all)
}

fn made(jira: &mut Jira, edit: i64, id: u64) {
    let item = WorkItem {
        id,
        key: format!("AB-{id}"),
        space_key: "AB".into(),
        updated: Utc::now(),
        fields: json!({"summary": "Fix it", "project": {"id": "1"}}),
    };
    jira.make_real(edit, &item).unwrap();
}

fn keys(jira: &Jira) -> Vec<String> {
    let all = jira.links_ready().unwrap().into_iter();
    all.map(|it| it.key).collect()
}

/// First the work item, then the link with its real key, also after a restart in between.
#[test]
fn waits_for_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let (jira, all) = jira_with(&dir, 2);
    assert_eq!(keys(&jira), Vec::<String>::new());
    drop(jira);
    let mut jira = Jira::open(&dir.path().join("jira.db"), &KEY.with(Clone::clone)).unwrap();
    made(&mut jira, all[0].1, 5);
    assert_eq!(jira.words_waiting(7).unwrap().len(), 2);
    assert!(jira.words_waiting(8).unwrap().is_empty());
    // Both go in one version of the page.
    assert_eq!(keys(&jira), Vec::<String>::new());
    made(&mut jira, all[1].1, 6);
    assert_eq!(keys(&jira), ["AB-5", "AB-6"]);
    assert_eq!(jira.links_ready().unwrap()[0].item, 5);
    jira.forget_links(&[5, 6]).unwrap();
    assert_eq!(jira.setting(WAITING).unwrap().as_deref(), Some(""));
}

#[test]
fn one_that_is_discarded_holds_up_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut jira, all) = jira_with(&dir, 2);
    made(&mut jira, all[0].1, 5);
    assert!(jira.discard_edit(all[1].1).unwrap());
    assert_eq!(keys(&jira), ["AB-5"]);
    assert_eq!(jira.words_waiting(7).unwrap().len(), 1);
    // Nothing is known about it any more, and the one that is there stays until it is sent.
    jira.forget_links(&[]).unwrap();
    assert_eq!(waiting(&jira.db).unwrap().len(), 1);
}

#[test]
fn one_that_jira_refuses_holds_up_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut jira, all) = jira_with(&dir, 2);
    made(&mut jira, all[0].1, 5);
    let reason = "Not now".into();
    let refused = EditState::Refused { reason };
    jira.set_edit_state(all[1].1, refused, false, None).unwrap();
    assert_eq!(keys(&jira), ["AB-5"]);
    jira.forget_links(&[5]).unwrap();
    // Someone can change it and send it again.
    let left = waiting(&jira.db).unwrap();
    assert_eq!(
        left.iter().map(|it| it.item).collect::<Vec<_>>(),
        [all[1].0]
    );
}

// In the page.

impl Page {
    fn links(&mut self, all: &[(&str, &str)]) {
        let (id, now) = (self.id, self.now());
        let text = self.store().shown(id).unwrap().unwrap();
        let links = all.iter().enumerate().map(|(n, (key, on))| ItemLink {
            item: n as u64 + 1,
            key: key.to_string(),
            from: FromPage {
                page: id,
                words: words(&text.doc, on),
            },
        });
        let links: Vec<_> = links.collect();
        self.store().link_items(&links, &site(), now).unwrap();
    }

    /// Which links are in the page on the site.
    fn on_page(&self) -> Vec<String> {
        let text = self.it.wiki.text(self.id);
        let all = in_text(&text).into_iter();
        all.filter_map(|it| item_in(&it, &site())).collect()
    }
}

#[test]
fn puts_a_link_in_the_page() {
    let mut p = page(&["Fix the totals", "b"]);
    p.links(&[("AB-1", "totals")]);
    // It shows at once.
    let id = p.id;
    let shown = p.store().shown(id).unwrap().unwrap();
    assert!(has_link(&shown.doc, &format!("{}/browse/AB-1", site())));
    p.finish();
    assert_eq!(p.states(), []);
    assert_eq!((p.on_page(), p.versions()), (vec!["AB-1".into()], 2));
    // The same again, such as after a restart at the wrong moment.
    p.links(&[("AB-1", "totals")]);
    p.finish();
    assert_eq!((p.on_page().len(), p.versions(), p.puts()), (1, 2, 1));
}

#[test]
fn twenty_rows() {
    let names: Vec<String> = (0..20).map(|it| format!("Row number {it:02}")).collect();
    let mut p = page(&names.iter().map(|it| &**it).collect::<Vec<_>>());
    let keys: Vec<String> = (0..20).map(|it| format!("AB-{it}")).collect();
    let all: Vec<_> = keys.iter().zip(&names).map(|(a, b)| (&**a, &**b)).collect();
    p.links(&all);
    p.finish();
    assert_eq!((p.on_page(), p.versions()), (keys, 2));
}

#[test]
fn page_changed_meanwhile() {
    let first = "Before the summer we fix the totals of every quote that has a discount";
    let mut p = page(&[first, "b"]);
    p.links(&[("AB-1", "fix the totals"), ("AB-2", "b")]);
    // Between looking and saving, so the first request is refused.
    let (kim, id) = (p.kim.clone(), p.id);
    let line = format!("PUT /wiki/api/v2/pages/{id}");
    p.it.wiki.before(1, &line, move |_| {
        kim.publish(id, doc(&["New", first, "c"]));
    });
    p.finish();
    // The words of one are gone. The other is there, and nothing of Kim is lost.
    assert_eq!(p.states(), [WikiState::Refused(Why::PlaceGone)]);
    assert_eq!(p.on_page(), ["AB-1"]);
    let text = plain(&p.it.wiki.text(id));
    assert!(text.contains("New") && text.contains('c'), "{text}");
    let left = p.store().edits().unwrap();
    assert_eq!(left[0].item_links(), [format!("{}/browse/AB-2", site())]);
    // It doesn't hold up what this person publishes.
    p.write(&["New", "mine"]);
    p.publish();
    p.finish();
    assert_eq!(p.states(), [WikiState::Refused(Why::PlaceGone)]);
    assert!(p.site().contains(&"mine".to_string()));
}

#[test]
fn own_draft_on_that_page() {
    let mut p = page(&["Fix the totals", "b"]);
    p.write(&["Fix the totals", "b and mine"]);
    p.links(&[("AB-1", "Fix the totals")]);
    p.finish();
    assert_eq!((p.states(), p.on_page()), (vec![], vec!["AB-1".into()]));
    assert_eq!(p.site()[1], "b");
    // The draft has both now, and no question.
    let id = p.id;
    assert_eq!(p.store().conflict(id).unwrap(), None);
    let draft = p.store().layers(id).unwrap().pop().unwrap();
    assert_eq!(draft.kind, LayerKind::Draft);
    assert!(has_link(
        &draft.text.doc,
        &format!("{}/browse/AB-1", site())
    ));
    assert!(plain(&draft.text.doc).contains("b and mine"));
}

#[test]
fn lost_answer() {
    for arrives in [true, false] {
        let mut p = page(&["Fix the totals"]);
        p.links(&[("AB-1", "Fix the totals")]);
        let line = format!("PUT /wiki/api/v2/pages/{}", p.id);
        p.it.wiki.trouble_at(
            &line,
            match arrives {
                true => Trouble::LoseAfter,
                false => Trouble::LoseBefore,
            },
        );
        p.finish();
        assert_eq!((p.states(), p.on_page()), (vec![], vec!["AB-1".into()]));
        assert_eq!(p.versions(), 2);
    }
}

#[test]
fn no_right_on_the_page() {
    let mut p = page(&["Fix the totals"]);
    p.it.wiki.forbid("update");
    p.links(&[("AB-1", "Fix the totals")]);
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::NotAllowed)]);
    // The page doesn't say that it has it.
    let id = p.id;
    assert_eq!(p.store().words_to_link(id).unwrap().len(), 1);
    let shown = p.store().shown(id).unwrap().unwrap();
    assert!(in_text(&shown.doc).is_empty());
}

#[test]
fn comment_in_between_keeps_its_place() {
    let mut p = page(&["Fix the totals", "b"]);
    p.links(&[("AB-1", "Fix the totals")]);
    let (kim, id) = (p.kim.clone(), p.id);
    let line = format!("PUT /wiki/api/v2/pages/{id}");
    p.it.wiki.before(1, &line, move |_| {
        kim.inline_comment(id, "b", "why");
    });
    p.finish();
    p.it.only(Part::Changes);
    assert_eq!((p.states(), p.on_page()), (vec![], vec!["AB-1".into()]));
    assert!(p.it.wiki.text(id).to_string().contains("annotation"));
}

// The work items of a page.

fn work(site_of: &JiraSite, page: u64, doc: &Value, lists: &[Out]) -> Vec<(String, Tie)> {
    let days = Days {
        zone: site_of.names.zone(),
        off: vec![Weekday::Sat, Weekday::Sun],
    };
    let (refused, shared) = (Default::default(), Shared::default());
    let here = Here {
        store: &site_of.store,
        index: &site_of.index,
        names: &site_of.names,
        days: &days,
        now: site_of.now,
        refused: &refused,
        shared: &shared,
    };
    let all = work_of(page, doc, lists, here, &site())
        .unwrap()
        .into_iter();
    let key = |id| site_of.index.item(id).unwrap().key.to_string();
    all.map(|(id, tie)| (key(id), tie)).collect()
}

#[test]
fn work_of_a_page() {
    let mut jira = JiraSite::new();
    jira.store.set_setting(FIRST_COPY_DONE, "true").unwrap();
    let there = jira.index.by_key("BELV-3").unwrap().id;
    let url = format!("{}/wiki/spaces/HR/pages/77/Plan", site());
    let web = |id: u64, url: &str| json!({"id": id, "object": {"url": url, "title": "Plan"}});
    // Another page whose id has the same start.
    let other = url.replace("77", "777");
    let elsewhere = jira.index.by_key("BELV-4").unwrap().id;
    jira.store.save_web_links(there, &[web(1, &url)]).unwrap();
    jira.store
        .save_web_links(elsewhere, &[web(2, &other)])
        .unwrap();
    let content = |all: Vec<Value>| json!({"type": "paragraph", "content": all});
    // Twice, and one that this person can't see.
    let doc = text(vec![content(vec![
        card("BELV-2"),
        card("BELV-1"),
        card("BELV-2"),
        card("SECRET-1"),
    ])]);
    let lists = [
        Out::Work(WorkAsked::One {
            key: "BELV-5".into(),
            with_summary: true,
        }),
        Out::Work(WorkAsked::One {
            key: "SECRET-2".into(),
            with_summary: true,
        }),
        Out::Work(WorkAsked::List {
            jql: "key in (BELV-1, BELV-6)".into(),
            columns: vec!["key".into()],
            rows: 20,
            is_card: true,
        }),
    ];
    let all = work(&jira, 77, &doc, &lists);
    let all: Vec<_> = all.iter().map(|(key, tie)| (&**key, *tie)).collect();
    let found = [
        ("BELV-2", Tie::OnPage),
        ("BELV-1", Tie::OnPage),
        ("BELV-5", Tie::OnPage),
        ("BELV-6", Tie::InList),
        ("BELV-3", Tie::LinksHere),
    ];
    assert_eq!(all, found);
}
