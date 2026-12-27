//! An open editor, with sync and Kim at work below it.

use std::time::Instant;

use serde_json::json;

use super::*;
use crate::{
    editor::{Act, Editor, Selection, Spot},
    fake_wiki::doc,
    wiki::edits::tests::{Page, page, paragraphs},
};

/// What the screen does, without drawing it.
struct Screen {
    editor: Editor,
    writing: Writing,
}

impl Screen {
    fn open(page: &mut Page) -> Screen {
        let id = page.id;
        let (writing, opened) = Writing::open(page.store(), id).unwrap().unwrap();
        Screen {
            editor: Editor::new(Some(&opened.text.doc)),
            writing,
        }
    }

    fn text(&self) -> Text {
        Text {
            title: "Plan".into(),
            doc: self.editor.snapshot().document(),
            version: None,
        }
    }

    fn words(&self) -> Vec<String> {
        paragraphs(&self.text().doc)
    }

    /// Types at the end of this block.
    fn types(&mut self, block: usize, words: &str) {
        let key = self.editor.nodes()[block].key();
        let spot = Spot {
            text: key,
            at: usize::MAX,
        };
        self.editor.select(Selection {
            anchor: spot,
            head: spot,
        });
        self.editor.act(Act::Type(words.into()), Instant::now());
    }

    fn store(&mut self, page: &mut Page) -> Stored {
        let (text, now) = (self.text(), page.now());
        let stored = self.writing.store(page.store(), &text, now).unwrap();
        self.takes(&stored);
        stored
    }

    fn takes(&mut self, stored: &Stored) {
        if let Some(text) = &stored.text {
            self.editor.go_on_with(&text.doc);
            self.writing.took();
        }
    }

    fn solve(&mut self, page: &mut Page, answered: &Merge) -> (Stored, bool) {
        let (text, now) = (self.text(), page.now());
        let writing = &mut self.writing;
        writing.solve(page.store(), &text, answered, now).unwrap()
    }

    fn publish(&mut self, page: &mut Page) -> Result<i64, NotNow> {
        let (text, now) = (self.text(), page.now());
        let (stored, done) = self.writing.publish(page.store(), &text, "", now).unwrap();
        self.takes(&stored);
        done
    }
}

fn kim(page: &Page, words: &[&str]) {
    page.kim.publish(page.id, doc(words));
}

fn open_again(page: &mut Page) {
    let id = page.id;
    page.it.look_open(id);
}

#[test]
fn nothing_typed_leaves_nothing() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    let stored = screen.store(&mut page);
    assert!(!stored.has_draft && !stored.is_conflict && stored.text.is_none());
    let id = page.id;
    assert!(page.store().layers(id).unwrap().is_empty());
    assert_eq!(page.store().unsent().unwrap(), []);
    assert_eq!(screen.publish(&mut page), Err(NotNow::Nothing));
    // And neither does something that was taken back.
    screen.types(0, "x");
    assert!(screen.store(&mut page).has_draft);
    screen.editor.undo();
    assert!(!screen.store(&mut page).has_draft);
    assert!(page.store().layers(id).unwrap().is_empty());
}

#[test]
fn killed_while_typing() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(0, " first");
    screen.store(&mut page);
    screen.types(1, " lost");
    page.it.restart();
    let screen = Screen::open(&mut page);
    assert_eq!(screen.words(), ["a first", "b"]);
    let id = page.id;
    assert!(page.store().draft_of(id).unwrap().is_some());
    // The draft counts once when someone signs out.
    assert_eq!(page.store().unsent().unwrap().len(), 1);
}

#[test]
fn merge_undo_publish() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(0, " mine");
    screen.store(&mut page);
    kim(&page, &["a", "b", "Kim's"]);
    open_again(&mut page);
    screen.types(0, " more");
    screen.store(&mut page);
    assert_eq!(screen.words(), ["a mine more", "b", "Kim's"]);
    // There is nothing to take back, so not Kim's words either.
    assert!(!screen.editor.undo());
    screen.types(0, "!");
    screen.editor.undo();
    screen.publish(&mut page).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a mine more", "b", "Kim's"]);
    page.assert_done();
}

#[test]
fn comment_undo_publish() {
    let mut page = page(&["alpha beta", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(1, " mine");
    screen.store(&mut page);
    page.kim.inline_comment(page.id, "alpha", "why?");
    screen.publish(&mut page).unwrap();
    page.finish();
    open_again(&mut page);
    let has_mark = |page: &Page| {
        page.it
            .wiki
            .text(page.id)
            .to_string()
            .contains("annotation")
    };
    assert!(has_mark(&page));
    screen.store(&mut page);
    screen.editor.undo();
    screen.types(1, " again");
    screen.publish(&mut page).unwrap();
    page.finish();
    assert!(has_mark(&page));
    assert_eq!(page.site(), ["alpha beta", "b mine again"]);
    page.assert_done();
}

#[test]
fn publish_and_type_on() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(0, " mine");
    screen.publish(&mut page).unwrap();
    // Kim is first, and I type on without having seen that.
    kim(&page, &["a", "b", "Kim's"]);
    screen.types(0, " and more");
    page.finish();
    assert_eq!(page.site(), ["a mine", "b", "Kim's"]);
    let stored = screen.store(&mut page);
    assert!(!stored.is_conflict);
    assert_eq!(screen.words(), ["a mine and more", "b", "Kim's"]);
    screen.publish(&mut page).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a mine and more", "b", "Kim's"]);
    page.assert_done();
}

/// Letters that come between storing and the answer to that are about the text before it.
#[test]
fn typed_before_it_was_taken() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(0, " one");
    kim(&page, &["a", "b", "Kim's"]);
    open_again(&mut page);
    let (text, now) = (screen.text(), page.now());
    let stored = screen.writing.store(page.store(), &text, now).unwrap();
    assert_eq!(
        paragraphs(&stored.text.unwrap().doc),
        ["a one", "b", "Kim's"]
    );
    // The editor didn't take it.
    screen.types(0, " two");
    let stored = screen.store(&mut page);
    assert!(!stored.is_conflict);
    assert_eq!(screen.words(), ["a one two", "b", "Kim's"]);
    screen.publish(&mut page).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a one two", "b", "Kim's"]);
}

#[test]
fn both_the_same_place() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(0, " mine");
    screen.store(&mut page);
    kim(&page, &["a Kim's", "b"]);
    open_again(&mut page);
    screen.types(0, " more");
    let stored = screen.store(&mut page);
    // The editor keeps its own text, and typing goes on.
    assert!(stored.is_conflict && stored.text.is_none());
    screen.types(1, " too");
    assert!(screen.store(&mut page).is_conflict);
    // Never the older draft in its place.
    assert_eq!(screen.publish(&mut page), Err(NotNow::SolveFirst));
    assert_eq!(page.states(), []);
    // After a crash all of it is there.
    page.it.restart();
    let mut screen = Screen::open(&mut page);
    assert_eq!(screen.words(), ["a mine more", "b too"]);

    let id = page.id;
    let mut question = page.store().conflict(id).unwrap().unwrap();
    assert!(!screen.solve(&mut page, &question).1);
    (0..question.both.len()).for_each(|n| question.choose(n, crate::wiki::merge::Choice::Each));
    let (stored, is_solved) = screen.solve(&mut page, &question);
    assert!(is_solved && !stored.is_conflict && stored.has_draft);
    screen.takes(&stored);
    assert_eq!(screen.words(), ["a mine more", "a Kim's", "b too"]);
    assert!(!screen.store(&mut page).is_conflict);
    screen.publish(&mut page).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a mine more", "a Kim's", "b too"]);
    page.assert_done();
}

/// The answers are on their way to the copy, and someone goes on typing.
#[test]
fn typed_while_solving() {
    let mut page = page(&["a", "b"]);
    let mut screen = Screen::open(&mut page);
    screen.types(0, " mine");
    screen.store(&mut page);
    kim(&page, &["a Kim's", "b"]);
    open_again(&mut page);
    let stored = screen.store(&mut page);
    assert!(stored.is_conflict);
    let id = page.id;
    let mut question = page.store().conflict(id).unwrap().unwrap();
    question.choose(0, crate::wiki::merge::Choice::Theirs);
    let (stored, is_solved) = screen.solve(&mut page, &question);
    assert!(is_solved && stored.text.is_some());
    // So the screen doesn't take it.
    screen.types(1, " typed");
    let stored = screen.store(&mut page);
    assert!(!stored.is_conflict);
    assert_eq!(screen.words(), ["a Kim's", "b typed"]);
    screen.publish(&mut page).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a Kim's", "b typed"]);
    page.assert_done();
}

#[test]
fn discard_and_back() {
    let mut page = page(&["a", "b"]);
    let id = page.id;
    let mut screen = Screen::open(&mut page);
    screen.types(0, " sent");
    screen.publish(&mut page).unwrap();
    screen.types(1, " not sent");
    screen.store(&mut page);
    let gone = page.store().discard(id).unwrap();
    // What waits stays.
    assert_eq!(page.store().layers(id).unwrap().len(), 1);
    assert_eq!(page.store().draft_of(id).unwrap(), None);
    kim(&page, &["a", "b", "Kim's"]);
    page.finish();
    // Then someone takes it back.
    assert!(page.store().put_back(id, gone.clone()).unwrap());
    let screen = Screen::open(&mut page);
    assert_eq!(screen.words(), ["a sent", "b not sent", "Kim's"]);
    // Not over something newer.
    assert!(!page.store().put_back(id, gone).unwrap());
}

#[test]
fn who_can_edit() {
    let mut page = page(&["a"]);
    let id = page.id;
    assert_eq!(page.store().can_edit(id).unwrap(), Ok(()));
    let mut changed = |act: &dyn Fn(&mut crate::wiki::Content)| {
        let mut was = page.store().content(id).unwrap().unwrap();
        // Without any, the copy keeps those that it has.
        was.operations = Some(vec!["read".into(), "update".into()]);
        let mut now = was.clone();
        act(&mut now);
        page.store().put_content(&[now]).unwrap();
        let can = page.store().can_edit(id).unwrap();
        page.store().put_content(&[was]).unwrap();
        can.unwrap_err()
    };
    let read_only = |it: &mut crate::wiki::Content| it.operations = Some(vec!["read".into()]);
    assert_eq!(changed(&read_only), CantEdit::ReadOnly);
    assert_eq!(
        changed(&|it| it.status = Life::Archived),
        CantEdit::Archived
    );
    assert_eq!(changed(&|it| it.status = Life::Trashed), CantEdit::Trashed);
    assert_eq!(changed(&|it| it.live = true), CantEdit::LiveDoc);
    assert_eq!(changed(&|it| it.kind = Kind::Folder), CantEdit::NoText);
    assert_eq!(page.store().can_edit(1).unwrap(), Err(CantEdit::NotHere));
    let large = Text {
        title: "Plan".into(),
        doc: json!({"type": "doc", "content": [{"text": "x".repeat(MOST_BYTES)}]}),
        version: page.store().text(id).unwrap().unwrap().version,
    };
    page.store().put_text(id, &large).unwrap();
    assert_eq!(page.store().can_edit(id).unwrap(), Err(CantEdit::TooLarge));
}
