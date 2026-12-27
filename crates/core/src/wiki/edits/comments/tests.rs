use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, FakeWiki, OTHER_ID, Trouble, doc},
    wiki::{
        Access, Restrictions, Undo, WikiEvent,
        comments::{Stand, Thread, letters, with_waiting},
        edits::tests::{Page, page},
        sync::Part,
    },
};

const POST: &str = "POST /wiki/api/v2/";

/// The letters of the nth place with these words.
fn nth(doc: &Value, words: &str, n: usize) -> Range<usize> {
    let (all, words): (_, Vec<char>) = (letters(doc), words.chars().collect());
    let all = all.windows(words.len()).enumerate();
    let start = all.filter(|(_, it)| *it == words).nth(n).unwrap().0;
    start..start + words.len()
}

impl Page {
    fn threads(&mut self) -> Vec<Thread> {
        let id = self.id;
        self.store().threads(id, ACCOUNT_ID).unwrap()
    }

    fn below(&mut self, text: &str) -> u64 {
        let (id, now) = (self.id, self.now());
        let done = self.store().add_comment(id, &doc(&[text]), None, now);
        done.unwrap().unwrap()
    }

    /// On the nth place of these words in the text that this person sees.
    fn on_words(&mut self, words: &str, n: usize, text: &str) -> u64 {
        let id = self.id;
        let seen = self.store().shown(id).unwrap().unwrap().doc;
        self.on_text(&seen, words, n, text)
    }

    fn on_text(&mut self, seen: &Value, words: &str, n: usize, text: &str) -> u64 {
        let (id, now) = (self.id, self.now());
        let on = Some((seen, nth(seen, words, n)));
        let done = self.store().add_comment(id, &doc(&[text]), on, now);
        done.unwrap().unwrap()
    }

    fn answer(&mut self, comment: u64, text: &str) -> u64 {
        let now = self.now();
        let done = self.store().reply(comment, &doc(&[text]), now);
        done.unwrap().unwrap()
    }

    fn rewrite(&mut self, comment: u64, text: &str) -> Result<(), NotNow> {
        let now = self.now();
        let store = self.store();
        store
            .edit_comment(comment, &doc(&[text]), ACCOUNT_ID, now)
            .unwrap()
    }

    fn resolve(&mut self, comment: u64, to: bool) {
        let now = self.now();
        self.store().resolve(comment, to, now).unwrap().unwrap();
    }

    fn delete(&mut self, comment: u64) -> Result<(), NotNow> {
        let now = self.now();
        self.store()
            .delete_comment(comment, ACCOUNT_ID, now)
            .unwrap()
    }

    /// What the site has: the texts of its comments, from the first to the last.
    fn comments_there(&self) -> Vec<String> {
        let mut all = Vec::new();
        for list in calls::BOTH {
            let line = format!("GET /wiki/api/v2/{list}?body-format=atlas_doc_format");
            let answer = self.it.wiki.send(&line, Value::Null).1;
            let found = answer["results"].as_array().unwrap().iter();
            all.extend(found.map(|it| words(&crate::wiki::calls::doc_in(it).unwrap())));
        }
        all.sort();
        all
    }

    fn mark_of(&self, comment: u64) -> String {
        let line = format!("GET /wiki/api/v2/inline-comments/{comment}");
        let answer = self.it.wiki.send(&line, Value::Null).1;
        answer["properties"]["inlineMarkerRef"]
            .as_str()
            .unwrap()
            .into()
    }

    fn real(&mut self, comment: u64) -> u64 {
        let id = self.store().real_id(comment).unwrap();
        assert!(!is_new(id));
        id
    }

    fn refused(&mut self) -> Vec<Why> {
        let states = self.states().into_iter();
        states
            .filter_map(|it| match it {
                WikiState::Refused(why) => Some(why),
                _ => None,
            })
            .collect()
    }

    /// Only this person may see the page from now on. The free plan refuses it.
    fn close(&mut self) -> Undo {
        let (id, now) = (self.id, self.now());
        let open = Restrictions {
            access: Access::Everyone,
            all: Vec::new(),
        };
        let closed = Restrictions {
            access: Access::Nothing,
            ..open.clone()
        };
        let both = (&open, &closed);
        let done = self.store().restrict(id, both, ACCOUNT_ID, false, now);
        done.unwrap().unwrap()
    }

    fn administer(&mut self, may: bool) {
        let space = self.it.space;
        let mut space = self.store().space(space).unwrap().unwrap();
        let all = ["read", "administer"];
        let all = all.iter().filter(|it| may || **it != "administer");
        space.operations = Some(all.map(|it| it.to_string()).collect());
        self.store().put_spaces(&[space]).unwrap();
    }
}

fn words(doc: &Value) -> String {
    crate::adf::plain(doc)
}

fn texts(threads: &[Thread]) -> Vec<(String, Vec<String>)> {
    let text = |it: &crate::wiki::comments::Shown| words(&it.comment.doc);
    let all = threads.iter();
    all.map(|it| (text(&it.first), it.replies.iter().map(text).collect()))
        .collect()
}

fn one(text: &str, replies: &[&str]) -> (String, Vec<String>) {
    (
        text.into(),
        replies.iter().map(|it| it.to_string()).collect(),
    )
}

#[test]
fn below_a_page() {
    let mut p = page(&["a"]);
    let first = p.below("Hello");
    let second = p.answer(first, "And hello");
    p.answer(second, "Bye");
    let wanted = [one("Hello", &["And hello", "Bye"])];
    let threads = p.threads();
    assert_eq!(texts(&threads), wanted);
    assert_eq!(threads[0].stand, Stand::Footer);
    assert_eq!(threads[0].first.comment.by.as_deref(), Some(ACCOUNT_ID));
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["And hello", "Bye", "Hello"]);
    let threads = p.threads();
    assert_eq!(texts(&threads), wanted);
    let real = p.real(first);
    assert_eq!(threads[0].first.comment.id, real);
    assert_eq!(p.versions(), 1);
}

#[test]
fn below_a_blog_post() {
    let mut p = page(&["a"]);
    p.id = p.it.wiki.blog(p.it.space, "News", doc(&["one two"]));
    p.it.only(Part::Changes);
    p.it.only(Part::Texts);
    p.below("Hello");
    p.on_words("two", 0, "Why?");
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["Hello", "Why?"]);
}

/// The same words five times, also over the end of a block and inside a longer word.
#[test]
fn third_of_five() {
    let mut p = page(&["fox and fox", "a foxtail", "fox", "fox"]);
    let comment = p.on_words("fox", 2, "Which one?");
    let threads = p.threads();
    let id = p.id;
    let text = p.store().shown(id).unwrap().unwrap().doc;
    let third = nth(&text, "fox", 2);
    assert_eq!(threads[0].stand, Stand::Open(third.clone()));
    let marked = with_waiting(&text, &threads);
    let here = |doc: &Value, mark: &str| crate::wiki::comments::place(doc, mark);
    let wanted = crate::wiki::comments::Place::Here(third.clone());
    assert_eq!(here(&marked, &comment.to_string()), wanted);
    p.send();
    assert_eq!(p.states(), []);
    let real = p.real(comment);
    assert_eq!(here(&p.it.wiki.text(id), &p.mark_of(real)), wanted);
    // Its mark is here too, so it never was without a place.
    assert_eq!(p.threads()[0].stand, Stand::Open(third));
    assert_eq!(p.versions(), 1);
}

#[test]
fn words_changed() {
    let mut p = page(&[
        "The first plan is about the garden.",
        "The second plan is about the house.",
    ]);
    let comment = p.on_words("plan", 1, "Which one?");
    // Another one comes before it, and the copy doesn't know.
    let more = [
        "A plan.",
        "The first plan is about the garden.",
        "The second plan is about the house.",
    ];
    p.kim.publish(p.id, doc(&more));
    p.send();
    assert_eq!(p.states(), []);
    let text = p.it.wiki.text(p.id);
    let real = p.real(comment);
    let wanted = crate::wiki::comments::Place::Here(nth(&text, "plan", 2));
    assert_eq!(
        crate::wiki::comments::place(&text, &p.mark_of(real)),
        wanted
    );

    // The words go while there are others like them. It asks, and nothing is sent.
    p.it.only(Part::Changes);
    p.it.only(Part::Texts);
    p.on_words("plan", 2, "And this?");
    p.kim.publish(p.id, doc(&more[..2]));
    p.it.wiki.forget_requests();
    p.send();
    assert_eq!(p.refused(), [Why::WordsGone]);
    assert_eq!(p.it.asked(POST), [""; 0]);
    let edit = p.store().edits().unwrap()[0].id;
    p.store().retry(edit).unwrap();
    p.send();
    assert_eq!(p.refused(), [Why::WordsGone]);
    p.store().put_below(edit).unwrap().unwrap();
    p.send();
    assert_eq!(p.states(), []);
    let threads = p.threads();
    let last = &threads.last().unwrap();
    assert_eq!(last.stand, Stand::Footer);
    assert_eq!(last.first.comment.doc["content"][0]["type"], "blockquote");
    assert_eq!(words(&last.first.comment.doc), "plan And this?");
}

/// Someone publishes between looking and sending.
#[test]
fn page_changes_just_then() {
    let mut p = page(&["The first plan is about the garden."]);
    let id = p.id;
    p.on_words("plan", 0, "Which one?");
    let change = move |wiki: &FakeWiki| {
        let kim = wiki.other_person();
        kim.publish(id, doc(&["A plan.", "The first plan is about the garden."]));
    };
    p.it.wiki
        .before(1, "POST /wiki/api/v2/inline-comments", change);
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.it.asked("POST /wiki/api/v2/inline-comments").len(), 2);
    let text = p.it.wiki.text(id);
    assert_eq!(p.threads()[0].stand, Stand::Open(nth(&text, "plan", 1)));
}

#[test]
fn lost_answer() {
    for is_inline in [false, true] {
        for trouble in [Trouble::LoseAfter, Trouble::LoseBefore] {
            let mut p = page(&["one two"]);
            // Kim says the same, and so did I before.
            p.it.wiki.comment(p.id, "Hello");
            p.it.wiki.inline_comment(p.id, "two", "Hello");
            p.kim.comment(p.id, "Hello");
            p.kim.inline_comment(p.id, "two", "Hello");
            p.it.only(Part::Comments);
            p.it.only(Part::Texts);
            let comment = match is_inline {
                true => p.on_words("two", 0, "Hello"),
                false => p.below("Hello"),
            };
            p.it.wiki.trouble_at(POST, trouble);
            p.send();
            assert_eq!(p.states(), [WikiState::Sending]);
            p.kim.comment(p.id, "Hello");
            // It can come in with the changes before that.
            p.it.only(Part::Changes);
            let there = p.comments_there().len();
            let arrived = trouble == Trouble::LoseAfter;
            assert_eq!(there, 5 + usize::from(arrived));
            assert_eq!(p.threads().len(), 6);
            p.it.restart();
            if !arrived {
                p.wait(1);
                p.send();
                assert_eq!(p.comments_there().len(), 5, "it can still arrive");
            }
            p.finish();
            assert_eq!(p.states(), []);
            assert_eq!(p.comments_there().len(), 6);
            let real = p.real(comment);
            let threads = p.threads();
            assert_eq!(threads.len(), 6);
            let own = threads
                .iter()
                .find(|it| it.first.comment.id == real)
                .unwrap();
            assert_eq!(own.stand == Stand::Footer, !is_inline);
        }
    }
}

/// One of two that are the same came in, and nobody knows of the other.
#[test]
fn two_lost_and_one_came_in() {
    let mut p = page(&["a"]);
    p.below("+1");
    p.below("+1");
    p.it.wiki.trouble_at(POST, Trouble::LoseAfter);
    p.it.wiki.trouble_at(POST, Trouble::LoseBefore);
    p.send();
    p.it.only(Part::Changes);
    assert_eq!(p.comments_there().len(), 1);
    assert_eq!(p.threads().len(), 2);
}

/// Two of the same, and both answers get lost. Each finds its own.
#[test]
fn two_lost_answers() {
    let mut p = page(&["a"]);
    let all = [p.below("+1"), p.below("+1")];
    p.it.wiki.trouble_at(POST, Trouble::LoseAfter);
    p.send();
    p.it.wiki.trouble_at(POST, Trouble::LoseAfter);
    p.finish();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["+1", "+1"]);
    assert_ne!(p.real(all[0]), p.real(all[1]));
}

/// The request arrives after Jirst gave up on it and looked.
#[test]
fn arrives_late() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    p.it.wiki.trouble_at(POST, Trouble::LoseBefore);
    p.send();
    p.wait(1);
    p.send();
    assert_eq!(p.it.wiki.arrive_late().0, 201);
    p.wait(3);
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["Hello"]);
    p.real(comment);
}

#[test]
fn resolved_by_someone() {
    let mut p = page(&["one two"]);
    let comment = p.it.wiki.inline_comment(p.id, "two", "Why?");
    p.it.only(Part::Changes);
    p.it.only(Part::Texts);
    assert_eq!(p.threads()[0].stand, Stand::Open(4..7));
    let line = format!("PUT /wiki/api/v2/inline-comments/{comment}");
    let body = json!({"version": {"number": 2}, "resolved": true});
    assert_eq!(p.kim.send(&line, body).0, 200);
    p.it.only(Part::Comments);
    let threads = p.threads();
    assert_eq!(threads[0].stand, Stand::Resolved(Some(4..7)));
    let about = threads[0].first.comment.about.clone().unwrap();
    assert_eq!(about.by.as_deref(), Some(OTHER_ID));
    assert_eq!(p.versions(), 1);
}

#[test]
fn resolve_and_reopen() {
    let mut p = page(&["one two"]);
    let comment = p.on_words("two", 0, "Why?");
    // Before Confluence has it.
    p.resolve(comment, true);
    assert_eq!(p.threads()[0].stand, Stand::Resolved(Some(4..7)));
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.threads()[0].stand, Stand::Resolved(Some(4..7)));

    // The last one counts, and nothing goes when nothing changes.
    p.resolve(comment, false);
    p.resolve(comment, true);
    assert_eq!(p.states(), []);
    p.resolve(comment, false);
    p.it.wiki
        .trouble_at("PUT /wiki/api/v2/inline", Trouble::LoseAfter);
    p.send();
    assert_eq!(p.states(), [WikiState::Sending]);
    // One is on its way, and the person thinks again.
    p.resolve(comment, true);
    assert_eq!(p.states().len(), 2);
    p.finish();
    assert_eq!(p.states(), []);
    p.it.only(Part::Comments);
    assert_eq!(p.threads()[0].stand, Stand::Resolved(Some(4..7)));
    let below = p.below("Hello");
    let now = p.now();
    let done = p.store().resolve(below, true, now).unwrap();
    assert_eq!(done, Err(NotNow::NoWords));
}

#[test]
fn likes_a_comment() {
    let mut p = page(&["one two"]);
    let theirs = p.it.wiki.comment(p.id, "Hello");
    let like = format!("/wiki/rest/api/relation/like/from/user/current/to/content/{theirs}");
    let other = p.it.wiki.other_person();
    assert_eq!(other.send(&format!("PUT {like}"), json!({})).0, 200);
    p.it.syncer.open = Some(p.id);
    p.it.only(Part::Open);
    let likes = |p: &mut Page, at: usize| {
        let it = &p.threads()[at].first.comment;
        (it.likes, it.liked)
    };
    assert_eq!(likes(&mut p, 0), (Some(1), Some(false)));
    let set = |p: &mut Page, id: u64, to: bool| {
        let now = p.now();
        p.store().like_comment(id, to, now).unwrap().unwrap();
    };
    // The last one counts, and nothing goes when nothing changes.
    set(&mut p, theirs, true);
    assert_eq!(likes(&mut p, 0), (Some(2), Some(true)));
    set(&mut p, theirs, false);
    assert_eq!((p.states(), likes(&mut p, 0).0), (vec![], Some(1)));
    set(&mut p, theirs, true);
    p.it.wiki
        .trouble_at("PUT /wiki/rest/api/relation", Trouble::LoseAfter);
    p.finish();
    assert_eq!(
        (p.states(), likes(&mut p, 0)),
        (vec![], (Some(2), Some(true)))
    );
    p.it.only(Part::Open);
    assert_eq!(likes(&mut p, 0), (Some(2), Some(true)));
    let names =
        p.it.syncer
            .ask(|client| calls::who_likes(client, theirs))
            .unwrap();
    assert_eq!(names.len(), 2);

    // One that Confluence doesn't have yet.
    let own = p.below("Mine");
    set(&mut p, own, true);
    p.send();
    assert_eq!(
        (p.states(), likes(&mut p, 1)),
        (vec![], (Some(1), Some(true)))
    );
    let own = p.real(own);

    // And one that is gone meanwhile.
    let line = format!("DELETE /wiki/api/v2/footer-comments/{own}");
    p.it.wiki.send(&line, Value::Null);
    set(&mut p, own, false);
    p.send();
    assert_eq!(p.refused(), [Why::CommentGone]);
}

/// Sending it and forgetting what was half-written happen together, or not at all.
#[test]
fn sends_what_was_half_written() {
    let mut p = page(&["one two"]);
    let theirs = p.it.wiki.comment(p.id, "Hello");
    p.it.syncer.open = Some(p.id);
    p.it.only(Part::Open);
    let (id, now, key) = (p.id, p.now(), format!("answer {theirs}"));
    let store = p.store();
    let half = json!({"doc": doc(&["Mine"])});
    for place in ["new", &key] {
        store.set_half_comment(id, place, Some(&half)).unwrap();
    }
    store.sending(&key);
    let refused = store.reply(theirs, &doc(&[""]), now).unwrap();
    assert_eq!(refused, Err(NotNow::NoText));
    assert_eq!(store.half_comments(id).unwrap().len(), 2);
    store.sending(&key);
    store.reply(theirs, &doc(&["Mine"]), now).unwrap().unwrap();
    let left = store.half_comments(id).unwrap();
    assert_eq!(left, [("new".to_string(), half)]);
}

/// The likes come after the comments, and those don't wait for them.
#[test]
fn comments_without_their_likes() {
    let mut p = page(&["one two"]);
    p.it.syncer.open = Some(p.id);
    p.it.only(Part::Open);
    p.it.wiki.comment(p.id, "Hello");
    p.it.wiki.trouble_at(
        "content/search?cql=type%20%3D%20comment",
        Trouble::Refuse(500, "Oops"),
    );
    p.it.events();
    p.it.only(Part::Open);
    assert_eq!(p.threads().len(), 1);
    assert!(p.it.events().contains(&WikiEvent::Changed(vec![p.id])));
}

/// What a screen keeps of a comment on words until it is sent: its words, wherever they went.
#[test]
fn half_written_on_words() {
    let mut p = page(&["one two", "three"]);
    let id = p.id;
    let text = p.store().shown(id).unwrap().unwrap().doc;
    let words = crate::wiki::comments::Words::select(&text, nth(&text, "three", 0)).unwrap();
    let half = json!({"on": words, "doc": doc(&["Why"])});
    p.store()
        .set_half_comment(id, "words", Some(&half))
        .unwrap();
    let all = p.store().half_comments(id).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, "words");
    let words: crate::wiki::comments::Words =
        serde_json::from_value(all[0].1["on"].clone()).unwrap();
    let longer = doc(&["zero", "one two", "three"]);
    assert_eq!(words.letters(&longer), Some(nth(&longer, "three", 0)));
    assert_eq!(words.letters(&doc(&["one two"])), None);
    assert!(p.store().may_comment(id).unwrap());
    assert_eq!(p.store().visited_at(id).unwrap(), None);
    let now = p.now();
    p.store().visit(id, now).unwrap();
    assert!(p.store().visited_at(id).unwrap().is_some());
}

#[test]
fn lost_place() {
    let mut p = page(&["one two", "three"]);
    p.it.wiki.inline_comment(p.id, "two", "Why?");
    p.it.only(Part::Changes);
    p.it.only(Part::Texts);
    // Someone deletes the words, and the mark with them.
    p.kim.publish(p.id, doc(&["three"]));
    p.it.only(Part::Changes);
    p.it.only(Part::Texts);
    let threads = p.threads();
    assert_eq!(threads[0].stand, Stand::Lost);
    assert_eq!(
        threads[0].first.comment.about.as_ref().unwrap().words,
        "two"
    );
}

/// A comment comes in before the text with its mark.
#[test]
fn mark_comes_later() {
    let mut p = page(&["one two"]);
    let comment = p.it.wiki.inline_comment(p.id, "two", "Why?");
    let list =
        p.it.syncer
            .ask(|client| calls::one(client, calls::BOTH[1], comment));
    let found = list.unwrap().unwrap();
    p.it.syncer.put_comments(&[found]).unwrap();
    assert_eq!(p.threads()[0].stand, Stand::NotKnown);
    p.it.only(Part::Texts);
    assert_eq!(p.threads()[0].stand, Stand::Open(4..7));
}

#[test]
fn edits_a_comment() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    // Before it goes, in one request.
    p.rewrite(comment, "Hello all").unwrap();
    assert_eq!(p.states().len(), 1);
    p.send();
    assert_eq!(p.comments_there(), ["Hello all"]);
    p.rewrite(comment, "Bye").unwrap();
    p.rewrite(comment, "Hello all").unwrap();
    assert_eq!(p.states(), []);
    p.rewrite(comment, "Bye").unwrap();
    assert_eq!(texts(&p.threads()), [one("Bye", &[])]);
    p.it.wiki.trouble_at("PUT", Trouble::LoseAfter);
    p.send();
    // Changed again while nobody knows whether the first one arrived.
    p.rewrite(comment, "Bye bye").unwrap();
    assert_eq!(texts(&p.threads()), [one("Bye bye", &[])]);
    p.finish();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["Bye bye"]);
    assert_eq!(texts(&p.threads()), [one("Bye bye", &[])]);
    assert_eq!(p.rewrite(comment, " "), Err(NotNow::NoText));

    let theirs = p.kim.comment(p.id, "Mine");
    p.it.only(Part::Changes);
    assert_eq!(p.rewrite(theirs, "Yours"), Err(NotNow::NotYours));
}

/// This person changed it in the browser too.
#[test]
fn edited_on_both_sides() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    p.send();
    let real = p.real(comment);
    let there = |p: &Page, number: u64, text: &str| {
        let line = format!("PUT /wiki/api/v2/footer-comments/{real}");
        let body = json!({"version": {"number": number}, "body": calls::body(&doc(&[text]))});
        assert_eq!(p.it.wiki.send(&line, body).0, 200);
    };
    p.rewrite(comment, "Here").unwrap();
    there(&p, 2, "Browser");
    p.send();
    assert_eq!(p.states(), [WikiState::Conflict]);
    assert_eq!(p.comments_there(), ["Browser"]);
    let edit = p.threads()[0].first.edits[0].clone();
    assert_eq!(words(&edit.data["theirs"]), "Browser");
    assert_eq!(words(&edit.data["doc"]), "Here");
    p.store().retry(edit.id).unwrap();
    p.send();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Here".into()])
    );

    // Or with a text from both.
    p.rewrite(comment, "Again").unwrap();
    there(&p, 4, "Browser");
    p.send();
    p.rewrite(comment, "Both").unwrap();
    p.send();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Both".into()])
    );
}

#[test]
fn deletes_a_comment() {
    let mut p = page(&["one two"]);
    p.administer(false);
    // One that never went.
    let comment = p.below("Oops");
    p.delete(comment).unwrap();
    assert_eq!(p.states(), []);

    let comment = p.on_words("two", 0, "Why?");
    p.send();
    p.rewrite(comment, "Why not?").unwrap();
    p.delete(comment).unwrap();
    assert_eq!((p.states().len(), p.threads().len()), (1, 0));
    p.it.wiki.trouble_at("DELETE", Trouble::LoseAfter);
    p.send();
    p.finish();
    assert_eq!((p.states(), p.comments_there()), (vec![], vec![]));

    let theirs = p.kim.comment(p.id, "Mine");
    p.it.only(Part::Changes);
    assert_eq!(p.delete(theirs), Err(NotNow::NotYours));
    p.administer(true);
    p.delete(theirs).unwrap();
    p.send();
    assert_eq!((p.states(), p.comments_there()), (vec![], vec![]));
}

#[test]
fn deletes_one_with_replies() {
    let mut p = page(&["one two"]);
    p.administer(false);
    let comment = p.on_words("two", 0, "Why?");
    let reply = p.answer(comment, "Because");
    // The answer waits, and counts already.
    assert_eq!(p.delete(comment), Err(NotNow::HasReplies));
    p.send();
    assert_eq!(p.delete(comment), Err(NotNow::HasReplies));
    p.administer(true);
    p.delete(comment).unwrap();
    // Its answer stays, on words of nobody, before and after.
    for _ in 0..2 {
        let threads = p.threads();
        assert_eq!(texts(&threads), [one("Because", &[])]);
        assert_eq!(threads[0].stand, Stand::Lost);
        p.send();
        assert_eq!(p.states(), []);
    }
    assert_eq!(p.threads()[0].first.comment.id, p.real(reply));

    // Someone answers just before it goes.
    let comment = p.below("Hello");
    p.send();
    let real = p.real(comment);
    p.delete(comment).unwrap();
    let body = json!({"parentCommentId": real.to_string(), "body": calls::body(&doc(&["Hi"]))});
    assert_eq!(p.kim.send("POST /wiki/api/v2/footer-comments", body).0, 201);
    p.send();
    assert_eq!(p.refused(), [Why::HasReplies]);
    assert_eq!(p.comments_there(), ["Because", "Hello", "Hi"]);
    let edit = p.store().edits().unwrap()[0].id;
    p.store().retry(edit).unwrap();
    p.send();
    assert_eq!(p.comments_there(), ["Because", "Hi"]);
}

/// A publish that someone has to look at doesn't hold up a comment, nor the other way round.
#[test]
fn beside_the_page() {
    let mut p = page(&["one two"]);
    p.put(&["one two three"]);
    p.it.wiki.trouble_at("PUT", Trouble::Refuse(400, "no"));
    p.below("Hello");
    p.send();
    assert_eq!(p.refused(), [Why::Said("no".into())]);
    assert_eq!(p.comments_there(), ["Hello"]);

    let mut p = page(&["one two"]);
    p.below("Hello");
    p.it.wiki.trouble_at(POST, Trouble::Refuse(400, "no"));
    p.send();
    p.put(&["one two three"]);
    p.send();
    assert_eq!(p.refused(), [Why::Said("no".into())]);
    assert_eq!(p.site(), ["one two three"]);
}

/// What someone says on a page that they just closed for others may not go before that.
#[test]
fn after_a_restriction() {
    for is_undo in [true, false] {
        let mut p = page(&["a"]);
        let there = p.below("Hello");
        p.send();
        let undo = p.close();
        p.below("Secret");
        p.rewrite(there, "Also secret").unwrap();
        p.send();
        assert_eq!(p.refused(), [Why::CantRestrict]);
        assert_eq!(p.comments_there(), ["Hello"]);

        // Without the restriction more people would read them than this person thought.
        let edit = p.store().edits().unwrap()[0].id;
        match is_undo {
            true => {
                let now = p.now();
                let _ = p.store().undo(&undo, now).unwrap().unwrap();
            }
            false => p.store().drop_edit(edit).unwrap().unwrap(),
        }
        p.finish();
        assert_eq!(p.comments_there(), ["Hello"], "{is_undo}");
        assert_eq!(p.refused(), [Why::NotRestricted, Why::NotRestricted]);

        for edit in p.store().edits().unwrap() {
            p.store().retry(edit.id).unwrap();
        }
        p.finish();
        assert_eq!(p.states(), []);
        assert_eq!(p.comments_there(), ["Also secret", "Secret"]);
    }
}

/// A picture waits for the same people as its comment, and goes along when that is tried again.
#[test]
fn picture_after_a_restriction() {
    let mut p = page(&["a"]);
    let restriction = p.close();
    let (id, now) = (p.id, p.now());
    let bytes = crate::wiki::edits::FileBytes::Here(b"dot");
    let mark = p.store().keep_file("dot.png", bytes, now).unwrap();
    let mut text = doc(&["Look"]);
    text["content"].as_array_mut().unwrap().push(picture(&mark));
    let done = p.store().add_comment(id, &text, None, now);
    done.unwrap().unwrap();
    let _ = p.store().undo(&restriction, now).unwrap().unwrap();
    p.finish();
    assert_eq!(p.refused(), [Why::NotRestricted, Why::NotRestricted]);
    let edits = p.store().edits().unwrap();
    let comment = edits.iter().find(|it| it.step == COMMENT).unwrap().id;
    p.store().retry(comment).unwrap();
    p.finish();
    assert_eq!((p.states(), p.comments_there().len()), (vec![], 1));
}

/// What says nothing about who may read the page doesn't hold a comment up.
#[test]
fn after_a_refused_star() {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    let _ = p.store().star(id, true, now).unwrap().unwrap();
    let star = p.store().edits().unwrap()[0].id;
    let state = WikiState::Refused(Why::NotAllowed);
    p.store().stop_edit(star, &state).unwrap();
    p.below("Hello");
    p.send();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![state], vec!["Hello".into()])
    );
}

/// Words that only this person has until they publish.
#[test]
fn on_a_draft() {
    let mut p = page(&["This was one of the two"]);
    p.write(&["This was one of the two", "three four"]);
    let draft = p.draft().unwrap().doc;
    p.on_text(&draft, "four", 0, "Why?");
    let on_old = p.on_text(&draft, "two", 0, "And this?");
    p.send();
    assert_eq!(p.comments_there(), ["And this?"]);
    p.real(on_old);
    let waits = p
        .threads()
        .into_iter()
        .find(|it| words(&it.first.comment.doc) == "Why?");
    assert_eq!(waits.unwrap().stand, Stand::NotKnown);
    assert!(p.it.syncer.edits_due().unwrap() > Duration::from_secs(5));
    p.publish();
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["And this?", "Why?"]);
    assert_eq!(p.site(), ["This was one of the two", "three four"]);
}

#[test]
fn half_written_answer_follows() {
    let mut p = page(&["a"]);
    let (id, comment) = (p.id, p.below("Hello"));
    let half = doc(&["half"]);
    let place = |id: u64| format!("answer {id}");
    p.store()
        .set_half_comment(id, &place(comment), Some(&half))
        .unwrap();
    p.send();
    let real = p.real(comment);
    let now = p.store().half_comment(id, &place(real)).unwrap();
    assert_eq!(now, Some(half));
    // An editor that is still open has the temporary one.
    let more = doc(&["half and more"]);
    p.store()
        .set_half_comment(id, &place(comment), Some(&more))
        .unwrap();
    for id_of in [comment, real] {
        let now = p.store().half_comment(id, &place(id_of)).unwrap();
        assert_eq!(now.as_ref(), Some(&more));
    }
}

#[test]
fn refusals() {
    // The page went to the trash.
    let mut p = page(&["one two"]);
    p.below("Hello");
    let line = format!("DELETE /wiki/api/v2/pages/{}", p.id);
    p.kim.send(&line, Value::Null);
    p.send();
    assert_eq!(p.refused(), [Why::Trashed]);

    // The comment that it answers went.
    let mut p = page(&["one two"]);
    let theirs = p.kim.comment(p.id, "Hello");
    p.it.only(Part::Changes);
    p.answer(theirs, "Hi");
    p.kim.send(
        &format!("DELETE /wiki/api/v2/footer-comments/{theirs}"),
        Value::Null,
    );
    p.send();
    assert_eq!(p.refused(), [Why::CommentGone]);

    // This person lost the right.
    let mut p = page(&["one two"]);
    p.below("Hello");
    p.it.wiki.forbid("create comment");
    p.send();
    assert_eq!(p.refused(), [Why::NotAllowed]);
    p.it.look_open(p.id);
    let (id, now) = (p.id, p.now());
    let done = p
        .store()
        .add_comment(id, &doc(&["More"]), None, now)
        .unwrap();
    assert_eq!(done, Err(NotNow::NoComments));

    // A dead login is no reason to refuse anything.
    let mut p = page(&["one two"]);
    p.below("Hello");
    p.it.wiki.sign_out();
    p.send_in_vain();
    assert_eq!(p.states(), [WikiState::Waiting]);
}

#[test]
fn takes_one_back() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    let reply = p.answer(comment, "And");
    let edits = p.store().edits().unwrap();
    let done = p.store().drop_edit(edits[0].id).unwrap();
    assert_eq!(done, Err(NotNow::HasReplies));
    p.rewrite(reply, "Or").unwrap();
    p.store().drop_edit(edits[1].id).unwrap().unwrap();
    p.store().drop_edit(edits[0].id).unwrap().unwrap();
    assert_eq!(p.states(), []);
}

/// A row that nobody can read holds up nothing else.
#[test]
fn unreadable_comment() {
    for data in ["x'7b'", "'{}'"] {
        let mut p = page(&["a"]);
        p.below("Lost");
        let change = p.store().change().unwrap();
        change
            .execute_batch(&format!("UPDATE edit SET data = {data}"))
            .unwrap();
        change.commit().unwrap();
        p.below("Hello");
        p.send();
        assert_eq!(p.comments_there(), ["Hello"]);
        assert_eq!(p.refused(), [Why::Unreadable]);
        assert_eq!(p.threads().len(), 1);
        let edit = p.store().edits().unwrap()[0].id;
        p.store().drop_edit(edit).unwrap().unwrap();
    }
}

fn picture(mark: &str) -> Value {
    let id = crate::edits::waiting_id(mark);
    json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [
        {"type": "media", "attrs": {"type": "file", "id": id, "collection": "", "alt": "dot.png"}}]})
}

#[test]
fn picture_first() {
    for is_refused in [false, true] {
        let mut p = page(&["a"]);
        let (id, now) = (p.id, p.now());
        let bytes = crate::wiki::edits::FileBytes::Here(b"dot");
        let mark = p.store().keep_file("dot.png", bytes, now).unwrap();
        let mut text = doc(&["Look"]);
        text["content"].as_array_mut().unwrap().push(picture(&mark));
        p.store()
            .add_comment(id, &text, None, now)
            .unwrap()
            .unwrap();
        // The file waits for nothing of the page, and the page not for it.
        p.put(&["b"]);
        p.it.wiki.trouble_at("PUT", Trouble::Refuse(400, "no"));
        if is_refused {
            p.it.wiki
                .trouble_at("child/attachment", Trouble::Refuse(413, "too large"));
        }
        p.send();
        if is_refused {
            assert_eq!(p.comments_there(), [""; 0]);
            let shown = p.threads().remove(0).first.edits;
            assert!(
                shown
                    .iter()
                    .any(|it| matches!(it.state, WikiState::Refused(_)))
            );
            let edits = p.store().edits().unwrap();
            let file = edits.iter().find(|it| it.step == COMMENT_FILE).unwrap().id;
            // Without it, its name stays.
            p.store().drop_edit(file).unwrap().unwrap();
            p.send();
            assert_eq!(p.comments_there(), ["Look dot.png"]);
            continue;
        }
        let threads = p.threads();
        let doc = &threads[0].first.comment.doc;
        let media = &doc["content"][1]["content"][0]["attrs"];
        assert!(mark_of(media).is_none() && media["id"].is_string(), "{doc}");
        assert_eq!(p.store().files(id).unwrap().len(), 1);
        assert_eq!(p.states().len(), 1, "the publish");
    }
}

/// The person goes on typing while Jirst looks at the page to send what was there.
#[test]
fn changed_while_it_goes() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    let (id, now) = (p.id, p.now());
    let mut other = p.it.again();
    p.it.wiki
        .before(1, &format!("GET /wiki/api/v2/pages/{id}"), move |_| {
            let done = other.edit_comment(comment, &doc(&["Hello all"]), ACCOUNT_ID, now);
            done.unwrap().unwrap();
        });
    p.finish();
    assert_eq!(p.states(), []);
    assert_eq!(p.comments_there(), ["Hello all"]);
}

/// The answer gets lost, and then the page is in the trash for a while.
#[test]
fn lost_answer_and_the_trash() {
    for then in ["again", "change", "delete"] {
        let mut p = page(&["a"]);
        let comment = p.below("Hello");
        p.it.wiki.trouble_at(POST, Trouble::LoseAfter);
        p.send();
        let line = format!("DELETE /wiki/api/v2/pages/{}", p.id);
        p.kim.send(&line, Value::Null);
        p.finish();
        assert_eq!(p.refused(), [Why::Trashed]);
        let body = json!({"id": p.id.to_string(), "status": "current", "title": "Plan",
            "body": calls::body(&doc(&["a"])), "version": {"number": 2}});
        let line = format!("PUT /wiki/api/v2/pages/{}", p.id);
        assert_eq!(p.kim.send(&line, body).0, 200);
        let edit = p.store().edits().unwrap()[0].id;
        let there: &[&str] = match then {
            "again" => {
                p.store().retry(edit).unwrap();
                &["Hello"]
            }
            "change" => {
                p.rewrite(comment, "Bye").unwrap();
                &["Bye"]
            }
            _ => {
                p.delete(comment).unwrap();
                &[]
            }
        };
        p.finish();
        assert_eq!(p.comments_there(), there, "{then}");
        assert_eq!(p.states(), [], "{then}");
    }
}

/// What a deletion waits for never comes.
#[test]
fn deletes_after_a_stopped_change() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    p.send();
    let real = p.real(comment);
    p.rewrite(comment, "Here").unwrap();
    p.it.wiki.trouble_at("PUT", Trouble::LoseBefore);
    p.send();
    p.delete(comment).unwrap();
    let line = format!("PUT /wiki/api/v2/footer-comments/{real}");
    let body = json!({"version": {"number": 2}, "body": calls::body(&doc(&["Browser"]))});
    assert_eq!(p.it.wiki.send(&line, body).0, 200);
    p.finish();
    assert_eq!((p.states(), p.comments_there()), (vec![], vec![]));

    // A new one that is refused, or that never arrives.
    for trouble in [Trouble::Refuse(400, "no"), Trouble::LoseBefore] {
        let mut p = page(&["a"]);
        let comment = p.below("Hello");
        p.it.wiki.trouble_at(POST, Trouble::LoseBefore);
        p.send();
        p.delete(comment).unwrap();
        p.it.wiki.trouble_at(POST, trouble);
        p.finish();
        assert_eq!((p.states(), p.comments_there()), (vec![], vec![]));
        assert_eq!(p.threads().len(), 0);
    }

    // A reply that is refused.
    let mut p = page(&["a"]);
    p.administer(true);
    let comment = p.below("Hello");
    p.send();
    p.answer(comment, "Hi");
    p.it.wiki.trouble_at(POST, Trouble::Refuse(400, "no"));
    p.send();
    p.delete(comment).unwrap();
    p.send();
    assert_eq!(p.comments_there(), [""; 0]);
    assert_eq!(p.refused(), [Why::Said("no".into())]);
}

/// The second change was made on top of one that never came.
#[test]
fn change_after_a_refused_one() {
    for takes_back in [false, true] {
        let mut p = page(&["a"]);
        let comment = p.below("Hello");
        p.send();
        p.rewrite(comment, "One").unwrap();
        p.it.wiki.trouble_at("PUT", Trouble::LoseBefore);
        p.send();
        p.rewrite(comment, "Two").unwrap();
        p.wait(3);
        if takes_back {
            let edit = p.store().edits().unwrap()[0].id;
            let state = WikiState::Refused(Why::Said("no".into()));
            p.store().stop_edit(edit, &state).unwrap();
            p.store().drop_edit(edit).unwrap().unwrap();
        } else {
            p.it.wiki.trouble_at("PUT", Trouble::Refuse(400, "no"));
        }
        p.finish();
        assert_eq!(
            (p.states(), p.comments_there()),
            (vec![], vec!["Two".into()])
        );
    }
}

#[test]
fn damaged_page() {
    let mut p = page(&["one two"]);
    let other = p.it.wiki.page(p.it.space, "Other", doc(&["x"]));
    p.it.only(Part::Changes);
    p.write(&["one two three"]);
    p.on_words("two", 0, "Why?");
    let change = p.store().change().unwrap();
    change
        .execute_batch("UPDATE layer SET text = x'7b'")
        .unwrap();
    change.commit().unwrap();
    let now = p.now();
    let done = p.store().add_comment(other, &doc(&["Hello"]), None, now);
    done.unwrap().unwrap();
    p.send();
    assert_eq!(p.comments_there(), ["Hello"]);
    assert!(p.it.syncer.edits_due().is_some());
}

/// The page goes right after the comment did.
#[test]
fn page_goes_after_a_deletion() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    p.send();
    p.delete(comment).unwrap();
    let id = p.id;
    p.it.wiki
        .after(1, "DELETE /wiki/api/v2/footer-comments", move |wiki| {
            for end in ["", "?purge=true"] {
                wiki.send(&format!("DELETE /wiki/api/v2/pages/{id}{end}"), Value::Null);
            }
        });
    p.send();
    assert_eq!(p.states(), []);
}

/// Someone answers a comment and then deletes that, before the answer is through.
#[test]
fn deletes_after_an_own_reply() {
    let troubles = [
        Trouble::LoseAfter,
        Trouble::LoseBefore,
        Trouble::Refuse(409, "met"),
    ];
    for trouble in troubles {
        let mut p = page(&["a"]);
        p.administer(true);
        let comment = p.below("Hello");
        p.send();
        p.answer(comment, "Hi");
        p.it.wiki.trouble_at(POST, trouble);
        p.send();
        p.delete(comment).unwrap();
        p.finish();
        let there = vec!["Hi".to_string()];
        assert_eq!(
            (p.states(), p.comments_there()),
            (vec![], there),
            "{trouble:?}"
        );
    }

    // An answer that can't go doesn't hold it up.
    let mut p = page(&["a"]);
    p.administer(true);
    let comment = p.below("Hello");
    p.send();
    let _ = p.close();
    p.answer(comment, "Secret");
    p.delete(comment).unwrap();
    p.finish();
    assert_eq!(p.comments_there(), [""; 0]);
}

/// Only another text helps, so the old one may not go out again.
#[test]
fn refused_after_a_lost_answer() {
    let mut p = page(&["a"]);
    let comment = p.below("Long");
    p.it.wiki.trouble_at(POST, Trouble::LoseBefore);
    p.send();
    p.wait(3);
    p.it.wiki.trouble_at(POST, Trouble::Refuse(400, "too long"));
    p.send();
    assert_eq!(p.refused(), [Why::Said("too long".into())]);
    p.rewrite(comment, "Short").unwrap();
    p.finish();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Short".into()])
    );
    assert_eq!(p.it.asked("PUT"), [""; 0]);
}

/// Does this with the comment while its request is on its way, which is refused with `status`.
fn meanwhile(
    p: &mut Page,
    status: u16,
    act: impl FnOnce(&mut Store, DateTime<Utc>) + Send + 'static,
) {
    let (mut other, now) = (p.it.again(), p.now());
    p.it.wiki.before(1, POST, move |_| act(&mut other, now));
    p.it.wiki.trouble_at(POST, Trouble::Refuse(status, "no"));
    p.send();
}

#[test]
fn changed_on_its_way_and_refused() {
    let mut p = page(&["a"]);
    let comment = p.below("One");
    let two = move |store: &mut Store, now| {
        let done = store.edit_comment(comment, &doc(&["Two"]), ACCOUNT_ID, now);
        done.unwrap().unwrap();
    };
    meanwhile(&mut p, 400, two);
    p.rewrite(comment, "Three").unwrap();
    assert_eq!(texts(&p.threads()), [one("Three", &[])]);
    p.finish();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Three".into()])
    );

    // And with nothing but "Try again", or with its words gone.
    let mut p = page(&["a"]);
    let comment = p.below("One");
    let two = move |store: &mut Store, now| {
        let done = store.edit_comment(comment, &doc(&["Two"]), ACCOUNT_ID, now);
        done.unwrap().unwrap();
    };
    meanwhile(&mut p, 400, two);
    let edit = p.store().edits().unwrap()[0].id;
    p.store().put_below(edit).unwrap().unwrap();
    p.finish();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Two".into()])
    );
    assert_eq!(p.it.asked("PUT"), [""; 0]);
}

/// Nobody may ever read it.
#[test]
fn deleted_on_its_way_and_not_there() {
    let mut p = page(&["a"]);
    let comment = p.below("Oops");
    meanwhile(&mut p, 409, move |store, now| {
        let done = store.delete_comment(comment, ACCOUNT_ID, now);
        done.unwrap().unwrap();
    });
    p.finish();
    assert_eq!((p.states(), p.comments_there()), (vec![], vec![]));
    assert_eq!(p.it.asked(POST).len(), 1);
}

#[test]
fn third_change_after_a_refused_one() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    p.send();
    p.rewrite(comment, "One").unwrap();
    p.it.wiki.trouble_at("PUT", Trouble::LoseBefore);
    p.send();
    p.rewrite(comment, "Two").unwrap();
    let first = p.store().edits().unwrap()[0].id;
    let refused = WikiState::Refused(Why::Said("no".into()));
    p.store().stop_edit(first, &refused).unwrap();
    // Before the second one goes.
    p.rewrite(comment, "Three").unwrap();
    p.finish();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Three".into()])
    );
}

/// The first change did arrive, and the page was in the trash when Jirst looked for it.
#[test]
fn change_after_one_that_arrived() {
    let mut p = page(&["a"]);
    let comment = p.below("Hello");
    p.send();
    let real = p.real(comment);
    p.rewrite(comment, "One").unwrap();
    p.it.wiki.trouble_at("PUT", Trouble::LoseAfter);
    p.send();
    p.rewrite(comment, "Two").unwrap();
    let first = p.store().edits().unwrap()[0].id;
    let gone = WikiState::Refused(Why::CommentGone);
    p.store().stop_edit(first, &gone).unwrap();
    p.finish();
    assert_eq!(
        (p.states(), p.comments_there()),
        (vec![], vec!["Two".into()])
    );
    assert_eq!(p.real(comment), real);
}
