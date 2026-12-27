use serde_json::{Value, json};

use super::*;
use crate::{
    edits::{new_id, waiting_id},
    fake_wiki::{ACCOUNT_ID, Plan, Trouble, doc},
    wiki::{
        Access, Allowed, Layer, LayerKind, PageStatus, Principal, Restrictions, Undo,
        calls::restrictions::of,
        edits::{
            FILE, FileBytes,
            tests::{Page, page, paragraphs},
        },
        layers::{editor, store},
        sync::Part,
    },
};

const POST: &str = "POST /wiki/api/v2/";
const UPLOAD: &str = "child/attachment";
const TITLE_EXISTS: &str = "A page with this title already exists: A page already exists with the \
                            same TITLE in this space";

fn p(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

fn picture(mark: &str) -> Value {
    json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [
        {"type": "media", "attrs": {"type": "file", "id": waiting_id(mark), "collection": "",
            "alt": "roof.png", "width": 4, "height": 3}}]})
}

fn blocks(all: &[Value]) -> Value {
    json!({"type": "doc", "version": 1, "content": all})
}

/// A page that is only here, as `page.id`. The site has "Plan".
fn draft(title: &str, text: Value) -> Page {
    let mut page = page(&["old"]);
    page.id = write_new(&mut page, title, text);
    page
}

fn write_new(page: &mut Page, title: &str, doc: Value) -> u64 {
    let (id, changed) = (new_id(), page.now());
    let (kind, title) = (LayerKind::Draft, title.into());
    let text = Text {
        title,
        doc,
        version: None,
    };
    let layer = Layer {
        content: id,
        kind,
        on: None,
        text,
        changed,
    };
    page.store().put_layers(id, &[layer]).unwrap();
    id
}

fn spot(page: &Page, make: MakeAs, parent: Option<u64>) -> Spot {
    Spot {
        make,
        space: page.it.space,
        parent,
    }
}

fn create(page: &mut Page, make: MakeAs) -> i64 {
    let (id, now, spot) = (page.id, page.now(), spot(page, make, None));
    page.store().create(id, &spot, "", now).unwrap().unwrap()
}

/// Sends whatever happens, and starts again after it.
fn cut(page: &mut Page) {
    let _ = page.it.syncer.send_edits();
    page.it.restart();
}

fn list(page: &Page, plural: &str) -> Vec<Value> {
    let line = format!("GET /wiki/api/v2/{plural}?limit=250");
    let all = page.it.wiki.send(&line, Value::Null).1["results"].take();
    all.as_array().unwrap().clone()
}

/// The ids of what is on the site with this title.
fn titled(page: &Page, plural: &str, title: &str) -> Vec<u64> {
    let all = list(page, plural).into_iter();
    let all = all.filter(|it| it["title"] == title);
    all.map(|it| it["id"].as_str().unwrap().parse().unwrap())
        .collect()
}

/// The real id, and how to ask for its files.
fn files_at(page: &mut Page) -> (u64, String) {
    let id = page.id;
    let row = page.store().content(id).unwrap().unwrap();
    let plural = match row.kind {
        Kind::Blog => "blogposts",
        _ => "pages",
    };
    let line = format!("GET /wiki/api/v2/{plural}/{}/attachments", row.id);
    (row.id, line)
}

/// Name and version of the files of the page.
fn files(page: &mut Page) -> Vec<(String, u64)> {
    let (_, line) = files_at(page);
    let all = page.it.wiki.send(&line, Value::Null).1["results"].take();
    let all = all.as_array().unwrap().iter().map(|it| {
        let number = it["version"]["number"].as_u64().unwrap();
        (it["title"].as_str().unwrap().into(), number)
    });
    let mut all: Vec<_> = all.collect();
    all.sort();
    all
}

/// Every picture in the text on the site is a file of that page.
fn pictures(page: &mut Page) -> usize {
    let (id, line) = files_at(page);
    let there = page.it.wiki.send(&line, Value::Null).1.to_string();
    let mut count = 0;
    crate::edits::change_pictures(&mut page.it.wiki.text(id), &mut |attrs| {
        assert!(there.contains(attrs["id"].as_str().unwrap()), "{attrs}");
        assert_eq!(attrs["collection"], format!("contentId-{id}"));
        count += 1;
        None
    });
    count
}

fn keep(page: &mut Page, name: &str) -> String {
    let now = page.now();
    let bytes = FileBytes::Here(name.as_bytes());
    page.store().keep_file(name, bytes, now).unwrap()
}

fn plural(make: MakeAs) -> &'static str {
    match make {
        MakeAs::BlogPost => "blogposts",
        _ => "pages",
    }
}

fn assert_made(page: &mut Page) {
    assert_made_as(page, MakeAs::Page);
}

/// It has its real id, with nothing left of the temporary one. Gives what the site has.
fn assert_made_as(page: &mut Page, make: MakeAs) -> Value {
    let was = page.id;
    page.id = page.store().real_id(was).unwrap();
    assert!(!is_new(page.id));
    let id = page.id;
    assert_eq!((page.states(), page.draft_words()), (vec![], None));
    let copy = page.store().text(id).unwrap().unwrap();
    assert_eq!(paragraphs(&copy.doc), page.site());
    let line = format!("GET /wiki/api/v2/{}/{id}", plural(make));
    let on_site = page.it.wiki.send(&line, Value::Null).1;
    assert_eq!(on_site["status"], "current");
    assert_eq!(on_site["version"]["number"], copy.version.unwrap().number);
    on_site
}

#[test]
fn create_lost_after() {
    use MakeAs::*;
    let ends = [
        None,
        Some(Trouble::LoseAfter),
        Some(Trouble::LoseBefore),
        Some(Trouble::Refuse(500, "oops")),
    ];
    for make in [Page, LiveDoc, BlogPost] {
        for trouble in ends {
            let mut page = draft(" New ", doc(&["a", "b"]));
            let was = page.id;
            create(&mut page, make);
            trouble.iter().for_each(|it| page.it.wiki.trouble(*it));
            page.send();
            page.it.restart();
            page.finish();
            let there = titled(&page, plural(make), "New");
            assert_eq!(there.len(), 1, "{make:?} {trouble:?}");
            assert_eq!(page.store().real_id(was).unwrap(), there[0]);
            assert_eq!(page.states(), [], "{make:?} {trouble:?}");
            assert_eq!(paragraphs(&page.it.wiki.text(there[0])), ["a", "b"]);
            // By the old id too, because a screen can still have that.
            assert_eq!(page.draft(), None);
            assert_eq!(page.store().remarks(was).unwrap(), []);
            let row = page.store().content(was).unwrap().unwrap();
            assert_eq!((row.id, row.live), (there[0], make == LiveDoc));
            let made = WikiEvent::Made { was, id: there[0] };
            assert!(trouble.is_some() || !page.it.events().contains(&made));
        }
    }
}

#[test]
fn tells_the_new_id() {
    let mut page = draft("New", doc(&["a"]));
    create(&mut page, MakeAs::Page);
    page.send();
    let was = page.id;
    let id = page.store().real_id(was).unwrap();
    assert!(page.it.events().contains(&WikiEvent::Made { was, id }));
    // Someone who still looks at the old one gets the page.
    page.it.look_open(was);
    assert!(page.it.events().contains(&WikiEvent::Changed(vec![id])));
}

/// The first request comes in when nobody waits for it any more.
#[test]
fn arrives_late() {
    // Just before it looks at the title, and just after.
    for moment in ["title=New", POST] {
        for make in [MakeAs::Page, MakeAs::LiveDoc] {
            let mut page = draft("New", doc(&["a"]));
            create(&mut page, make);
            page.it.wiki.trouble(Trouble::LoseBefore);
            page.send();
            page.wait(3);
            page.it.wiki.before(1, moment, |wiki| {
                assert_eq!(wiki.arrive_late().0, 200);
            });
            page.finish();
            assert_eq!(titled(&page, "pages", "New").len(), 1);
            assert_made(&mut page);
        }
    }
}

/// The answer is lost, and before Jirst looks, someone changed what it made.
#[test]
fn lost_and_changed() {
    type Act = fn(&Page, u64);
    let acts: [Act; 3] = [
        |page, id| {
            let line = format!("PUT /wiki/api/v2/pages/{id}/title");
            let body = json!({"status": "current", "title": "Theirs"});
            assert_eq!(page.kim.send(&line, body).0, 200);
        },
        |page, id| page.kim.publish(id, doc(&["a", "kim"])),
        |page, id| {
            let line = format!("DELETE /wiki/api/v2/pages/{id}");
            assert_eq!(page.kim.send(&line, Value::Null).0, 204);
        },
    ];
    for (n, act) in acts.into_iter().enumerate() {
        let mut page = draft("New", doc(&["a"]));
        create(&mut page, MakeAs::Page);
        page.it.wiki.trouble(Trouble::LoseAfter);
        page.send();
        let id = titled(&page, "pages", "New")[0];
        let before = list(&page, "pages").len();
        act(&page, id);
        page.it.restart();
        page.finish();
        let was = page.id;
        assert_eq!(page.store().real_id(was).unwrap(), id, "{n}");
        assert_eq!(list(&page, "pages").len(), before - usize::from(n == 2));
        assert_eq!((page.states(), page.draft()), (vec![], None), "{n}");
        page.id = id;
        assert_eq!(page.title(), if n == 0 { "Theirs" } else { "New" });
        assert_eq!(page.site().len(), if n == 1 { 2 } else { 1 });
    }
}

/// Typing goes on while the answer is lost, and none of it goes twice or gets lost.
#[test]
fn typed_on_while_lost() {
    for trouble in [Trouble::LoseAfter, Trouble::LoseBefore] {
        let mut page = draft("New", doc(&["a"]));
        create(&mut page, MakeAs::Page);
        page.it.wiki.trouble(trouble);
        page.send();
        page.write(&["a", "more"]);
        assert_eq!(create_again(&mut page, "Other"), Err(NotNow::OnItsWay));
        let edit = page.publish();
        // Only what went out can't be taken back.
        page.store().drop_edit(edit).unwrap().unwrap();
        for edit in page.store().edits().unwrap() {
            let done = page.store().drop_edit(edit.id).unwrap();
            assert_eq!(done, Err(NotNow::OnItsWay));
        }
        assert_eq!(page.draft_words().unwrap(), ["a", "more"]);
        page.publish();
        page.write(&["a", "more", "draft"]);
        page.finish();
        let was = page.id;
        page.id = page.store().real_id(was).unwrap();
        assert_eq!(page.site(), ["a", "more"], "{trouble:?}");
        assert_eq!((page.versions(), page.states()), (2, vec![]));
        assert_eq!(page.draft_words().unwrap(), ["a", "more", "draft"]);
    }
}

/// In another space, which isn't possible while it can be on its way.
fn create_again(page: &mut Page, name: &str) -> Result<i64, NotNow> {
    let space = page.it.wiki.space("XY", name);
    let (id, now) = (page.id, page.now());
    let spot = Spot {
        space,
        ..spot(page, MakeAs::Page, None)
    };
    page.store().create(id, &spot, "", now).unwrap()
}

#[test]
fn title_exists() {
    let mut page = draft("plan", doc(&["a"]));
    let there = titled(&page, "pages", "Plan")[0];
    create(&mut page, MakeAs::Page);
    page.send();
    let refused = |id| WikiState::Refused(Why::TitleTaken(id));
    assert_eq!(
        page.states(),
        [refused(Some(there)), WikiState::Waiting],
        "whatever its capitals"
    );
    assert_eq!(page.draft_words().unwrap(), ["a"]);
    assert!(page.it.asked(POST).is_empty());
    page.write_titled(Some("Better"), doc(&["a"]));
    create(&mut page, MakeAs::Page);
    page.send();
    assert_made(&mut page);
    assert_eq!(page.title(), "Better");

    // A blog post can have the same one.
    page.id = write_new(&mut page, "Better", doc(&["news"]));
    create(&mut page, MakeAs::BlogPost);
    page.send();
    assert_eq!(page.states(), []);
}

/// Kim is just before, or has a page with it that this person can't see.
#[test]
fn title_taken_meanwhile() {
    let mut page = draft("New", doc(&["a"]));
    let space = page.it.space;
    page.it.wiki.before(1, POST, move |wiki| {
        wiki.other_person().page(space, "new", doc(&["kim"]));
    });
    create(&mut page, MakeAs::Page);
    page.send();
    let there = titled(&page, "pages", "new")[0];
    let refused = |id| WikiState::Refused(Why::TitleTaken(id));
    assert_eq!(page.states()[0], refused(Some(there)));

    page.write_titled(Some("Secret"), doc(&["a"]));
    create(&mut page, MakeAs::Page);
    page.it.wiki.trouble(Trouble::Refuse(400, TITLE_EXISTS));
    page.send();
    assert_eq!(page.states()[0], refused(None));

    // It can be typed on, and be taken back.
    let id = page.id;
    let edit = page.store().edits().unwrap()[0].id;
    page.store().drop_edit(edit).unwrap().unwrap();
    assert_eq!(page.states(), []);
    let layers = page.store().layers(id).unwrap();
    assert_eq!((layers.len(), layers[0].kind), (1, LayerKind::Draft));
    assert_eq!(page.store().drafts().unwrap()[0].title, "Secret");
}

#[test]
fn title_of_an_old_page_exists() {
    let mut page = page(&["a"]);
    let other = page.it.wiki.page(page.it.space, "Other", doc(&["x"]));
    page.write_titled(Some("other"), doc(&["a", "b"]));
    page.publish();
    page.send();
    let taken = WikiState::Refused(Why::TitleTaken(Some(other)));
    assert_eq!(page.states(), std::slice::from_ref(&taken));
    page.write_titled(Some("Best"), doc(&["a", "b"]));
    page.publish();
    page.send();
    page.assert_done();
    let (id, now) = (page.id, page.now());
    page.store().rename(id, "Other", now).unwrap().unwrap();
    page.send();
    assert_eq!(page.states(), [taken]);
}

#[test]
fn needs_a_title_and_a_place() {
    let mut page = draft("  ", doc(&["a"]));
    let (id, now, spot) = (page.id, page.now(), spot(&page, MakeAs::Page, None));
    let made = page.store().create(id, &spot, "", now).unwrap();
    assert_eq!(made, Err(NotNow::NoTitle));
    let made = page.store().publish(id, "", now).unwrap();
    assert_eq!(made, Err(NotNow::NoPlace));
    assert_eq!(page.states(), []);
    let nothing = page.store().create(new_id(), &spot, "", now).unwrap();
    assert_eq!(nothing, Err(NotNow::Nothing));
}

/// Two pictures on a new page, and the power goes at each request, before and after Confluence
/// did it.
#[test]
fn power_cut_between_steps() {
    for make in [MakeAs::Page, MakeAs::LiveDoc, MakeAs::BlogPost] {
        let plural = plural(make);
        let put = format!("PUT /wiki/api/v2/{plural}/");
        for trouble in [Trouble::LoseBefore, Trouble::LoseAfter] {
            for step in 0..4 {
                let mut page = draft("New", doc(&[]));
                let marks = ["roof.png", "door.png"].map(|it| keep(&mut page, it));
                let text = blocks(&[p("a"), picture(&marks[0]), picture(&marks[1])]);
                page.write_doc(text);
                create(&mut page, make);
                assert_eq!(page.states().len(), 4);
                let (part, nth) = [(POST, 1), (UPLOAD, 1), (UPLOAD, 2), (&*put, 1)][step];
                // Only that request.
                let line = if part == UPLOAD {
                    "POST /wiki/rest"
                } else {
                    part
                };
                page.it.wiki.before(nth, line, move |wiki| {
                    wiki.trouble(trouble);
                });
                cut(&mut page);
                for _ in 0..4 {
                    page.wait(3);
                    cut(&mut page);
                }
                let name = format!("{make:?} {trouble:?} {step}");
                assert_eq!(titled(&page, plural, "New").len(), 1, "{name}");
                let all = [("door.png".to_string(), 1), ("roof.png".to_string(), 1)];
                assert_eq!(files(&mut page), all, "{name}");
                assert_eq!(pictures(&mut page), 2, "{name}");
                assert_made_as(&mut page, make);
            }
        }
    }
}

#[test]
fn two_pictures_on_an_old_page() {
    for trouble in [Trouble::LoseBefore, Trouble::LoseAfter] {
        for step in 0..3 {
            let mut page = page(&["a"]);
            let marks = ["roof.png", "door.png"].map(|it| keep(&mut page, it));
            page.write_doc(blocks(&[p("a"), picture(&marks[0]), picture(&marks[1])]));
            page.publish();
            let (line, nth) = [
                ("POST /wiki/rest", 1),
                ("POST /wiki/rest", 2),
                ("PUT /wiki/api/v2/pages/", 1),
            ][step];
            page.it.wiki.before(nth, line, move |wiki| {
                wiki.trouble(trouble);
            });
            cut(&mut page);
            for _ in 0..4 {
                page.wait(3);
                cut(&mut page);
            }
            assert_eq!(files(&mut page).len(), 2, "{trouble:?} {step}");
            assert_eq!((pictures(&mut page), page.versions()), (2, 2));
            page.assert_done();
            let id = page.id;
            assert_eq!(page.store().files(id).unwrap().len(), 2);
        }
    }
}

/// Confluence would put a file with other capitals in the place of the one that is there.
#[test]
fn same_name() {
    for trouble in [None, Some(Trouble::LoseAfter), Some(Trouble::LoseBefore)] {
        let mut page = page(&["a"]);
        page.kim.file(page.id, "Image.PNG", b"kim");
        let marks = ["image.png", "image.png"].map(|it| keep(&mut page, it));
        page.write_doc(blocks(&[p("a"), picture(&marks[0]), picture(&marks[1])]));
        page.publish();
        trouble.iter().for_each(|it| page.it.wiki.trouble(*it));
        page.finish();
        let names = ["Image.PNG", "image 2.png", "image 3.png"].map(|it| (it.to_string(), 1));
        assert_eq!(files(&mut page), names, "{trouble:?}");
        assert_eq!(pictures(&mut page), 2);
        page.assert_done();
    }
}

/// Kim takes the name between looking and sending, and the late first request does the same.
#[test]
fn name_taken_meanwhile() {
    let mut page = page(&["a"]);
    let id = page.id;
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[picture(&mark)]));
    page.publish();
    page.it.wiki.before(1, "POST /wiki/rest", move |wiki| {
        wiki.other_person().file(id, "roof.png", b"kim");
    });
    page.send();
    let names = ["roof 2.png", "roof.png"].map(|it| (it.to_string(), 1));
    assert_eq!(files(&mut page), names);
    page.assert_done();

    let mark = keep(&mut page, "door.png");
    page.write_doc(blocks(&[picture(&mark)]));
    page.publish();
    page.it.wiki.trouble(Trouble::LoseBefore);
    page.send();
    page.wait(3);
    page.it.wiki.before(1, "POST /wiki/rest", |wiki| {
        assert_eq!(wiki.arrive_late().0, 200);
    });
    page.finish();
    assert_eq!(files(&mut page).len(), 3);
    page.assert_done();
}

#[test]
fn child_of_a_new_page() {
    for with_file in [false, true] {
        let mut page = draft("Above", doc(&["a"]));
        let above = page.id;
        if with_file {
            let mark = keep(&mut page, "roof.png");
            page.write_doc(blocks(&[picture(&mark)]));
        }
        let below = write_new(&mut page, "Below", doc(&["b"]));
        let now = page.now();
        let place = spot(&page, MakeAs::Page, Some(above));
        page.store()
            .create(below, &place, "", now)
            .unwrap()
            .unwrap();
        page.send();
        let state = page.states().remove(0);
        assert_eq!(state, WikiState::Refused(Why::AboveIsNew));

        create(&mut page, MakeAs::Page);
        // The one above has trouble, so the one below waits.
        page.it.wiki.trouble(Trouble::Refuse(500, "oops"));
        page.send();
        assert!(titled(&page, "pages", "Below").is_empty());
        page.finish();
        let ids = [above, below].map(|it| page.store().real_id(it).unwrap());
        assert_eq!(page.states(), []);
        let row = page.store().content(below).unwrap().unwrap();
        assert_eq!(row.parent, Some(ids[0]));
        page.id = ids[1];
        assert_eq!(page.on_site()["parentId"], ids[0].to_string());
        let order: Vec<_> = page.it.wiki.requests();
        assert!(!order.iter().any(|it| it.contains(&above.to_string())));
    }
}

#[test]
fn place_is_gone() {
    let mut page = draft("New", doc(&["a"]));
    let old = titled(&page, "pages", "Plan")[0];
    let line = format!("DELETE /wiki/api/v2/pages/{old}");
    page.kim.send(&line, Value::Null);
    let (id, now) = (page.id, page.now());
    let place = spot(&page, MakeAs::Page, Some(old));
    page.store().create(id, &place, "", now).unwrap().unwrap();
    page.send();
    assert_eq!(page.states()[0], WikiState::Refused(Why::NoPlace));
    // Somewhere else, and not allowed there.
    create(&mut page, MakeAs::Page);
    page.it.wiki.trouble(Trouble::Refuse(403, "no"));
    page.send();
    assert_eq!(page.states()[0], WikiState::Refused(Why::NotHere));
    create(&mut page, MakeAs::Page);
    page.send();
    assert_made(&mut page);
}

/// A new page with a picture that Confluence doesn't take, so there is a draft of it.
fn half_made(make: MakeAs) -> Page {
    let mut page = draft("New", doc(&["a"]));
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[p("a"), picture(&mark)]));
    create(&mut page, make);
    page.it.wiki.before(1, "POST /wiki/rest", |wiki| {
        wiki.trouble(Trouble::Refuse(413, "too large"));
    });
    page.send();
    assert!(matches!(page.states()[0], WikiState::Refused(_)));
    let edit = page.store().edits().unwrap()[0].id;
    page.store().drop_edit(edit).unwrap().unwrap();
    page
}

/// Confluence has the draft, and only then this person chooses another place. The text is never
/// public at the old one.
#[test]
fn another_place_for_a_draft() {
    for taken_back in [false, true] {
        for trouble in [None, Some(Trouble::LoseBefore), Some(Trouble::LoseAfter)] {
            let mut page = half_made(MakeAs::Page);
            if taken_back {
                let edit = page.store().edits().unwrap()[0].id;
                page.store().drop_edit(edit).unwrap().unwrap();
            }
            let other = page.it.wiki.space("XY", "Other");
            let above = page.it.wiki.page(other, "Above", doc(&["x"]));
            let place = Spot {
                make: MakeAs::Page,
                space: other,
                parent: Some(above),
            };
            let (id, now) = (page.id, page.now());
            page.store().create(id, &place, "", now).unwrap().unwrap();
            // It goes there too when the text changes once more.
            page.put(&["a", "more"]);
            if let Some(trouble) = trouble {
                page.it
                    .wiki
                    .before(1, "/move/", move |wiki| wiki.trouble(trouble));
            }
            page.finish();
            let on_site = assert_made_as(&mut page, MakeAs::Page);
            assert_eq!(on_site["parentId"], above.to_string(), "{trouble:?}");
            assert_eq!(on_site["spaceId"], other.to_string());
            assert_eq!(on_site["version"]["number"], 1);
            assert_eq!(page.site(), ["a", "more"]);
        }
    }

    // Back to where it was, and then to a place that goes.
    let mut page = half_made(MakeAs::Page);
    let old = titled(&page, "pages", "Plan")[0];
    let (id, now) = (page.id, page.now());
    let place = spot(&page, MakeAs::Page, Some(old));
    page.store().create(id, &place, "", now).unwrap().unwrap();
    page.kim
        .send(&format!("DELETE /wiki/api/v2/pages/{old}"), Value::Null);
    page.send();
    assert_eq!(page.states(), [WikiState::Refused(Why::NoPlace)]);
    create(&mut page, MakeAs::Page);
    page.send();
    assert_made(&mut page);
}

/// Confluence can't do these, and it says so instead of publishing at the old place.
#[test]
fn no_other_place() {
    use MakeAs::*;
    for (was, make, is_other_space) in [
        (Page, LiveDoc, false),
        (Page, BlogPost, false),
        (BlogPost, BlogPost, true),
        (LiveDoc, LiveDoc, true),
    ] {
        let mut page = half_made(was);
        let mut place = spot(&page, make, None);
        if is_other_space {
            place.space = page.it.wiki.space("XY", "Other");
        }
        let (id, now) = (page.id, page.now());
        let made = page.store().create(id, &place, "", now).unwrap();
        assert_eq!(made, Err(NotNow::HasPlace), "{was:?} {make:?}");
        // The old one is still good.
        create(&mut page, was);
        page.finish();
        assert_made_as(&mut page, was);
    }
    // Below a page that isn't there.
    let mut page = half_made(Page);
    let above = write_new(&mut page, "Above", doc(&["b"]));
    let (id, now, place) = (page.id, page.now(), spot(&page, Page, Some(above)));
    let made = page.store().create(id, &place, "", now).unwrap();
    assert_eq!(made, Err(NotNow::AboveIsNew));
}

/// Someone corrects the place while Jirst looks whether the title is free.
#[test]
fn another_place_just_before_it_goes() {
    for with_picture in [false, true] {
        let mut page = draft("New", doc(&["a"]));
        if with_picture {
            let mark = keep(&mut page, "roof.png");
            page.write_doc(blocks(&[p("a"), picture(&mark)]));
        }
        create(&mut page, MakeAs::Page);
        let space = page.it.wiki.space("XY", "Other");
        let mut screen = page.it.again();
        let (id, now) = (page.id, page.now());
        page.it.wiki.before(1, "title=New", move |_| {
            let place = Spot {
                make: MakeAs::Page,
                space,
                parent: None,
            };
            screen.create(id, &place, "", now).unwrap().unwrap();
        });
        page.finish();
        let on_site = assert_made_as(&mut page, MakeAs::Page);
        assert_eq!(on_site["spaceId"], space.to_string(), "{with_picture}");
        assert_eq!(page.it.asked("POST /wiki/api/v2/pages").len(), 1);
    }
}

/// "Copy again" while the page above is a draft whose publish was refused.
#[test]
fn copy_again_and_a_child() {
    let mut page = half_made(MakeAs::Page);
    let above = page.id;
    page.it
        .wiki
        .trouble_at("PUT /wiki", Trouble::Refuse(413, "too large"));
    page.send();
    assert!(matches!(page.states()[0], WikiState::Refused(_)));
    let below = write_new(&mut page, "Below", doc(&["b"]));
    let (now, place) = (page.now(), spot(&page, MakeAs::Page, Some(above)));
    page.store()
        .create(below, &place, "", now)
        .unwrap()
        .unwrap();
    page.store().copy_again().unwrap();
    page.send();
    assert!(titled(&page, "pages", "Below").is_empty());
    // Nobody publishes the one above.
    let edit = page.store().edits().unwrap()[0].id;
    page.store().drop_edit(edit).unwrap().unwrap();
    page.send();
    assert_eq!(page.states()[0], WikiState::Refused(Why::AboveIsNew));
    // Nobody knows yet what the home page is.
    let (id, now, place) = (page.id, page.now(), spot(&page, MakeAs::Page, None));
    let made = page.store().create(id, &place, "", now).unwrap();
    assert_eq!(made, Err(NotNow::NoPlace));
    page.publish();
    page.finish();
    assert_eq!(page.states(), []);
    assert_eq!(titled(&page, "pages", "Below").len(), 1);
}

/// The one above is published in the browser, or here just when Jirst looks at it.
#[test]
fn child_of_a_draft_that_is_published_after_all() {
    for in_browser in [true, false] {
        let mut page = half_made(MakeAs::Page);
        let edit = page.store().edits().unwrap()[0].id;
        page.store().drop_edit(edit).unwrap().unwrap();
        let id = page.id;
        let above = page.store().real_id(id).unwrap();
        let below = write_new(&mut page, "Below", doc(&["b"]));
        let (now, place) = (page.now(), spot(&page, MakeAs::Page, Some(above)));
        page.store()
            .create(below, &place, "", now)
            .unwrap()
            .unwrap();
        let line = format!("/wiki/api/v2/pages/{above}");
        if in_browser {
            page.send();
            assert_eq!(page.states()[0], WikiState::Refused(Why::AboveIsNew));
            let text = json!({"representation": "atlas_doc_format",
                "value": doc(&["a"]).to_string()});
            let body = json!({"id": above.to_string(), "status": "current", "title": "New",
                "version": {"number": 1}, "body": text});
            assert_eq!(page.it.wiki.send(&format!("PUT {line}"), body).0, 200);
            page.it.only(Part::Changes);
        } else {
            let mut screen = page.it.again();
            page.it.wiki.before(1, &format!("GET {line}"), move |_| {
                screen.publish(above, "", now).unwrap().unwrap();
            });
        }
        page.finish();
        assert_eq!(page.states(), [], "{in_browser}");
        assert_eq!(titled(&page, "pages", "Below").len(), 1);
    }
}

/// Another place while the publish of a draft is at its first request, or with something between
/// that publish and the next one.
#[test]
fn another_place_for_a_publish() {
    for just_before in [true, false] {
        let mut page = half_made(MakeAs::Page);
        page.it.wiki.plan(crate::fake_wiki::Plan::Paid);
        let other = page.it.wiki.space("XY", "Other");
        let above = page.it.wiki.page(other, "Above", doc(&["x"]));
        let place = Spot {
            make: MakeAs::Page,
            space: other,
            parent: Some(above),
        };
        let (id, now) = (page.id, page.now());
        if just_before {
            let draft = page.store().real_id(id).unwrap();
            let mut screen = page.it.again();
            let line = format!("GET /wiki/api/v2/pages/{draft}");
            page.it.wiki.before(1, &line, move |_| {
                screen.create(id, &place, "", now).unwrap().unwrap();
            });
        } else {
            let first = page.store().create(id, &place, "", now).unwrap().unwrap();
            page.add("untold", "").unwrap();
            page.put(&["a", "more"]);
            page.store().drop_edit(first).unwrap().unwrap();
        }
        page.finish();
        let on_site = assert_made_as(&mut page, MakeAs::Page);
        assert_eq!(on_site["parentId"], above.to_string(), "{just_before}");
        assert_eq!(on_site["spaceId"], other.to_string());
    }
}

/// The answer to the first publish of a draft is lost, and the same place is fine.
#[test]
fn same_place_while_lost() {
    let mut page = half_made(MakeAs::Page);
    page.it
        .wiki
        .before(1, "PUT /wiki", |wiki| wiki.trouble(Trouble::LoseAfter));
    page.send();
    assert_eq!(page.states(), [WikiState::Sending]);
    let old = titled(&page, "pages", "Plan")[0];
    let (id, now, place) = (page.id, page.now(), spot(&page, MakeAs::Page, Some(old)));
    let made = page.store().create(id, &place, "", now).unwrap();
    assert_eq!(made, Err(NotNow::OnItsWay));
    page.write(&["a", "more"]);
    create(&mut page, MakeAs::Page);
    page.finish();
    assert_eq!(
        assert_made_as(&mut page, MakeAs::Page)["version"]["number"],
        2
    );
    assert_eq!(page.site(), ["a", "more"]);
}

/// Only the copy knows where the draft is, so its row stays when the space goes from the copy.
#[test]
fn draft_outlives_its_space() {
    let mut page = half_made(MakeAs::Page);
    let (id, space) = (page.id, page.it.space);
    page.store().remove_spaces(&[space]).unwrap();
    assert!(page.store().content(id).unwrap().is_some());
}

/// A comment for the first version only stays with a draft.
#[test]
fn first_comment() {
    for make in [MakeAs::Page, MakeAs::BlogPost] {
        let mut page = draft("New", doc(&["a"]));
        let (id, now, place) = (page.id, page.now(), spot(&page, make, None));
        page.store()
            .create(id, &place, "why", now)
            .unwrap()
            .unwrap();
        page.send();
        let on_site = assert_made_as(&mut page, make);
        assert_eq!(on_site["version"]["message"], "why");
        assert_eq!(page.site(), ["a"], "without the empty line of the draft");
    }
}

/// What has to be there before the text goes before it.
#[test]
fn restricted_before_its_text() {
    let mut page = draft("New", doc(&["secret"]));
    page.it.wiki.plan(crate::fake_wiki::Plan::Paid);
    page.add("untold", "").unwrap();
    create(&mut page, MakeAs::Page);
    page.send();
    let steps = page.it.wiki.requests().into_iter();
    let steps: Vec<_> = steps
        .filter(|it| !it.starts_with("GET"))
        .map(|it| it.split(['?', ' ']).nth(1).unwrap().to_string())
        .collect();
    assert!(steps[0].ends_with("/pages"), "{steps:?}");
    assert!(steps[1].ends_with("/restriction-state"), "{steps:?}");
    assert_eq!(steps.len(), 3);
    assert_made(&mut page);
}

/// Who may see it was chosen before the first publish. Without the plan for it, the text stays.
#[test]
fn chosen_people_before_its_text() {
    for make in [MakeAs::Page, MakeAs::LiveDoc, MakeAs::BlogPost] {
        for plan in [Plan::Paid, Plan::Free] {
            let mut page = draft("New", doc(&["secret"]));
            page.it.wiki.plan(plan);
            let _ = restrict(&mut page);
            create(&mut page, make);
            page.finish();
            if plan == Plan::Paid {
                assert_made_as(&mut page, make);
                let there = of(&page.it.wiki.client(), make.kind().0, page.id);
                assert_eq!(there.unwrap(), only_me(), "{make:?}");
                continue;
            }
            let refused = WikiState::Refused(Why::CantRestrict);
            assert_eq!(page.states(), [refused, WikiState::Waiting], "{make:?}");
            let was = page.id;
            let id = page.store().real_id(was).unwrap();
            // Confluence has no title for the draft yet, and here it has one.
            assert_eq!(page.store().content(id).unwrap().unwrap().title, "New");
            let space = page.it.space;
            let tree = page.store().tree(space).unwrap();
            let row = tree.rows.iter().find(|it| it.id == id);
            assert!(make == MakeAs::BlogPost || row.unwrap().title == "New");
            let there = page.it.wiki.text(id).to_string();
            assert!(!there.contains("secret"), "{make:?}: {there}");
        }
    }
}

#[test]
fn picture_that_was_cut() {
    let mut page = page(&["a"]);
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[p("a"), picture(&mark), picture(&mark)]));
    let first = page.publish();
    assert_eq!(page.states().len(), 2, "twice in the text is one file");
    page.put(&["a", "no picture"]);
    assert_eq!(page.states().len(), 1);
    // And back again.
    page.write_doc(blocks(&[p("a"), picture(&mark)]));
    let edit = page.publish();
    assert_eq!(page.states().len(), 2);
    assert!(first < edit);
    // Not published after all.
    page.store().drop_edit(edit).unwrap().unwrap();
    assert_eq!(page.states(), []);
    page.publish();
    page.send();
    assert_eq!((files(&mut page).len(), pictures(&mut page)), (1, 1));
    page.assert_done();
}

/// One picture that can't go doesn't hold up the text for ever.
#[test]
fn picture_that_is_refused() {
    let mut page = page(&["a"]);
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[p("a"), picture(&mark)]));
    page.publish();
    page.it.wiki.trouble(Trouble::Refuse(413, "too large"));
    page.send();
    assert!(matches!(
        page.states()[..],
        [WikiState::Refused(_), WikiState::Waiting]
    ));
    assert_eq!(page.puts(), 0);
    let edit = page.store().edits().unwrap()[0].id;
    page.store().drop_edit(edit).unwrap().unwrap();
    page.send();
    assert_eq!(page.site(), ["a", "roof.png"]);
    page.assert_done();
}

/// Neither goes out by half, and taking it back leaves a text that can go.
#[test]
fn unreadable_new_page_and_file() {
    for step in [CREATE, FILE] {
        let mut page = draft("New", blocks(&[p("a")]));
        let mark = keep(&mut page, "roof.png");
        page.write_doc(blocks(&[p("a"), picture(&mark)]));
        create(&mut page, MakeAs::Page);
        let sql = format!("UPDATE edit SET data = x'7b' WHERE step = '{step}'");
        let change = page.store().change().unwrap();
        change.execute_batch(&sql).unwrap();
        change.commit().unwrap();
        page.finish();
        let all = page.store().edits().unwrap();
        let bad = all.iter().find(|it| it.is_unreadable()).unwrap();
        assert_eq!(bad.step, step);
        assert_eq!(page.puts(), 0);
        page.store().drop_edit(bad.id).unwrap().unwrap();
        if step == CREATE {
            assert_eq!(page.states(), []);
            create(&mut page, MakeAs::Page);
        }
        page.finish();
        assert_made(&mut page);
        let last = ["", "roof.png"][usize::from(step == FILE)];
        assert_eq!(page.site().last().unwrap(), last, "{step}");
        assert_eq!(pictures(&mut page), usize::from(step == CREATE));
    }
}

/// The picture is copied to another page, where Confluence wouldn't show it.
#[test]
fn picture_from_another_page() {
    let mut page = page(&["a"]);
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[picture(&mark)]));
    page.publish();
    let first = page.id;
    page.id = write_new(&mut page, "New", blocks(&[picture(&mark)]));
    create(&mut page, MakeAs::Page);
    page.send();
    assert_eq!((files(&mut page).len(), pictures(&mut page)), (1, 1));
    assert_made(&mut page);
    page.id = first;
    assert_eq!((files(&mut page).len(), pictures(&mut page)), (1, 1));
    page.assert_done();
}

/// The editor stays open during the publish, and has the mark for longer than the copy.
#[test]
fn editor_still_has_the_mark() {
    let mut page = draft("New", doc(&[]));
    let was = page.id;
    let mark = keep(&mut page, "roof.png");
    let mine = |words: &str| Text {
        title: "New".into(),
        doc: blocks(&[p(words), picture(&mark)]),
        version: None,
    };
    let now = page.now();
    let on = page.draft();
    page.store().store_editor(was, on, mine("a"), now).unwrap();
    create(&mut page, MakeAs::Page);
    page.send();
    // It still writes to the old id, with the old text below it.
    let out = page
        .store()
        .store_editor(was, Some(mine("a")), mine("a, b"), now);
    assert_eq!(out.unwrap().conflict, None);
    page.publish();
    page.send();
    page.id = page.store().real_id(was).unwrap();
    assert_eq!((page.site()[0].as_str(), page.versions()), ("a, b", 2));
    assert_eq!((files(&mut page).len(), pictures(&mut page)), (1, 1));
    assert_eq!(page.states(), []);
    assert_eq!(page.store().layers(was).unwrap().len(), 1, "the editor");
}

#[test]
fn file_without_a_text() {
    let mut page = page(&["a"]);
    let (id, now) = (page.id, page.now());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("list.txt");
    std::fs::write(&path, "one").unwrap();
    let add = |page: &mut Page| {
        let from = FileBytes::Path(&path);
        page.store().add_file(id, " list.txt", from, now).unwrap()
    };
    add(&mut page);
    // There is a copy, so the original can go.
    std::fs::write(&path, "another").unwrap();
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.finish();
    assert_eq!(files(&mut page), [("list.txt".to_string(), 1)]);
    let there = page.store().files(id).unwrap();
    assert_eq!((there.len(), there[0].kind.as_str()), (1, "text/plain"));
    assert_eq!((page.states(), page.versions()), (vec![], 1));
    let dropped = add(&mut page);
    page.store().drop_edit(dropped).unwrap().unwrap();
    page.send();
    assert_eq!(files(&mut page).len(), 1);
}

/// One that is too large to copy is read when it goes.
#[test]
fn file_on_the_disk() {
    use crate::edits::FileFrom;
    let mut page = page(&["a"]);
    let (id, now) = (page.id, page.now());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("film.mp4");
    for is_changed in [false, true] {
        std::fs::write(&path, "one").unwrap();
        let (size, from) = FileFrom::on_disk(&path).unwrap();
        let store = page.store();
        store
            .put_new_file("m", ("film.mp4", size), Err(&from), now)
            .unwrap();
        store
            .add_edit(id, ("file", "m"), json!({"name": "film.mp4"}), now)
            .unwrap();
        if is_changed {
            std::fs::write(&path, "longer").unwrap();
        }
        page.send();
        assert_eq!(files(&mut page), [("film.mp4".to_string(), 1)]);
        match is_changed {
            false => assert_eq!(page.states(), []),
            true => assert_eq!(page.states(), [WikiState::Refused(Why::FileChanged)]),
        }
    }
}

#[test]
fn file_of_a_page_in_the_trash() {
    let mut page = page(&["a"]);
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[p("a"), picture(&mark)]));
    page.publish();
    let line = format!("DELETE /wiki/api/v2/pages/{}", page.id);
    page.kim.send(&line, Value::Null);
    page.send();
    assert_eq!(page.states()[0], WikiState::Refused(Why::Trashed));
    let edit = page.store().edits().unwrap()[0].id;
    page.store().restore_and_publish(edit).unwrap();
    page.send();
    assert_eq!((files(&mut page).len(), pictures(&mut page)), (1, 1));
    page.assert_done();
}

/// "Restore and publish" is about once.
#[test]
fn file_and_in_the_trash_again() {
    let mut page = page(&["a"]);
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[p("a"), picture(&mark)]));
    page.publish();
    let line = format!("DELETE /wiki/api/v2/pages/{}", page.id);
    page.kim.send(&line, Value::Null);
    page.send();
    let edit = page.store().edits().unwrap()[0].id;
    page.store().restore_and_publish(edit).unwrap();
    page.it.wiki.before(1, "POST /wiki/rest", |wiki| {
        wiki.trouble(Trouble::Refuse(500, "oops"))
    });
    page.send();
    assert_eq!(page.on_site()["status"], "current");
    page.kim.send(&line, Value::Null);
    page.finish();
    assert_eq!(page.states()[0], WikiState::Refused(Why::Trashed));
    assert_eq!(page.on_site()["status"], "trashed");
}

/// Written on the page of the list, while Jirst still thinks that it has to be made.
#[test]
fn real_page_has_a_draft_already() {
    let mut page = draft("New", doc(&["a"]));
    let was = page.id;
    create(&mut page, MakeAs::Page);
    page.it.wiki.trouble(Trouble::LoseAfter);
    page.send();
    page.id = titled(&page, "pages", "New")[0];
    page.it.look_open(page.id);
    page.write(&["a", "typed there"]);
    page.wait(3);
    page.send();
    assert_eq!(page.store().real_id(was).unwrap(), page.id);
    assert_eq!(page.states(), []);
    assert_eq!(page.draft_words().unwrap(), ["a", "typed there"]);
}

#[test]
fn files_that_nobody_needs() {
    let mut page = page(&["a"]);
    let marks = ["in a text", "in an editor", "nowhere"].map(|it| keep(&mut page, it));
    let (id, now) = (page.id, page.now());
    page.write_doc(blocks(&[picture(&marks[0])]));
    page.store()
        .change_layers(id, |all, site| {
            let on = all.last().unwrap().text.clone();
            let text = Text {
                doc: blocks(&[picture(&marks[0]), picture(&marks[1])]),
                ..on.clone()
            };
            let place = editor(id, Some(on), text, now);
            store(all, site, place);
        })
        .unwrap();
    let left = |page: &mut Page, days: i64| {
        let at = now + chrono::TimeDelta::days(days);
        page.store().forget_new_files(at).unwrap();
        let all = marks.iter();
        all.filter(|it| page.store().new_file(it).unwrap().is_some())
            .count()
    };
    assert_eq!(left(&mut page, 0), 3, "an editor can have it");
    assert_eq!(left(&mut page, 2), 2);
}

/// Confluence gives a picture its own size, and that is no change of anyone. In a live doc it would
/// put the picture there twice.
#[test]
fn picture_without_a_size() {
    use base64::{Engine, prelude::BASE64_STANDARD};
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let dot = BASE64_STANDARD.decode(dot).unwrap();
    for make in [MakeAs::Page, MakeAs::LiveDoc] {
        let mut page = draft("New", doc(&[]));
        let now = page.now();
        let from = FileBytes::Here(&dot);
        let mark = page.store().keep_file("dot.png", from, now).unwrap();
        let mut picture = picture(&mark);
        let attrs = picture["content"][0]["attrs"].as_object_mut().unwrap();
        attrs.retain(|name, _| !["width", "height"].contains(&&**name));
        page.write_doc(blocks(&[p("a"), picture]));
        create(&mut page, make);
        page.send();
        let id = page.id;
        assert_eq!(page.store().remarks(id).unwrap(), []);
        assert_eq!(pictures(&mut page), 1);
        assert_made(&mut page);
        let text = page.it.wiki.text(page.id);
        assert_eq!(text["content"][1]["content"][0]["attrs"]["height"], 1);
    }
}

fn only_me() -> Restrictions {
    Restrictions {
        access: Access::Nothing,
        all: vec![Allowed {
            who: Principal::Person(ACCOUNT_ID.into()),
            may_edit: true,
        }],
    }
}

fn restrict(page: &mut Page) -> Undo {
    let (id, now) = (page.id, page.now());
    let both = (&Restrictions::default(), &only_me());
    let done = page.store().restrict(id, both, ACCOUNT_ID, false, now);
    done.unwrap().unwrap()
}

/// What someone chose before Confluence had the page.
#[test]
fn around_a_new_page() {
    let mut page = draft("New", doc(&["secret"]));
    page.it.wiki.plan(Plan::Paid);
    let was = page.id;
    let closed = restrict(&mut page);
    create(&mut page, MakeAs::Page);
    let now = page.now();
    let labelled = page.store().set_labels(was, &["x"], &[], now);
    let labelled = labelled.unwrap().unwrap();
    let status = PageStatus {
        name: "Busy".into(),
        colour: "#ff7452".into(),
    };
    let set = page.store().set_status(was, Some(&status), now);
    let _ = set.unwrap().unwrap();
    let shown = page.store().content(was).unwrap().unwrap().extras.unwrap();
    assert_eq!(
        (&shown.labels[..], &shown.status),
        (&["x".into()][..], &Some(status))
    );
    // The text goes after the restriction.
    page.it.wiki.after(1, POST, move |wiki| {
        let all = wiki.send("GET /wiki/api/v2/pages?limit=250&title=New", Value::Null);
        assert_eq!(all.1["results"], json!([]), "only a draft");
    });
    page.finish();
    assert_made(&mut page);
    let id = page.id;
    let there = |page: &Page| of(&page.it.wiki.client(), Kind::Page, id).unwrap();
    assert_eq!(there(&page), only_me());
    let extras = page.store().content(id).unwrap().unwrap().extras.unwrap();
    assert_eq!(extras.labels, ["x"]);
    assert_eq!(extras.status.unwrap().name, "Busy");

    // An undo from before that still knows which page it is.
    for undo in [labelled, closed] {
        let _ = page.store().undo(&undo, now).unwrap().unwrap();
    }
    page.finish();
    assert_eq!(page.states(), []);
    let extras = page.store().content(id).unwrap().unwrap().extras.unwrap();
    assert_eq!(extras.labels, [""; 0]);
    assert_eq!(there(&page).access, Access::Everyone);
}

/// Taking back the restriction of a page that isn't made makes it only a draft again.
#[test]
fn undo_before_it_is_made() {
    let mut page = draft("New", doc(&["secret"]));
    let undo = restrict(&mut page);
    create(&mut page, MakeAs::Page);
    let (was, now) = (page.id, page.now());
    let _ = page.store().undo(&undo, now).unwrap().unwrap();
    page.finish();
    assert!(titled(&page, "pages", "New").is_empty());
    assert_eq!(page.store().real_id(was).unwrap(), was);
    assert_eq!(page.draft_words().unwrap(), ["secret"]);
    // Publishing it anyway is for everyone.
    create(&mut page, MakeAs::Page);
    page.finish();
    assert_made(&mut page);
}

/// Files are as secret as the words.
#[test]
fn files_behind_a_restriction() {
    let mut page = page(&["a"]);
    let undo = restrict(&mut page);
    let (id, now) = (page.id, page.now());
    let mark = keep(&mut page, "roof.png");
    page.write_doc(blocks(&[p("a"), picture(&mark)]));
    page.publish();
    let bytes = FileBytes::Here(b"x");
    page.store().add_file(id, "list.txt", bytes, now).unwrap();
    page.send();
    assert_eq!(page.states()[0], WikiState::Refused(Why::CantRestrict));
    let _ = page.store().undo(&undo, now).unwrap().unwrap();
    page.finish();
    assert_eq!(files(&mut page), []);
    assert_eq!(page.states(), [WikiState::Refused(Why::NotRestricted)]);
    assert_eq!(page.site(), ["a"]);
    // The person wants that file there anyway.
    let edit = page.store().edits().unwrap()[0].id;
    page.store().retry(edit).unwrap();
    page.finish();
    assert_eq!(files(&mut page), [("list.txt".into(), 1)]);
    assert_eq!(page.states(), []);
}
