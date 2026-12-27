mod random;

use serde_json::{Value, json};

use super::*;
use crate::{
    adf::plain,
    store::DbKey,
    wiki::{Content, Kind, Life, Version, merge::Choice},
};

fn at(minutes: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000 + 60 * minutes, 0).unwrap()
}

fn p(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

fn marked(words: &str, marks: Value) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words, "marks": marks}]})
}

fn text(blocks: Value) -> Text {
    Text {
        title: "Plan".into(),
        doc: json!({"type": "doc", "version": 1, "content": blocks}),
        version: None,
    }
}

fn paragraphs(all: &[&str]) -> Text {
    text(all.iter().map(|it| p(it)).collect())
}

fn site(number: u64, all: &[&str]) -> Text {
    let version = Some(Version {
        number,
        at: at(number as i64),
    });
    Text {
        version,
        ..paragraphs(all)
    }
}

fn layer(kind: LayerKind, on: &Text, text: &Text) -> Layer {
    Layer {
        content: 1,
        kind,
        on: Some(on.clone()),
        text: text.clone(),
        changed: at(0),
    }
}

fn shown(all: &[Layer]) -> Vec<(LayerKind, String)> {
    all.iter()
        .map(|it| (it.kind, plain(&it.text.doc)))
        .collect()
}

use LayerKind::{Done, Draft, Editor, Publish};

#[test]
fn everything_follows() {
    let (one, two) = (site(1, &["a", "b"]), site(2, &["kim", "a", "b"]));
    let (sent, draft) = (
        paragraphs(&["a", "b", "sent"]),
        paragraphs(&["a", "b", "sent", "draft"]),
    );
    let open = paragraphs(&["a", "b", "sent", "draft", "open"]);
    let mut all = vec![
        layer(Publish, &one, &sent),
        layer(Draft, &sent, &draft),
        layer(Editor, &draft, &open),
    ];
    let out = follow(&mut all, Some(&two));
    assert_eq!(
        out,
        Followed {
            is_editor_changed: true,
            ..Default::default()
        }
    );
    let expected = [
        (Publish, "kim a b sent".into()),
        (Draft, "kim a b sent draft".into()),
        (Editor, "kim a b sent draft open".into()),
    ];
    assert_eq!(shown(&all), expected);
    assert_eq!(all[0].on, Some(two.clone()));
    assert_eq!(all[2].on.as_ref().unwrap().doc, all[1].text.doc);

    // The same again changes nothing, and neither does a new version with the same text.
    let before = all.clone();
    assert_eq!(follow(&mut all, Some(&two)), Followed::default());
    assert!(all == before);
    let three = site(3, &["kim", "a", "b"]);
    assert_eq!(follow(&mut all, Some(&three)), Followed::default());
    assert_eq!(all[0].on, Some(three));
}

/// The steps back of the editor only start again when its own text changed.
#[test]
fn only_a_layer_below_changed() {
    let one = site(1, &["a", "b"]);
    let mut all = vec![layer(Draft, &one, &paragraphs(&["a", "b", "c"]))];
    all.push(layer(
        Editor,
        &paragraphs(&["a", "b", "c"]),
        &paragraphs(&["a", "c"]),
    ));
    // What Kim takes out isn't in the editor any more.
    let out = follow(&mut all, Some(&site(2, &["a"])));
    assert_eq!(out, Followed::default());
    assert_eq!(shown(&all), [(Draft, "a c".into()), (Editor, "a c".into())]);
}

#[test]
fn a_draft_without_changes_goes() {
    let one = site(1, &["a"]);
    let mut all = vec![layer(Draft, &one, &paragraphs(&["a", "b"]))];
    follow(&mut all, Some(&site(2, &["a", "b"])));
    assert!(all.is_empty());
}

#[test]
fn a_page_out_of_the_copy() {
    let one = site(1, &["a"]);
    let old = vec![layer(Draft, &one, &paragraphs(&["a", "b"]))];
    let mut all = old.clone();
    assert_eq!(follow(&mut all, None), Followed::default());
    assert!(all == old);
    // A new page has nothing below it.
    let mut new = Vec::new();
    store(
        &mut new,
        None,
        editor(1, None, paragraphs(&["first"]), at(1)),
    );
    assert_eq!(
        shown(&new),
        [(Draft, "first".into()), (Editor, "first".into())]
    );
    assert_eq!(new[0].on, None);
    close(&mut new, None);
    assert_eq!(shown(&new), [(Draft, "first".into())]);
}

#[test]
fn conflict_below() {
    let one = site(1, &["it is red", "b"]);
    let sent = paragraphs(&["it is green", "b"]);
    let two = site(2, &["it is blue", "b", "kim"]);
    let mut all = vec![
        layer(Publish, &one, &sent),
        layer(
            Draft,
            &sent,
            &paragraphs(&["it is green", "b", "typed after it"]),
        ),
    ];
    let before = all.clone();
    assert_eq!(follow(&mut all, Some(&two)).conflict, Some(0));
    assert!(all == before, "nothing moves");

    let (at, mut asked) = question(&all, Some(&two)).unwrap();
    assert_eq!((at, asked.both.len()), (0, 1));
    assert!(
        !plain(&asked.doc).contains("typed"),
        "only the words of that publish"
    );
    assert_eq!(
        answer(&mut all, Some(&two), &asked),
        None,
        "without an answer"
    );
    asked.choose(0, Choice::Mine);
    // Another version came in while they looked at it.
    let three = site(3, &["it is black", "b", "kim"]);
    assert_eq!(answer(&mut all, Some(&three), &asked), None);
    assert!(all == before);

    let out = answer(&mut all, Some(&two), &asked).unwrap();
    assert_eq!(out.conflict, None);
    let expected = [
        (Publish, "it is green b kim".into()),
        (Draft, "it is green b typed after it kim".into()),
    ];
    assert_eq!(shown(&all), expected);
    assert_eq!(question(&all, Some(&two)), None);
}

#[test]
fn cancel_below_a_conflict() {
    let one = site(1, &["it is red"]);
    let sent = paragraphs(&["it is red", "sent"]);
    let on = paragraphs(&["it is red", "older"]);
    let mut all = vec![
        layer(Publish, &one, &sent),
        layer(Draft, &on, &paragraphs(&["it is red", "older and mine"])),
    ];
    // "older" isn't in what is below, and I changed it.
    assert_eq!(follow(&mut all, Some(&one)).conflict, Some(1));
    let before = all.clone();
    assert_eq!(take_out(&mut all, 0), Err(Refused::SolveFirst));
    assert!(all == before);
    let mut asked = question(&all, Some(&one)).unwrap().1;
    asked.choose(0, Choice::Each);
    answer(&mut all, Some(&one), &asked).unwrap();
    assert_eq!(take_out(&mut all, 0), Ok(()));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].on, Some(one.clone()));
    assert!(plain(&all[0].text.doc).contains("sent"));
    assert_eq!(take_out(&mut all, 0), Err(Refused::NotWaiting));

    // Without a draft above it, it is the draft again.
    let mut all = vec![layer(Publish, &one, &sent), layer(Editor, &sent, &sent)];
    take_out(&mut all, 0).unwrap();
    assert_eq!(all[0].kind, Draft);
    assert_eq!(follow(&mut all, Some(&one)), Followed::default());
    assert_eq!(all.len(), 2);
}

#[test]
fn letters_conflict_with_what_came_in() {
    let mut copy = Copy::new();
    let one = site(1, &["it is red", "b"]);
    copy.put(&one);
    let first = paragraphs(&["it is green", "b"]);
    copy.change(|all, site| {
        store(
            all,
            site,
            editor(1, Some(one.clone()), first.clone(), at(1)),
        )
    });
    // Kim's version, which is stored before the letters after `first`.
    let two = site(2, &["it is blue", "b", "kim"]);
    copy.put(&two);
    let letters = paragraphs(&["it is greener", "b", "more"]);
    let out =
        copy.change(|all, site| store(all, site, editor(1, Some(first.clone()), letters, at(2))));
    assert_eq!(out.conflict, Some(0));
    let letters = paragraphs(&["it is greenest", "b", "more"]);
    // The editor's own `on` is still the text of the draft, so the draft has the letters too.
    let on = copy.layers().pop().unwrap().on;
    copy.change(|all, site| store(all, site, editor(1, on, letters, at(3))));

    // The process is killed, and starts again.
    let mut copy = copy.again();
    let all = copy.layers();
    assert_eq!(
        plain(&all.last().unwrap().text.doc),
        "it is greenest b more"
    );
    let mut asked = question(&all, Some(&two)).unwrap().1;
    asked.choose(0, Choice::Mine);
    copy.change(|all, site| answer(all, site, &asked)).unwrap();
    copy.change(close);
    assert_eq!(
        shown(&copy.layers()),
        [(Draft, "it is greenest b more kim".into())]
    );
}

/// When the editor didn't see what is in the draft, the draft stays.
#[test]
fn the_editor_is_in_conflict() {
    let one = site(1, &["it is red", "b"]);
    let draft = paragraphs(&["it is blue", "b", "from elsewhere"]);
    let mut all = vec![layer(Draft, &one, &draft)];
    let letters = paragraphs(&["it is green", "b"]);
    let out = store(
        &mut all,
        Some(&one),
        editor(1, Some(one.clone()), letters.clone(), at(1)),
    );
    assert_eq!(out.conflict, Some(1));
    assert_eq!(all[0].text, draft);
    assert_eq!((&all[1].on, &all[1].text), (&Some(one.clone()), &letters));
    close(&mut all, Some(&one));
    assert_eq!(all.len(), 2, "closing keeps it");
}

#[test]
fn taking_everything_back() {
    let one = site(1, &["a"]);
    let mut all = Vec::new();
    store(
        &mut all,
        Some(&one),
        editor(1, Some(one.clone()), paragraphs(&["a", "b"]), at(1)),
    );
    assert_eq!(shown(&all), [(Draft, "a b".into()), (Editor, "a b".into())]);
    let on = all[1].on.clone();
    store(
        &mut all,
        Some(&one),
        editor(1, on, paragraphs(&["a"]), at(2)),
    );
    assert_eq!(shown(&all), [(Editor, "a".into())]);
    close(&mut all, Some(&one));
    assert!(all.is_empty());
}

/// Without a draft, only the layer of the editor has what Confluence dropped.
#[test]
fn closing_after_less_arrived() {
    let one = site(1, &["a"]);
    let mine = text(json!([marked("a", strong()), p("b")]));
    let mut all = vec![layer(Publish, &one, &mine), layer(Editor, &mine, &mine)];
    let made = site(2, &["a", "b"]);
    arrived(&mut all, &made, Answer::Came).unwrap();
    close(&mut all, Some(&made));
    assert_eq!((all.len(), all[0].kind, &all[0].text), (1, Draft, &mine));
}

fn strong() -> Value {
    json!([{"type": "strong"}])
}

#[test]
fn arrived_as_sent() {
    let one = site(1, &["a"]);
    let sent = paragraphs(&["a", "b"]);
    let mut all = vec![
        layer(Publish, &one, &sent),
        layer(Draft, &sent, &paragraphs(&["a", "b", "c"])),
    ];
    let made = site(2, &["a", "b"]);
    assert_eq!(
        arrived(&mut all, &made, Answer::Came),
        Ok(Followed::default())
    );
    assert_eq!(shown(&all), [(Draft, "a b c".into())]);
    assert_eq!(all[0].on, Some(made.clone()));
    assert_eq!(
        arrived(&mut all, &made, Answer::Came),
        Err(Refused::NotWaiting)
    );
}

/// Confluence drops a look, and changes a width into another one: the draft still has mine, and
/// there is no question.
#[test]
fn arrived_with_less() {
    let picture = |width: u32| {
        let media = json!({"type": "media", "attrs": {"type": "file", "id": "m", "collection": "c",
            "width": 9, "height": 9}});
        json!({"type": "mediaSingle", "content": [media],
            "attrs": {"layout": "center", "widthType": "pixel", "width": width}})
    };
    let on = text(json!([p("a b"), picture(300)]));
    let mine = text(json!([marked("a b", strong()), picture(333), p("new")]));
    let made = text(json!([p("a b"), picture(334), p("new")]));
    let typed = text(json!([
        marked("a b", strong()),
        picture(333),
        p("new"),
        p("typed")
    ]));
    for above in [None, Some(typed)] {
        let mut all = vec![layer(Publish, &on, &mine)];
        all.extend(above.as_ref().map(|it| layer(Draft, &mine, it)));
        let out = arrived(&mut all, &made, Answer::Came).unwrap();
        assert_eq!(out, Followed::default());
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].kind, all[0].on.as_ref()), (Draft, Some(&made)));
        assert_eq!(all[0].text, above.unwrap_or_else(|| mine.clone()));
    }
}

#[test]
fn kept_after_a_lost_answer() {
    let kept = |old: Value, new: Value, made: Value, answer| {
        kept(
            &text(json!([old])),
            &text(json!([new])),
            &text(json!([made])),
            answer,
        )
        .doc["content"][0]
            .clone()
    };
    let (bare, bold) = (p("a b"), marked("a b", strong()));
    let colour = |it: &str| {
        marked(
            "a b",
            json!([{"type": "textColor", "attrs": {"color": it}}]),
        )
    };
    // My bold isn't there: not sent, so it's still mine. With an answer the same, for another reason.
    assert_eq!(
        kept(bare.clone(), bold.clone(), bare.clone(), Answer::Lost),
        bare
    );
    assert_eq!(
        kept(bare.clone(), bold.clone(), bare.clone(), Answer::Came),
        bare
    );
    // Bold that I took away is still there.
    assert_eq!(
        kept(bold.clone(), bare.clone(), bold.clone(), Answer::Lost),
        bold
    );
    // A third value: what was fetched after a lost answer, what is there after an answer.
    let (red, green, blue) = (colour("#ff0000"), colour("#00ff00"), colour("#0000ff"));
    assert!(same(
        &kept(red.clone(), green.clone(), blue.clone(), Answer::Lost),
        &red
    ));
    assert!(same(
        &kept(red.clone(), green.clone(), blue.clone(), Answer::Came),
        &blue
    ));
    // What I didn't change stays as I sent it, whatever is there.
    assert_eq!(
        kept(red.clone(), red.clone(), blue.clone(), Answer::Lost),
        red
    );
    assert_eq!(
        kept(red.clone(), red.clone(), blue.clone(), Answer::Came),
        red
    );
    // A live doc counts as arrived.
    assert_eq!(kept(red, green.clone(), blue, Answer::Live), green);

    // A date is a node of its own.
    let date = |it: &str| {
        let date = json!({"type": "date", "attrs": {"timestamp": it}});
        json!({"type": "paragraph", "content": [{"type": "text", "text": "on "}, date]})
    };
    let (old, new) = (date("1766707200000"), date("1766880000000"));
    assert_eq!(
        kept(old.clone(), new.clone(), old.clone(), Answer::Lost),
        old
    );

    // A comment that isn't in what was made was deleted there.
    let comment = json!([{"type": "annotation", "attrs": {"id": "c"}}]);
    let commented = marked("a b", comment);
    assert_eq!(
        kept(commented.clone(), commented.clone(), bare, Answer::Came),
        commented
    );
}

/// Confluence makes something else of a whole block, and takes one away.
#[test]
fn blocks_that_confluence_changes() {
    let on = paragraphs(&["a"]);
    let macro_ =
        json!({"type": "extension", "attrs": {"extensionKey": "noformat", "extensionType": "x"}});
    let odd = json!({"type": "extension", "attrs": {"extensionKey": "odd", "extensionType": "x"}});
    let mine = text(json!([p("a"), macro_, p("b"), odd]));
    let code = json!({"type": "codeBlock", "content": [{"type": "text", "text": "x"}]});
    let made = text(json!([p("a"), code, p("b")]));
    let kept = kept(&on, &mine, &made, Answer::Came);
    assert_eq!(kept.doc, made.doc);
    let mut all = vec![layer(Publish, &on, &mine)];
    assert_eq!(
        arrived(&mut all, &made, Answer::Came),
        Ok(Followed::default())
    );
    assert_eq!((all[0].kind, &all[0].text), (Draft, &mine));
}

/// Above a publish that arrived with less, a draft is in conflict: it stays as "done" until that
/// is solved, and then what didn't arrive is still a change.
#[test]
fn done_below_a_conflict() {
    let one = site(1, &["x", "it is red"]);
    let sent = text(json!([marked("x", strong()), p("it is blue")]));
    let draft = text(json!([marked("x", strong()), p("it is green")]));
    let mut all = vec![layer(Publish, &one, &sent), layer(Draft, &one, &draft)];
    assert_eq!(follow(&mut all, Some(&one)).conflict, Some(1));
    let made = site(2, &["x", "it is blue"]);
    let out = arrived(&mut all, &made, Answer::Came).unwrap();
    assert_eq!(out.conflict, Some(1));
    assert_eq!(all[0].kind, Done);
    assert_eq!(take_out(&mut all, 0), Err(Refused::NotWaiting));
    // More comes in meanwhile.
    let three = site(3, &["x", "it is blue", "kim"]);
    follow(&mut all, Some(&three));
    let mut asked = question(&all, Some(&three)).unwrap().1;
    asked.choose(0, Choice::Mine);
    let out = answer(&mut all, Some(&three), &asked).unwrap();
    assert_eq!(out.conflict, None);
    assert_eq!(all.len(), 1);
    assert_eq!(
        all[0].text,
        text(json!([marked("x", strong()), p("it is green"), p("kim")]))
    );

    // Typing solves it too: then it lies on what arrived, and newer versions come in again.
    for kind in [Draft, Editor] {
        let mut all = vec![layer(Publish, &one, &sent), layer(kind, &one, &draft)];
        arrived(&mut all, &made, Answer::Came).unwrap();
        assert_eq!(follow(&mut all, Some(&three)).conflict, Some(1));
        let on = if kind == Draft { &draft } else { &one };
        let out = store(
            &mut all,
            Some(&three),
            editor(1, Some(on.clone()), sent.clone(), at(5)),
        );
        assert_eq!(out.conflict, None);
        assert_eq!(question(&all, Some(&three)), None);
        assert_eq!(
            all.iter().map(|it| it.kind).collect::<Vec<_>>(),
            [Draft, Editor]
        );
        assert_eq!(plain(&all[1].text.doc), "x it is blue kim");
    }

    // Without anything above it, it's the draft.
    let mut all = vec![Layer {
        kind: Done,
        ..layer(Done, &one, &sent)
    }];
    follow(&mut all, Some(&made));
    assert_eq!(all[0].kind, Draft);
}

/// A comment that comes in while I edit is on its words, and one without words is told once.
#[test]
fn comments_come_along() {
    let mark = |id: &str| json!([{"type": "annotation", "attrs": {"id": id, "annotationType": "inlineComment"}}]);
    let one = site(1, &["a b", "c d"]);
    let two = Text {
        version: one.version,
        ..text(json!([marked("a b", mark("1")), marked("c d", mark("2"))]))
    };
    let draft = paragraphs(&["a b", "new"]);
    let mut all = vec![
        layer(Draft, &one, &draft),
        layer(Editor, &draft, &paragraphs(&["a b", "new", "more"])),
    ];
    let out = follow(&mut all, Some(&two));
    assert_eq!(
        out,
        Followed {
            conflict: None,
            is_editor_changed: true,
            lost: vec!["2".into()]
        }
    );
    assert_eq!(
        all[1].text,
        text(json!([marked("a b", mark("1")), p("new"), p("more")]))
    );
}

struct Copy {
    dir: tempfile::TempDir,
    key: DbKey,
    store: Store,
}

impl Copy {
    fn new() -> Copy {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("wiki.db"), &key).unwrap();
        let page = Content {
            id: 1,
            kind: Kind::Page,
            space: 7,
            parent: None,
            position: None,
            title: "Plan".into(),
            status: Life::Current,
            version: Some(Version {
                number: 1,
                at: at(1),
            }),
            live: false,
            made: None,
            made_by: None,
            owner: None,
            changed_by: None,
            extras: None,
            limits: None,
            contributed: None,
            operations: None,
        };
        store.put_content(&[page]).unwrap();
        Copy { dir, key, store }
    }

    fn put(&mut self, text: &Text) {
        assert!(self.store.put_text(1, text).unwrap());
    }

    fn change<T>(&mut self, act: impl FnOnce(&mut Vec<Layer>, Option<&Text>) -> T) -> T {
        self.store.change_layers(1, act).unwrap()
    }

    fn layers(&self) -> Vec<Layer> {
        self.store.layers(1).unwrap()
    }

    fn again(self) -> Copy {
        let Copy { dir, key, store } = self;
        drop(store);
        let store = Store::open(&dir.path().join("wiki.db"), &key).unwrap();
        Copy { dir, key, store }
    }
}
