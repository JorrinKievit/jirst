use std::time::{Duration, Instant};

use super::*;
use crate::{
    edits::FileFrom,
    fake_wiki::{Trouble, doc},
    wiki::{
        WikiEvent,
        edits::{
            FileBytes, LARGEST,
            tests::{Page, page},
        },
        sync::Part,
    },
};

/// A page with a file of someone else, that the copy has too.
fn with_file(name: &str) -> (Page, String) {
    let mut page = page(&["a"]);
    let id = page.kim.file(page.id, name, b"one");
    page.it.only(Part::Files);
    page.it.wiki.forget_requests();
    (page, id)
}

fn add(page: &mut Page, name: &str, bytes: &[u8]) -> i64 {
    let (id, now) = (page.id, page.now());
    let bytes = FileBytes::Here(bytes);
    page.store().add_file(id, name, bytes, now).unwrap()
}

fn row(page: &mut Page, id: &str) -> FileRow {
    let of = FilesOf::Page(page.id);
    let all = page.store().file_rows(of).unwrap();
    all.into_iter().find(|it| it.file.id == id).unwrap()
}

fn names(page: &mut Page) -> Vec<String> {
    let of = FilesOf::Page(page.id);
    let all = page.store().file_rows(of).unwrap();
    let mut all: Vec<_> = all.into_iter().map(|it| it.file.name).collect();
    all.sort();
    all
}

/// Name, version and comment on the site.
fn on_site(page: &Page, id: u64) -> Vec<(String, u64, String)> {
    let line = format!("GET /wiki/api/v2/pages/{id}/attachments?limit=250");
    let all = page.it.wiki.send(&line, Value::Null).1["results"].take();
    let text = |it: &Value| it.as_str().unwrap().to_string();
    let all = all.as_array().unwrap().iter().map(|it| {
        let number = it["version"]["number"].as_u64().unwrap();
        (text(&it["title"]), number, text(&it["comment"]))
    });
    let mut all: Vec<_> = all.collect();
    all.sort();
    all
}

fn change(page: &mut Page, id: &str, new: FileChange) -> Result<Option<i64>, NotNow> {
    let now = page.now();
    page.store().change_file(id, new, now).unwrap()
}

fn name(to: &str) -> FileChange {
    FileChange {
        name: Some(to.into()),
        ..FileChange::default()
    }
}

fn comment(to: &str) -> FileChange {
    FileChange {
        comment: Some(to.into()),
        ..FileChange::default()
    }
}

fn other_page(page: &mut Page) -> u64 {
    let other = page.it.wiki.page(page.it.space, "Other", doc(&["b"]));
    page.it.only(Part::Changes);
    other
}

#[test]
fn same_name() {
    let (mut page, id) = with_file("Plan.pdf");
    let file = row(&mut page, &id).file;
    // As a file of its own, also when only the capitals differ.
    add(&mut page, "plan.pdf", b"two");
    page.send();
    // As a new version, under the name that it has.
    let now = page.now();
    let bytes = FileBytes::Here(b"three");
    let edit = page.store().add_version(&file, bytes, now).unwrap();
    assert_eq!(row(&mut page, &id).edits[0].id, edit);
    page.send();
    let there = [
        ("Plan.pdf".into(), 2, "".into()),
        ("plan 2.pdf".into(), 1, "".into()),
    ];
    let own = page.id;
    assert_eq!(
        (on_site(&page, own), page.states()),
        (there.to_vec(), vec![])
    );
    let now = row(&mut page, &id);
    assert_eq!((now.file.version.number, now.file.about.size), (2, Some(5)));
}

/// The answer gets lost at each request, and Jirst stops after it.
#[test]
fn restart_while_sending() {
    for is_version in [false, true] {
        for trouble in [Trouble::LoseBefore, Trouble::LoseAfter] {
            let (mut page, id) = with_file("plan.pdf");
            let file = row(&mut page, &id).file;
            if is_version {
                let now = page.now();
                page.store()
                    .add_version(&file, FileBytes::Here(b"two"), now)
                    .unwrap();
            } else {
                add(&mut page, "roof.png", b"two");
            }
            let part = format!("POST /wiki/rest/api/content/{}/child", page.id);
            page.it.wiki.trouble_at(&part, trouble);
            let _ = page.it.syncer.send_edits();
            page.it.restart();
            page.finish();
            let numbers: u64 = on_site(&page, page.id).iter().map(|it| it.1).sum();
            assert_eq!((numbers, page.states()), (2, vec![]), "{is_version}");
        }
    }
}

/// Sync goes on while a file is on its way, and hears when it is there.
#[test]
fn in_the_background() {
    let (mut page, id) = with_file("plan.pdf");
    let _wake = page.it.in_background();
    let edits = [
        add(&mut page, "one.txt", &[1; 300_000]),
        add(&mut page, "two.txt", b"2"),
    ];
    // Confluence doesn't answer until the test says so.
    let (answers, waits) = std::sync::mpsc::channel::<()>();
    let part = format!("POST /wiki/rest/api/content/{}/child", page.id);
    page.it.wiki.before(1, &part, move |_| {
        let _ = waits.recv();
    });
    page.it.events();
    let start = Instant::now();
    page.send();
    assert_eq!(page.states(), [WikiState::Sending, WikiState::Waiting]);
    assert_eq!(
        page.store().drop_edit(edits[0]).unwrap(),
        Err(NotNow::OnItsWay)
    );
    // The next file waits for this one, and what isn't a file goes on.
    assert_eq!(page.it.syncer.edits_due(), None);
    page.add("label", "one");
    page.send();
    assert_eq!(page.states(), [WikiState::Sending, WikiState::Waiting]);
    drop(answers);
    while !page.states().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
        page.send();
    }
    let events = page.it.events();
    let is_told = |edit: i64| {
        let all = events.iter();
        let mut told = all.filter_map(|it| match it {
            WikiEvent::Uploading { edit: of, percent } if *of == edit => Some(*percent),
            _ => None,
        });
        told.any(|it| (1..100).contains(&it))
    };
    assert!(is_told(edits[0]));
    assert_eq!(names(&mut page), ["one.txt", "plan.pdf", "two.txt"]);
    let _ = id;
}

#[test]
fn hundred_files() {
    let (mut page, _) = with_file("plan.pdf");
    for n in 0..100 {
        add(&mut page, &format!("{}.txt", n / 2), b"x");
    }
    page.it.restart();
    page.send();
    let there = on_site(&page, page.id);
    assert_eq!((there.len(), page.states()), (101, vec![]));
    assert!(there.iter().all(|it| it.1 == 1));
    assert_eq!(names(&mut page).len(), 101);
}

#[test]
fn file_changed_on_disk() {
    let (mut page, id) = with_file("film.mp4");
    let file = row(&mut page, &id).file;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("film.mp4");
    for is_gone in [false, true] {
        std::fs::write(&path, "one").unwrap();
        let (size, from) = FileFrom::on_disk(&path).unwrap();
        let now = page.now();
        // Too large to be kept, as far as the copy knows.
        let edit = page
            .store()
            .add_version(&file, FileBytes::Here(b""), now)
            .unwrap();
        let mark = page.store().edit(edit).unwrap().unwrap().about;
        crate::wiki::store::drop_file(&page.store().db, &mark).unwrap();
        page.store()
            .put_new_file(&mark, ("film.mp4", size), Err(&from), now)
            .unwrap();
        match is_gone {
            true => std::fs::remove_file(&path).unwrap(),
            false => std::fs::write(&path, "longer").unwrap(),
        }
        page.send();
        assert_eq!(page.states(), [WikiState::Refused(Why::FileChanged)]);
        assert_eq!(on_site(&page, page.id)[0].1, 1);
        page.store().drop_edit(edit).unwrap().unwrap();
    }
}

#[test]
fn too_large() {
    for (size, trouble, is_refused) in [
        (
            LARGEST + 1,
            Trouble::Refuse(500, "INTERNAL_SERVER_ERROR"),
            true,
        ),
        (1, Trouble::Refuse(413, "too large"), true),
        // It says nothing about this one.
        (
            LARGEST,
            Trouble::Refuse(500, "INTERNAL_SERVER_ERROR"),
            false,
        ),
    ] {
        let (mut page, _) = with_file("plan.pdf");
        let edit = add(&mut page, "film.mp4", b"x");
        let mark = page.store().edit(edit).unwrap().unwrap().about;
        let sql = "UPDATE new_file SET size = ?2 WHERE mark = ?1";
        let row = rusqlite::params![mark, size as i64];
        page.store().db.execute(sql, row).unwrap();
        let part = format!("POST /wiki/rest/api/content/{}/child", page.id);
        page.it.wiki.trouble_at(&part, trouble);
        page.send();
        let stands = page.states();
        assert_eq!(
            stands.contains(&WikiState::Refused(Why::TooLarge)),
            is_refused,
            "{stands:?}"
        );
        // Nothing else has to wait for it.
        page.put(&["a", "b"]);
        page.send();
        assert_eq!(page.site(), ["a", "b"]);
    }
}

#[test]
fn name_with_strange_letters() {
    let (mut page, id) = with_file("plan.pdf");
    let strange = "\"Ünï\\cødé\" 🏠 %20 + & #1; a/b.pdf";
    change(&mut page, &id, name(strange)).unwrap();
    page.send();
    let mut file = row(&mut page, &id).file;
    assert_eq!((file.name.as_str(), page.states()), (strange, vec![]));
    // A version can't have that name on its way, and has it after that.
    let now = page.now();
    page.store()
        .add_version(&file, FileBytes::Here(b"two"), now)
        .unwrap();
    page.finish();
    assert_eq!(on_site(&page, page.id), [(strange.into(), 2, "".into())]);
    file = row(&mut page, &id).file;
    assert_eq!((file.name.as_str(), page.states()), (strange, vec![]));
    // The name of a new one has none of what no computer takes.
    add(&mut page, strange, b"x");
    page.send();
    let there = on_site(&page, page.id);
    assert_eq!(there.len(), 2);
    assert!(
        there.iter().any(|it| it.0.contains("_Ünï_cødé_ 🏠")),
        "{there:?}"
    );
}

/// Name, comment, labels and page, at once on the screen and in one go to the site.
#[test]
fn change_of_a_file() {
    let (mut page, id) = with_file("plan.pdf");
    let other = other_page(&mut page);
    let _ = change(&mut page, &id, name("roof.pdf")).unwrap().unwrap();
    let _ = change(&mut page, &id, comment("The new roof"))
        .unwrap()
        .unwrap();
    let now = page.now();
    page.store()
        .label_file(&id, &["Two words", "gone"], &[], now)
        .unwrap()
        .unwrap();
    page.store()
        .label_file(&id, &[], &["gone"], now)
        .unwrap()
        .unwrap();
    let is = row(&mut page, &id);
    let what = (is.file.name, is.file.about.comment, is.labels);
    assert_eq!(
        what,
        (
            "roof.pdf".into(),
            "The new roof".into(),
            vec!["two-words".into()]
        )
    );
    page.send();
    assert_eq!(page.states(), []);
    assert_eq!(page.it.asked("PUT /wiki/rest").len(), 1);
    let own = page.id;
    assert_eq!(
        on_site(&page, own),
        [("roof.pdf".into(), 1, "The new roof".into())]
    );
    assert_eq!(row(&mut page, &id).labels, ["two-words"]);

    let to = FileChange {
        page: Some(other),
        ..FileChange::default()
    };
    change(&mut page, &id, to).unwrap().unwrap();
    assert_eq!(names(&mut page), [""; 0]);
    page.id = other;
    assert_eq!(names(&mut page), ["roof.pdf"]);
    page.send();
    let is = row(&mut page, &id);
    assert_eq!((is.labels.len(), is.edits.len()), (1, 0));
    assert_eq!(
        (on_site(&page, other).len(), on_site(&page, own).len()),
        (1, 0)
    );
    // Back to what it was is nothing to send.
    assert_eq!(
        change(&mut page, &id, name("other.pdf")).map(|it| it.is_some()),
        Ok(true)
    );
    assert_eq!(change(&mut page, &id, name(" roof.pdf ")), Ok(None));
    assert_eq!(page.states(), []);
}

/// Confluence would take them, and then a text can't tell the two apart.
#[test]
fn name_that_is_taken() {
    let (mut page, id) = with_file("plan.pdf");
    let other = other_page(&mut page);
    let own = page.id;
    page.kim.file(own, "roof.pdf", b"x");
    page.it.only(Part::Files);
    assert_eq!(
        change(&mut page, &id, name("Roof.pdf")),
        Err(NotNow::FileTaken)
    );
    assert_eq!(change(&mut page, &id, name("  ")), Err(NotNow::NoFileName));
    let long = "x".repeat(256);
    assert_eq!(
        change(&mut page, &id, name(&long)),
        Err(NotNow::LongFileName)
    );
    // Only other capitals is no other file.
    change(&mut page, &id, name("PLAN.pdf")).unwrap().unwrap();
    page.send();
    // Someone else was first, here and where it goes.
    for to in [
        name("wall.pdf"),
        FileChange {
            page: Some(other),
            ..FileChange::default()
        },
    ] {
        let (at, taken) = match to.page {
            Some(page) => (page, "plan.pdf"),
            None => (own, "wall.pdf"),
        };
        let edit = change(&mut page, &id, to).unwrap().unwrap();
        page.kim.file(at, taken, b"x");
        page.send();
        assert_eq!(page.states(), [WikiState::Refused(Why::FileTaken)]);
        // What was refused doesn't show.
        assert_eq!(row(&mut page, &id).file.name, "PLAN.pdf");
        page.store().drop_edit(edit).unwrap().unwrap();
    }
}

#[test]
fn deleted_but_used() {
    let (mut page, id) = with_file("plan.pdf");
    let file = row(&mut page, &id).file;
    assert!(!page.store().is_file_used(&file).unwrap());
    let picture = |attrs: Value| {
        json!({"type": "doc", "version": 1, "content": [
            {"type": "mediaSingle", "content": [{"type": "media", "attrs": attrs}]}]})
    };
    let named = |text: &str| {
        json!({"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
    };
    // Words about it are no use of it, and a draft of this person is.
    page.write_doc(named("plan.pdf"));
    assert!(!page.store().is_file_used(&file).unwrap());
    page.write_doc(picture(
        json!({"type": "file", "id": file.media, "collection": ""}),
    ));
    assert!(page.store().is_file_used(&file).unwrap());
    // After a new version it has the old id, and still the name.
    page.write_doc(picture(
        json!({"type": "file", "id": "old", "__fileName": "plan.pdf"}),
    ));
    assert!(page.store().is_file_used(&file).unwrap());

    change(&mut page, &id, comment("x")).unwrap();
    let now = page.now();
    page.store().delete_file(&id, now).unwrap();
    assert_eq!((names(&mut page).len(), page.states().len()), (0, 1));
    let own = page.id;
    page.it.wiki.trouble_at("DELETE", Trouble::LoseAfter);
    page.finish();
    assert_eq!((on_site(&page, own).len(), page.states()), (0, vec![]));
    assert_eq!(page.store().files(own).unwrap().len(), 0);
}

/// Each change of a file that someone else deleted in the meantime.
#[test]
fn file_that_is_gone() {
    for step in STEPS {
        let (mut page, id) = with_file("plan.pdf");
        let file = row(&mut page, &id).file;
        let now = page.now();
        let store = page.store();
        match step {
            PAGE_FILE => drop(
                store
                    .add_version(&file, FileBytes::Here(b"two"), now)
                    .unwrap(),
            ),
            CHANGE_FILE => drop(store.change_file(&id, name("roof.pdf"), now).unwrap()),
            DELETE_FILE => drop(store.delete_file(&id, now).unwrap()),
            _ => drop(store.label_file(&id, &["one"], &[], now).unwrap()),
        }
        let line = format!("DELETE /wiki/api/v2/attachments/{id}");
        page.kim.send(&line, Value::Null);
        page.send();
        if step == DELETE_FILE {
            assert_eq!(page.states(), []);
            continue;
        }
        assert_eq!(page.states(), [WikiState::Refused(Why::FileGone)], "{step}");
        let edit = page.store().edits().unwrap()[0].id;
        // Also once the copy doesn't have it any more.
        page.store()
            .remove_files(std::slice::from_ref(&id))
            .unwrap();
        let row = row(&mut page, &id);
        assert!(row.is_new() && row.is_gone, "{step}");
        assert_eq!((&*row.file.name, row.edits.len()), ("plan.pdf", 1));
        page.store().retry(edit).unwrap();
        page.send();
        if step == PAGE_FILE {
            // It is a file of its own now.
            assert_eq!(on_site(&page, page.id), [("plan.pdf".into(), 1, "".into())]);
            assert_eq!(page.states(), []);
        }
    }
}

/// Sync finds out that it is gone before its change goes out.
#[test]
fn gone_before_it_goes_out() {
    let (mut page, id) = with_file("plan.pdf");
    let file = row(&mut page, &id).file;
    let now = page.now();
    let bytes = FileBytes::Here(b"two");
    page.store().add_version(&file, bytes, now).unwrap();
    change(&mut page, &id, comment("x")).unwrap();
    page.kim.send(
        &format!("DELETE /wiki/api/v2/attachments/{id}"),
        Value::Null,
    );
    for _ in 0..10 {
        page.it.only(Part::Files);
        page.wait(60);
    }
    assert_eq!(page.store().files(file.page).unwrap(), []);
    // Nothing about it can change now.
    assert_eq!(change(&mut page, &id, comment("y")), Err(NotNow::NoFile));
    let own = row(&mut page, &id);
    assert_eq!((own.is_gone, own.edits.len()), (true, 2));
    page.send();
    let gone = || WikiState::Refused(Why::FileGone);
    assert_eq!(page.states(), [gone(), gone()]);
    // Its name is free again.
    add(&mut page, "roof.pdf", b"roof");
    page.send();
    page.it.only(Part::Files);
    let roof = page.store().files(file.page).unwrap().remove(0).id;
    change(&mut page, &roof, name("plan.pdf")).unwrap();
}

/// What was refused only goes out when someone says so.
#[test]
fn refused_change_stays() {
    let (mut page, id) = with_file("plan.pdf");
    page.kim.file(page.id, "roof.pdf", b"roof");
    let first = change(&mut page, &id, name("roof.pdf")).unwrap().unwrap();
    page.send();
    let taken = || WikiState::Refused(Why::FileTaken);
    assert_eq!(page.states(), [taken()]);
    // Another field, with a name that nobody typed again.
    change(&mut page, &id, comment("Signed")).unwrap();
    assert_eq!(page.states(), [taken(), WikiState::Waiting]);
    page.send();
    assert_eq!(page.states(), [taken()]);
    let own = page.id;
    assert_eq!(
        on_site(&page, own)[0],
        ("plan.pdf".into(), 1, "Signed".into())
    );
    // Another name takes the place of the refused one.
    let second = change(&mut page, &id, name("new.pdf")).unwrap().unwrap();
    assert!(second != first);
    assert_eq!(page.states(), [WikiState::Waiting]);
    page.send();
    assert_eq!(
        (on_site(&page, own)[0].0.as_str(), page.states()),
        ("new.pdf", vec![])
    );
}

/// A comment was meant for fewer people, and they took that restriction back.
#[test]
fn held_change_stays() {
    let (mut page, id) = with_file("plan.pdf");
    let edit = change(&mut page, &id, comment("Secret")).unwrap().unwrap();
    let held = WikiState::Refused(Why::NotRestricted);
    page.store().stop_edit(edit, &held).unwrap();
    change(&mut page, &id, name("new.pdf")).unwrap();
    page.send();
    let own = page.id;
    assert_eq!(on_site(&page, own), [("new.pdf".into(), 1, "".into())]);
    assert_eq!(page.states(), [held]);
}

/// The page that a file would move to goes for good, and the file stays where it is.
#[test]
fn moves_to_a_page_that_goes() {
    let (mut page, id) = with_file("plan.pdf");
    let other = other_page(&mut page);
    let to = FileChange {
        page: Some(other),
        ..name("roof.pdf")
    };
    change(&mut page, &id, to).unwrap();
    page.kim
        .send(&format!("DELETE /wiki/api/v2/pages/{other}"), Value::Null);
    page.send();
    let refused = WikiState::Refused(Why::Trashed);
    assert_eq!(page.states(), std::slice::from_ref(&refused));
    let now = page.now();
    page.store().delete_for_good(&[other], now).unwrap();
    page.finish();
    assert!(page.store().content(other).unwrap().is_none());
    assert_eq!(page.states(), [refused]);
    assert_eq!(row(&mut page, &id).file.name, "plan.pdf");
}

/// Nothing goes to a page while a change of who sees it stopped, and its row says so.
#[test]
fn held_by_its_page() {
    let (mut page, _) = with_file("plan.pdf");
    let edit = page.add("restrict", "").unwrap();
    add(&mut page, "roof.pdf", b"roof");
    let is_held = |page: &mut Page| {
        let of = FilesOf::Page(page.id);
        let all = page.store().file_rows(of).unwrap();
        all.iter().map(|it| it.is_held).collect::<Vec<_>>()
    };
    assert_eq!(is_held(&mut page), [false, false]);
    let refused = WikiState::Refused(Why::NotAllowed);
    page.store().stop_edit(edit, &refused).unwrap();
    assert_eq!(is_held(&mut page), [false, true]);
    page.send();
    assert_eq!(page.states(), [refused, WikiState::Waiting]);
}

/// A name that was refused isn't one that someone just chose.
#[test]
fn strange_name_after_a_refused_one() {
    let (mut page, id) = with_file("plan.pdf");
    let strange = "\"plan\".pdf";
    change(&mut page, &id, name(strange)).unwrap();
    page.send();
    page.kim.file(page.id, "roof.pdf", b"roof");
    change(&mut page, &id, name("roof.pdf")).unwrap();
    page.send();
    let refused = || WikiState::Refused(Why::FileTaken);
    assert_eq!(page.states(), [refused()]);
    let file = row(&mut page, &id).file;
    let now = page.now();
    let bytes = FileBytes::Here(b"two");
    page.store().add_version(&file, bytes, now).unwrap();
    page.finish();
    let own = page.id;
    let there = [
        (strange.into(), 2, "".into()),
        ("roof.pdf".into(), 1, "".into()),
    ];
    assert_eq!(
        (on_site(&page, own), page.states()),
        (there.to_vec(), vec![refused()])
    );
}

/// The first name is on its way when someone chooses a second one, and is refused after that.
#[test]
fn other_name_while_sending() {
    let (mut page, id) = with_file("plan.pdf");
    let new = FileChange {
        name: Some("b.pdf".into()),
        ..comment("Signed")
    };
    let first = change(&mut page, &id, new).unwrap().unwrap();
    page.store().stop_edit(first, &WikiState::Sending).unwrap();
    change(&mut page, &id, name("c.pdf")).unwrap();
    let edit = page.store().edit(first).unwrap().unwrap();
    let refused = WikiState::Refused(Why::FileTaken);
    let next = Ok(Next::Stop(refused.clone()));
    page.it.syncer.came_of(&edit, next).unwrap();
    assert_eq!(page.states(), [refused, WikiState::Waiting]);
    let data = page.store().edit(first).unwrap().unwrap().data;
    assert_eq!(data, json!({"comment": "Signed", "file": "plan.pdf"}));
}

/// Someone hears once of what stopped, also when Jirst starts again in between.
#[test]
fn told_once() {
    let (mut page, id) = with_file("plan.pdf");
    page.kim.file(page.id, "roof.pdf", b"roof");
    let edit = change(&mut page, &id, name("roof.pdf")).unwrap().unwrap();
    assert_eq!(page.store().files_that_stopped().unwrap(), []);
    page.send();
    page.it.restart();
    let told = StoppedFile {
        page: page.id,
        name: "plan.pdf".into(),
        file: id.clone(),
        about: StoppedAbout::Change,
        state: WikiState::Refused(Why::FileTaken),
    };
    assert_eq!(page.store().files_that_stopped().unwrap(), [told]);
    assert_eq!(page.store().files_that_stopped().unwrap(), []);
    // The same thing again after "Try again".
    page.store().retry(edit).unwrap();
    assert_eq!(page.store().files_that_stopped().unwrap(), []);
    page.send();
    assert_eq!(page.store().files_that_stopped().unwrap().len(), 1);
}

/// Search still has the old labels for half a minute.
#[test]
fn labels_that_just_changed() {
    let (mut page, id) = with_file("plan.pdf");
    assert!(!row(&mut page, &id).knows_labels);
    let old = [(id.clone(), vec!["old".to_string()])];
    let now = page.now();
    page.store().put_file_labels(&old, now).unwrap();
    page.store()
        .label_file(&id, &["new"], &[], now)
        .unwrap()
        .unwrap();
    page.send();
    assert_eq!(page.states(), []);
    page.wait(1);
    let now = page.now();
    page.store().put_file_labels(&old, now).unwrap();
    assert_eq!(row(&mut page, &id).labels, ["new"]);
    page.wait(5);
    let now = page.now();
    page.store().put_file_labels(&old, now).unwrap();
    assert_eq!(row(&mut page, &id).labels, ["old"]);
}

/// It goes to the trash between the look and the version, and Confluence says that all is well.
#[test]
fn version_of_a_file_that_just_went() {
    let (mut page, id) = with_file("plan.pdf");
    let file = row(&mut page, &id).file;
    let now = page.now();
    page.store()
        .add_version(&file, FileBytes::Here(b"two"), now)
        .unwrap();
    let line = format!("DELETE /wiki/api/v2/attachments/{id}");
    let deletes = move |wiki: &crate::fake_wiki::FakeWiki| drop(wiki.send(&line, Value::Null));
    page.it
        .wiki
        .before(1, "POST /wiki/rest/api/content", deletes);
    page.send();
    assert_eq!(page.states(), [WikiState::Refused(Why::FileGone)]);
}

/// Every step, with the answer of its request lost before and after it did something.
#[test]
fn answer_that_got_lost() {
    for trouble in [Trouble::LoseBefore, Trouble::LoseAfter] {
        for step in [CHANGE_FILE, DELETE_FILE, FILE_LABEL] {
            let (mut page, id) = with_file("plan.pdf");
            let now = page.now();
            let store = page.store();
            let request = match step {
                CHANGE_FILE => {
                    store
                        .change_file(&id, name("roof.pdf"), now)
                        .unwrap()
                        .unwrap();
                    "PUT "
                }
                DELETE_FILE => {
                    store.delete_file(&id, now).unwrap();
                    "DELETE "
                }
                _ => {
                    store.label_file(&id, &["one"], &[], now).unwrap().unwrap();
                    "POST "
                }
            };
            page.it.wiki.trouble_at(request, trouble);
            let _ = page.it.syncer.send_edits();
            page.it.restart();
            page.finish();
            assert_eq!(page.states(), [], "{step}");
            match step {
                CHANGE_FILE => assert_eq!(names(&mut page), ["roof.pdf"]),
                DELETE_FILE => assert_eq!(on_site(&page, page.id).len(), 0),
                _ => assert_eq!(row(&mut page, &id).labels, ["one"]),
            }
        }
    }
}

/// Labels are in no list, so someone who opens the files asks for them.
#[test]
fn labels_of_a_page_and_a_space() {
    let (mut page, id) = with_file("plan.pdf");
    let line = format!("POST /wiki/rest/api/content/{id}/label");
    page.kim
        .send(&line, json!([{"prefix": "global", "name": "roof"}]));
    let key = "AB";
    let own = page.id;
    for of in [Ok(own), Err(key)] {
        let found = files::labels_of(&page.it.wiki.client(), of).unwrap();
        assert_eq!(found, [(id.clone(), vec!["roof".to_string()])]);
    }
    let now = page.now();
    page.store()
        .put_file_labels(&[(id.clone(), vec!["roof".into()])], now)
        .unwrap();
    // A new version comes without them, and they stay.
    let file = row(&mut page, &id).file;
    page.store().put_files(&[file]).unwrap();
    assert_eq!(row(&mut page, &id).labels, ["roof"]);
    let space = page.it.space;
    let all = page.store().file_rows(FilesOf::Space(space)).unwrap();
    assert_eq!((all.len(), &*all[0].labels[0]), (1, "roof"));
}

/// A copy from before Jirst kept the sizes gets them, although no file changed.
#[test]
fn copy_without_sizes() {
    let (mut page, id) = with_file("plan.pdf");
    page.store()
        .db
        .execute("UPDATE file SET size = NULL, changed_by = NULL", [])
        .unwrap();
    page.it.only(Part::Files);
    let about = row(&mut page, &id).file.about;
    assert_eq!((about.size, about.by.is_some()), (Some(3), true));
    page.it.only(Part::Files);
    assert!(
        !page
            .it
            .events()
            .iter()
            .any(|it| matches!(it, WikiEvent::Changed(_)))
    );
}

#[test]
fn older_versions() {
    let (mut page, id) = with_file("plan.pdf");
    let mut file = row(&mut page, &id).file;
    let now = page.now();
    page.store()
        .add_version(&file, FileBytes::Here(b"two"), now)
        .unwrap();
    page.send();
    let client = page.it.wiki.client();
    let all = files::versions(&client, &id).unwrap();
    let numbers: Vec<u64> = all.iter().map(|it| it.version.number).collect();
    assert_eq!(numbers, [2, 1]);
    for (version, bytes) in all.iter().zip([b"two", b"one"]) {
        file.version = version.version;
        assert_eq!(files::bytes(&client, &file, false).unwrap(), bytes);
    }
}
