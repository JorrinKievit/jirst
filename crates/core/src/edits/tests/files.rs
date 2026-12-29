//! Files that go to Jira, and the pictures in texts that wait for them.

use super::*;
use crate::{
    ask::{FieldKind, FormField},
    fake_jira::media_id,
    files::Files,
    forms::Purpose,
    session::Session,
};

fn session(s: &Setup) -> Session {
    Session {
        credentials: s.fake.credentials(),
        account: account(),
        db_path: s.path.clone(),
        db_key: s.key.clone(),
    }
}

/// Stories have a summary and a description.
fn setup() -> Setup {
    let mut s = super::setup();
    s.fake.set_defaults(json!({"status": status("1").json}));
    let field = |id: &str| FormField {
        id: id.into(),
        name: format!("The {id}"),
        required: true,
        kind: FieldKind::Text,
        default: None,
        operations: vec!["set".into()],
    };
    let form = [field("summary"), field("description")];
    let store = &mut s.syncer.store;
    store
        .save_form("1", "10", Purpose::Create, &form, Utc::now())
        .unwrap();
    s.start_files();
    s
}

impl Setup {
    /// As a start of Jirst does.
    fn start_files(&mut self) {
        self.restart();
        let files = Files::open(&session(self)).unwrap();
        self.syncer.files = None;
        let store = Store::open(&self.path, &self.key).unwrap();
        let syncer = std::mem::replace(
            &mut self.syncer,
            Syncer::new(
                self.fake.client(),
                store,
                account(),
                async_channel::unbounded().0,
            ),
        );
        self.syncer = syncer.with_files(files).unwrap();
    }

    fn keep(&mut self, bytes: &str) -> i64 {
        let files = self.syncer.files.as_mut().unwrap();
        files.keep(bytes.as_bytes()).unwrap()
    }

    fn file(&mut self, name: &str, bytes: &str, mark: Option<&str>) -> Change {
        Change::AddFile {
            name: name.into(),
            size: bytes.len() as u64,
            from: FileFrom::Kept(self.keep(bytes)),
            mark: mark.map(String::from),
        }
    }

    /// Sends until nothing can go any more, with the uploads.
    fn send_all(&mut self) {
        self.send_all_after(0);
    }

    fn send_all_after(&mut self, seconds: i64) {
        let began = Instant::now();
        loop {
            self.send_after(seconds).unwrap();
            let now = Utc::now() + TimeDelta::seconds(seconds);
            let is_due = self.syncer.edits_due(now) == Some(Duration::ZERO);
            if self.syncer.upload.is_none() && !is_due {
                return;
            }
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "{:?}",
                self.edits()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The names of the files that AB-1 shows.
    fn shown_files(&self) -> Vec<String> {
        let shown = self.shown(1);
        let all = shown.fields["attachment"].as_array().into_iter().flatten();
        all.map(|it| it["filename"].as_str().unwrap().into())
            .collect()
    }

    fn names(&self, item: u64) -> Vec<String> {
        let files = self.fake.files(item).into_iter();
        files.map(|(name, _)| name).collect()
    }

    /// What the media store calls the file of AB-1 with this name.
    fn media(&self, item: u64, name: &str) -> String {
        let item = self.fake.get_item(item);
        let mut all = item["fields"]["attachment"].as_array().unwrap().iter();
        let file = all.find(|it| it["filename"] == name).unwrap();
        media_id(file["id"].as_str().unwrap())
    }

    fn count(&self, path: &str) -> usize {
        self.writes().iter().filter(|line| *line == path).count()
    }

    fn id_of(&self, wanted: impl Fn(&Change) -> bool) -> i64 {
        let mut edits = self.edits().into_iter();
        edits.find(|edit| wanted(&edit.change)).unwrap().id
    }

    fn kept_files(&mut self) -> usize {
        let files = self.syncer.files.as_mut().unwrap();
        let count = std::cell::Cell::new(0);
        let only_count = |_| {
            count.set(count.get() + 1);
            false
        };
        files.let_go(only_count).unwrap();
        count.get()
    }

    fn retry(&mut self, id: i64) {
        self.syncer.store.retry_edit(id, None).unwrap();
    }

    /// Everything that was sent, and nothing of it with a mark.
    fn no_mark_was_sent(&self) {
        for (line, body) in self.fake.writes() {
            assert!(!body.to_string().contains("\"jirst:"), "{line}");
        }
    }

    fn chain(&mut self, item: u64, changes: Vec<Change>) {
        let steps = changes.into_iter().map(|change| Step {
            item,
            change,
            after: Vec::new(),
        });
        let store = &mut self.syncer.store;
        store.add_chain(steps.collect(), Utc::now()).unwrap();
    }
}

const UPLOAD: &str = "POST /rest/api/3/issue/1/attachments";

fn picture(id: &str, name: &str) -> Value {
    json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [
        {"type": "media", "attrs": {"type": "file", "id": id, "collection": "", "alt": name}},
    ]})
}

/// A picture that waits for the file with this mark.
fn waits(mark: &str, name: &str) -> Value {
    picture(&format!("jirst:{mark}"), name)
}

fn words(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

fn doc(content: &[Value]) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

fn describe(from: Value, to: Value) -> Change {
    Change::Field {
        field: "description".into(),
        name: "Description".into(),
        from,
        to,
    }
}

fn new_one(description: Value) -> NewItem {
    NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB", "projectTypeKey": "software"}),
        work_type: json!({"id": "10", "name": "Story"}),
        fields: json!({"summary": "New", "description": description})
            .as_object()
            .unwrap()
            .clone(),
        status: status("1"),
        chosen: false,
    }
}

fn is_text(change: &Change) -> bool {
    matches!(change, Change::Field { .. } | Change::AddComment { .. })
}

fn is_named(change: &Change, wanted: &str) -> bool {
    matches!(change, Change::AddFile { name, .. } if name == wanted)
}

#[test]
fn file_shows_at_once() {
    let mut s = setup();
    let old = s.fake.put_file(1, "old.txt", "old", "kim");
    s.syncer.round().unwrap();
    let file = s.file("new.txt", "hello", None);
    s.add(1, file);
    assert_eq!(s.shown_files(), ["old.txt", "new.txt"]);
    let shown = s.shown(1).fields["attachment"][1].clone();
    assert_eq!(
        (&shown["size"], &shown["author"]["accountId"]),
        (&json!(5), &json!(ACCOUNT_ID))
    );
    let remove = |id: &str, name: &str| Change::RemoveFile {
        id: id.into(),
        name: name.into(),
    };
    s.add(1, remove(&old, "old.txt"));
    s.add(1, remove(&old, "old.txt"));
    assert_eq!(s.shown_files(), ["new.txt"]);
    assert_eq!(s.edits().len(), 2);
    // One that isn't sent yet simply goes away.
    s.add(1, remove(shown["id"].as_str().unwrap(), "new.txt"));
    assert_eq!(s.shown_files(), Vec::<String>::new());
    s.send_all();
    assert_eq!(s.names(1), Vec::<String>::new());
    assert_eq!(s.count(UPLOAD), 0);
    assert!(s.edits().is_empty());

    // Gone already, also when someone else is faster at the last moment.
    for is_late in [false, true] {
        let old = s.fake.put_file(1, "old.txt", "old", "kim");
        s.syncer.round().unwrap();
        s.add(1, remove(&old, "old.txt"));
        let delete = move |fake: &FakeJira| fake.set_field(1, "attachment", json!([]));
        match is_late {
            true => s.fake.before_write(delete),
            false => delete(&s.fake),
        }
        s.send_all();
        assert!(s.edits().is_empty(), "{:?}", s.states());
    }
}

#[test]
fn file_is_kept() {
    let mut s = setup();
    let path = s.path.with_file_name("note.txt");
    std::fs::write(&path, "as it was").unwrap();
    let (size, from) = FileFrom::of(&path, s.syncer.files.as_mut().unwrap()).unwrap();
    let change = Change::AddFile {
        name: "note.txt".into(),
        size,
        from,
        mark: None,
    };
    s.add(1, change);
    std::fs::write(&path, "changed").unwrap();
    std::fs::remove_file(&path).unwrap();
    s.start_files();
    // The files that can be fetched again make room for each other, and not for this one.
    let files = s.syncer.files.as_mut().unwrap();
    for id in 0..5 {
        files
            .put(&id.to_string(), false, &vec![1; 45 << 20])
            .unwrap();
    }
    assert!(files.get("4", false).unwrap().is_some());
    s.send_all();
    assert_eq!(s.fake.files(1), [("note.txt".into(), "as it was".into())]);
    // Jira has it, so nobody needs ours.
    assert_eq!(s.kept_files(), 0);
}

#[test]
fn nothing_stays_behind() {
    let mut s = setup();
    let file = s.file("a.txt", "in an edit", None);
    s.add(1, file);
    let (in_dialog, _) = (s.keep("in the dialog"), s.keep("nowhere"));
    let mark = new_mark();
    let lost = new_mark();
    let store = &mut s.syncer.store;
    let created = json!({"files": [FileFrom::Kept(in_dialog)], "text": waits(&mark, "x")});
    // The app can put JSON in JSON.
    let created = json!({"start": created.to_string()}).to_string();
    store.set_setting("app.create", &created).unwrap();
    for mark in [&mark, &lost] {
        let sql = "INSERT INTO mark VALUES (?1, 'm', 'x')";
        store.db.execute(sql, [mark]).unwrap();
    }
    assert_eq!(s.kept_files(), 3);
    s.start_files();
    assert_eq!(s.kept_files(), 2);
    let sql = "SELECT group_concat(mark) FROM mark";
    let left: String = s
        .syncer
        .store
        .db
        .query_row(sql, [], |it| it.get(0))
        .unwrap();
    assert_eq!(left, mark);
}

#[test]
fn large_file_from_disk() {
    let mut s = setup();
    let path = s.path.with_file_name("film.mp4");
    let file = std::fs::File::create(&path).unwrap();
    // Without its bytes on the disk.
    file.set_len(100 * 1024 * 1024).unwrap();
    let files = s.syncer.files.as_mut().unwrap();
    assert!(FileFrom::of(path.parent().unwrap(), files).is_err());
    file.set_len(100 * 1024 * 1024 + 1).unwrap();
    let (size, from) = FileFrom::of(&path, files).unwrap();
    assert_eq!(size, 100 * 1024 * 1024 + 1);
    assert!(matches!(from, FileFrom::Disk { .. }));
    drop(file);

    // The rest with a small one, because it goes the same way.
    let on_disk = |s: &mut Setup, text: &str| {
        std::fs::write(&path, text).unwrap();
        let about = std::fs::metadata(&path).unwrap();
        s.add(
            1,
            Change::AddFile {
                name: "film.mp4".into(),
                size: about.len(),
                from: FileFrom::Disk {
                    path: path.clone(),
                    modified: about.modified().unwrap().into(),
                },
                mark: None,
            },
        );
    };
    on_disk(&mut s, "a film");
    s.send_all();
    assert_eq!(s.fake.files(1), [("film.mp4".into(), "a film".into())]);

    let reason = "The file isn't there any more, or it changed";
    on_disk(&mut s, "one that changes");
    std::fs::write(&path, "one that changed").unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(later).unwrap();
    s.send_all();
    assert_eq!(s.reason(), reason);
    let id = s.edits()[0].id;
    s.syncer.store.discard_edit(id).unwrap();
    on_disk(&mut s, "one that goes");
    std::fs::remove_file(&path).unwrap();
    s.send_all();
    assert_eq!(s.reason(), reason);
    assert_eq!(s.names(1).len(), 1);
}

#[test]
fn changed_while_it_goes() {
    let mut s = setup();
    let path = s.path.with_file_name("film.mp4");
    std::fs::write(&path, vec![b'a'; 12 << 20]).unwrap();
    let about = std::fs::metadata(&path).unwrap();
    s.fake.set_pace(Duration::from_millis(3));
    s.add(
        1,
        Change::AddFile {
            name: "film.mp4".into(),
            size: about.len(),
            from: FileFrom::Disk {
                path: path.clone(),
                modified: about.modified().unwrap().into(),
            },
            mark: None,
        },
    );
    s.send().unwrap();
    assert!(s.syncer.upload.is_some());
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    s.send_all();
    assert_eq!(s.states(), ["Refused"]);
    assert_eq!(s.names(1), Vec::<String>::new());
}

fn from_jira(attachment: &str, name: &str) -> Change {
    Change::AddFile {
        name: name.into(),
        size: 0,
        from: FileFrom::Jira {
            attachment: attachment.into(),
        },
        mark: None,
    }
}

#[test]
fn file_from_jira() {
    let mut s = setup();
    let source = s.fake.put_file(2, "a.txt", "of another", "kim");
    let gone = s.fake.put_file(2, "gone.txt", "gone", "kim");
    s.add(1, from_jira(&source, "a.txt"));
    s.add(1, from_jira(&gone, "gone.txt"));
    s.start_files();
    s.fake.set_field(2, "attachment", {
        let item = s.fake.get_item(2);
        json!([item["fields"]["attachment"][0]])
    });
    // A connection that is lost now costs nothing: the file is here already.
    s.fake.trouble(Trouble::LoseBefore);
    s.send_all();
    s.fake.set_field(2, "attachment", json!([]));
    s.send_all_after(200);
    assert_eq!(s.fake.files(1), [("a.txt".into(), "of another".into())]);
    assert_eq!(s.states(), ["Refused"]);
    assert_eq!(s.reason(), "Jira doesn't have gone.txt any more");
}

#[test]
fn too_large() {
    let mut s = setup();
    let meta = json!({"enabled": true, "uploadLimit": 2_u64 << 30});
    s.fake.set_answer("/rest/api/3/attachment/meta", 200, meta);
    s.syncer.refresh_references().unwrap();
    let change = |size| Change::AddFile {
        name: "film.mp4".into(),
        size,
        from: FileFrom::Kept(1),
        mark: None,
    };
    let store = &mut s.syncer.store;
    let error = store
        .add_edit(1, change((2 << 30) + 1), Utc::now())
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "This file is larger than the 2 GB that this site allows"
    );
    assert!(s.edits().is_empty());
    s.add(1, change(2 << 30));
    let words = |bytes| super::super::files::in_words(bytes);
    assert_eq!(words(10 << 20), "10 MB");
    assert_eq!(
        (words(1536 << 20), words(1000)),
        ("1.5 GB".into(), "1 KB".into())
    );
}

#[test]
fn names_as_jira_keeps_them() {
    let mut s = setup();
    for (name, bytes) in [
        (r#"a:b?c"d/e\f.txt"#, "1"),
        ("naam é, 日本;x.png", "2"),
        ("", "3"),
        ("line\r\nbreak.txt", "4"),
        ("100%22.txt", "5"),
    ] {
        let file = s.file(name, bytes, None);
        s.add(1, file);
        // Each is found back by its name.
        s.fake.trouble(Trouble::LoseAfter);
    }
    for later in [0, 10, 30, 60, 100, 150] {
        s.send_all_after(later);
    }
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!(
        s.names(1),
        [
            "a_b_c_d_e_f.txt",
            "naam é, 日本;x.png",
            "file",
            "line__break.txt",
            "100%22.txt"
        ]
    );
}

#[test]
fn file_arrives_once() {
    let mut s = setup();
    // One that looks the same was there before.
    s.fake.put_file(1, "a.txt", "same", ACCOUNT_ID);
    s.syncer.round().unwrap();
    for _ in 0..2 {
        let file = s.file("a.txt", "same", None);
        s.add(1, file);
    }
    s.fake.trouble(Trouble::LoseAfter);
    s.send_all();
    // Both show once, whatever sync finds first.
    s.syncer.round().unwrap();
    assert_eq!(s.shown_files().len(), 3);
    s.start_files();
    s.send_all_after(10);
    assert!(s.edits().is_empty());
    assert_eq!((s.names(1).len(), s.count(UPLOAD)), (3, 2));

    // Someone else's doesn't count, and "not there" only counts after a while.
    let file = s.file("b.txt", "other", None);
    s.add(1, file);
    s.fake.trouble(Trouble::LoseBefore);
    s.send_all();
    s.fake.put_file(1, "b.txt", "other", "kim");
    s.send_all_after(60);
    assert_eq!(s.count(UPLOAD), 3);
    s.send_all_after(130);
    assert_eq!(s.count(UPLOAD), 4);
    assert!(s.edits().is_empty());
    assert_eq!(s.names(1).len(), 5);
}

#[test]
fn new_file_database() {
    let mut s = setup();
    let file = s.file("first.txt", "first", None);
    s.add(1, file);
    s.syncer.files = None;
    crate::session::delete_copy(&session(&s).files_path()).unwrap();
    s.start_files();
    let file = s.file("other.txt", "other", None);
    s.add(2, file);
    s.send_all();
    assert_eq!(s.names(1), Vec::<String>::new());
    assert_eq!(s.fake.files(2), [("other.txt".into(), "other".into())]);
    let reason = "The file isn't there any more, or it changed";
    assert_eq!(s.reason(), reason);
}

#[test]
fn tried_again_while_another_is_unclear() {
    // The older one was refused, or is still at another work item.
    for is_from_jira in [false, true] {
        let mut s = setup();
        let source = s.fake.put_file(2, "a.txt", "same", "kim");
        let older = match is_from_jira {
            true => from_jira(&source, "a.txt"),
            false => s.file("a.txt", "same", None),
        };
        s.add(1, older);
        let older = s.edits()[0].id;
        let refused = refused_with("No");
        let store = &mut s.syncer.store;
        store.set_edit_state(older, refused, false, None).unwrap();
        let newer = s.file("a.txt", "same", None);
        s.add(1, newer);
        // Jira doesn't have the newer one, and nobody knows.
        s.fake.trouble(Trouble::LoseBefore);
        s.send_all();
        s.retry(older);
        s.send_all_after(10);
        assert_eq!(s.names(1), Vec::<String>::new());
        s.send_all_after(130);
        assert!(s.edits().is_empty(), "{:?}", s.edits());
        assert_eq!(s.names(1), ["a.txt", "a.txt"]);
    }
}

#[test]
fn chain_of_files_with_one_name() {
    let mut s = setup();
    for bytes in ["first", "second"] {
        let file = s.file("a.txt", bytes, None);
        s.add(1, file);
    }
    let (first, second) = (s.edits()[0].id, s.edits()[1].id);
    let store = &mut s.syncer.store;
    let sql = "INSERT INTO edit_after VALUES (?1, ?2)";
    store.db.execute(sql, [second, first]).unwrap();
    let refused = refused_with("No");
    store.set_edit_state(first, refused, false, None).unwrap();
    let file = s.file("a.txt", "third", None);
    s.add(1, file);
    s.fake.trouble(Trouble::LoseBefore);
    s.send_all();
    s.retry(second);
    assert_eq!(s.states(), ["Waiting"; 3]);
    s.send_all_after(130);
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!(s.names(1).len(), 3);
}

#[test]
fn files_that_are_fetched_together() {
    let mut s = setup();
    for name in ["a.txt", "b.txt"] {
        let file = s.file(name, name, None);
        s.add(1, file);
    }
    s.fake.break_path(Some(("/bulkfetch", 503)));
    s.send_all();
    assert_eq!((s.states(), s.kept_files()), (vec!["Sent"; 2], 2));
    s.fake.break_path(None);
    s.send_all_after(10);
    assert_eq!((s.edits().len(), s.kept_files()), (0, 0));
}

#[test]
fn too_large_to_fetch() {
    let mut s = setup();
    s.add(1, from_jira("7", "film.mp4"));
    let size = (100 * 1024 * 1024 + 1).to_string();
    s.fake.fail_next(200, &[("Content-Length", &size)]);
    s.send_all();
    assert_eq!(s.reason(), "Jirst can't fetch film.mp4 from Jira");
}

#[test]
fn slow_jira_saves_a_file_later() {
    let mut s = setup();
    let file = s.file("a.txt", "large", None);
    s.add(1, file);
    // It says 504, and saves it a minute later.
    s.fake.trouble(Trouble::Refuse(504, "Too slow"));
    s.send_all();
    assert_eq!(s.states(), ["Waiting"]);
    s.start_files();
    s.send_all_after(60);
    s.fake.do_last_write();
    s.send_all_after(119);
    assert!(s.edits().is_empty(), "{:?}", s.states());
    assert_eq!((s.names(1).len(), s.count(UPLOAD)), (1, 1));
}

#[test]
fn stopped_during_a_long_upload() {
    let mut s = setup();
    let file = s.file("a.txt", "large", None);
    s.add(1, file);
    let id = s.edits()[0].id;
    let store = &mut s.syncer.store;
    store.claim_edit(id).unwrap();
    // It took ten minutes, and Jirst stopped right after the last bytes.
    let began = Utc::now() - TimeDelta::minutes(10);
    store.trying_edit(id, began).unwrap();
    s.start_files();
    s.send_all();
    assert_eq!((s.count(UPLOAD), s.states()), (0, vec!["Waiting"]));
    s.send_all_after(130);
    assert_eq!((s.count(UPLOAD), s.states().len()), (1, 0));
}

#[test]
fn upload_takes_long() {
    let mut s = setup();
    s.syncer.client = s.syncer.client.in_a_hurry(Duration::from_millis(1500));
    // More than the system takes at once.
    let bytes = "x".repeat(16 << 20);
    // Two minutes at this pace, so it is still going on after everything below.
    s.fake.set_pace(Duration::from_millis(500));
    let file = s.file("film.mp4", &bytes, None);
    s.add(1, file);
    let small = s.file("small.txt", "small", None);
    s.add(1, small);
    let began = Instant::now();
    s.send().unwrap();
    // Everything else goes on meanwhile.
    s.fake.set_field(2, "summary", json!("Changed meanwhile"));
    s.add(3, say("Hello"));
    s.syncer.round().unwrap();
    assert!(s.syncer.upload.is_some());
    assert_eq!(s.shown(2).fields["summary"], "Changed meanwhile");
    assert_eq!(texts(&s.fake.get_item(3)["fields"]), ["Old", "Hello"]);
    // It doesn't ask for attention all the time.
    assert_ne!(s.syncer.edits_due(Utc::now()), Some(Duration::ZERO));
    let id = s.edits()[0].id;
    assert!(!s.syncer.store.discard_edit(id).unwrap());
    s.fake.set_pace(Duration::from_millis(8));
    s.send_all();
    assert!(began.elapsed() > Duration::from_millis(1500));
    assert_eq!(s.names(1), ["film.mp4", "small.txt"]);

    // Nothing goes out any more.
    s.fake.set_pace(Duration::from_secs(60));
    let file = s.file("other.mp4", &bytes, None);
    s.add(1, file);
    let began = Instant::now();
    s.send_all();
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(s.states(), ["Waiting"]);
    assert!(s.edits()[0].may_have_arrived);
}

#[test]
fn wakes_sync_when_it_is_there() {
    let mut s = setup();
    let file = s.file("a.txt", "hello", None);
    let mark = new_mark();
    let with_mark = s.file("b.png", "picture", Some(&mark));
    s.chain(
        1,
        vec![
            file,
            with_mark,
            Change::AddComment {
                body: doc(&[waits(&mark, "b.png")]),
                to_customer: false,
                reply_to: None,
            },
        ],
    );
    let (fake, path, key) = (s.fake.clone(), s.path.clone(), s.key.clone());
    let store = Store::open(&path, &key).unwrap();
    let handle = SyncHandle::start(s.syncer);
    wait_until_sent(&store);
    handle.stop();
    assert_eq!(fake.files(1).len(), 2);
    assert!(fake.requests().len() < 60, "{:?}", fake.requests());
}

#[test]
fn text_waits_for_its_pictures() {
    let mut s = setup();
    let marks: Vec<String> = (0..4).map(|_| new_mark()).collect();
    let file = |s: &mut Setup, at: usize| {
        let name = format!("{at}.png");
        s.file(&name, &name, Some(&marks[at]))
    };
    let text = |a: usize, b: usize| {
        doc(&[
            words("Look"),
            waits(&marks[a], &format!("{a}.png")),
            waits(&marks[b], &format!("{b}.png")),
        ])
    };
    let changes = vec![
        describe(Value::Null, text(0, 1)),
        file(&mut s, 0),
        file(&mut s, 1),
        Change::AddComment {
            body: text(2, 3),
            to_customer: false,
            reply_to: None,
        },
        file(&mut s, 2),
        file(&mut s, 3),
    ];
    s.chain(1, changes);
    assert_eq!(s.edits()[0].after.len(), 2);
    s.send_all();
    let item = s.fake.get_item(1);
    let ids = |text: &Value| -> Vec<Value> {
        let nodes = text["content"].as_array().unwrap()[1..].iter();
        nodes
            .map(|it| it["content"][0]["attrs"]["id"].clone())
            .collect()
    };
    let medias = |a: &str, b: &str| [json!(s.media(1, a)), json!(s.media(1, b))];
    assert_eq!(
        ids(&item["fields"]["description"]),
        medias("0.png", "1.png")
    );
    let comment = &item["fields"]["comment"]["comments"][1]["body"];
    assert_eq!(ids(comment), medias("2.png", "3.png"));
    assert!(s.edits().is_empty());
    s.no_mark_was_sent();

    // Jira refuses one file.
    let mark = new_mark();
    let file = s.file("no.png", "no", Some(&mark));
    s.fake.trouble(Trouble::Refuse(413, "Too large"));
    let body = doc(&[waits(&mark, "no.png")]);
    s.chain(
        1,
        vec![
            file,
            Change::AddComment {
                body,
                to_customer: false,
                reply_to: None,
            },
        ],
    );
    s.send_all();
    assert_eq!(s.states(), ["Refused", "Refused"]);
    let reasons: Vec<_> = s.edits().into_iter().map(|it| it.state).collect();
    assert!(reasons[0] == refused_with("Too large"));
    assert!(reasons[1] == refused_with("Jira doesn't have no.png"));
    // Without the file the text still says what was there.
    let id = s.id_of(|it| is_named(it, "no.png"));
    assert!(s.syncer.store.discard_edit(id).unwrap());
    s.send_all();
    assert_eq!(s.comments_in_jira().last().unwrap(), "no.png");
    assert!(s.edits().is_empty());
}

impl Setup {
    /// A new work item with a picture in its description, and that file.
    fn new_with_picture(&mut self, mark: &str) -> u64 {
        let id = new_id();
        let file = self.file("a.png", "a picture", Some(mark));
        let create = Change::Create(new_one(doc(&[waits(mark, "a.png")])));
        self.chain(id, vec![create, file]);
        id
    }

    fn made_one(&self) -> Value {
        let mut made = self.fake.made();
        assert_eq!(made.len(), 1);
        made.pop().unwrap()
    }

    /// The description that Jira ends up with, with the names of its files in place of their ids.
    fn description(&self) -> String {
        let item = self.made_one();
        let id = item["id"].as_str().unwrap().parse().unwrap();
        let mut text = item["fields"]["description"].to_string();
        for name in self.names(id) {
            text = text.replace(&self.media(id, &name), &format!("media of {name}"));
        }
        text
    }

    fn creating(&self) -> i64 {
        self.id_of(|it| matches!(it, Change::Create(_)))
    }
}

#[test]
fn picture_in_a_new_work_item() {
    let mut s = setup();
    let mark = new_mark();
    let id = s.new_with_picture(&mark);
    // Nobody sees that these are two edits.
    let store = &s.syncer.store;
    let new = store.new_item(id).unwrap().unwrap();
    assert_eq!(new.fields["description"], doc(&[waits(&mark, "a.png")]));
    let shown = store.work_item(&new_key(id)).unwrap().unwrap();
    assert_eq!(shown.fields["description"], new.fields["description"]);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert!(s.description().contains("media of a.png"));
    s.no_mark_was_sent();
    let (_, body) = s.fake.writes().into_iter().next().unwrap();
    assert_eq!(adf::plain(&body["fields"]["description"]), "a.png");
}

#[test]
fn refused_with_a_picture() {
    let mut s = setup();
    let (mark, other) = (new_mark(), new_mark());
    let id = s.new_with_picture(&mark);
    let normal = s.file("normal.txt", "normal", None);
    let own = s.file("own.png", "own", Some(&other));
    let body = doc(&[waits(&other, "own.png")]);
    s.chain(
        id,
        vec![
            normal,
            own,
            Change::AddComment {
                body,
                to_customer: false,
                reply_to: None,
            },
        ],
    );
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.send_all();
    assert_eq!(s.reason(), "No");
    let mut new = s.syncer.store.new_item(id).unwrap().unwrap();
    let old = new.fields["description"].clone();
    assert_eq!(old, doc(&[waits(&mark, "a.png")]));

    // Another text, with the picture and another one that is taken out later.
    let extra = new_mark();
    let file = s.file("extra.png", "extra", Some(&extra));
    let text = |all: &[Value]| doc(&[&[words("Better")], all].concat());
    let both = text(&[waits(&mark, "a.png"), waits(&extra, "extra.png")]);
    s.syncer
        .store
        .set_draft(id, "description", Some(&Draft::Document(both.clone())))
        .unwrap();
    s.add(id, file);
    new.fields.insert("description".into(), both);
    s.syncer.store.change_new(id, new.clone()).unwrap();
    let store = &mut s.syncer.store;
    store.set_draft(id, "description", None).unwrap();
    let one = text(&[waits(&mark, "a.png")]);
    new.fields.insert("description".into(), one.clone());
    store.change_new(id, new).unwrap();
    let again = store.new_item(id).unwrap().unwrap();
    assert_eq!(again.fields["description"], one);

    let create = s.creating();
    s.retry(create);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let text = s.description();
    assert!(
        text.contains("Better") && text.contains("media of a.png"),
        "{text}"
    );
    let real = s.made_one()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(s.names(real), ["a.png", "normal.txt", "own.png"]);
    let comment = s.made_one()["fields"]["comment"]["comments"][0]["body"].to_string();
    assert!(comment.contains(&s.media(real, "own.png")));
    s.no_mark_was_sent();
}

#[test]
fn text_changed_before_it_goes() {
    for with_picture in [true, false] {
        let mut s = setup();
        let mark = new_mark();
        let id = s.new_with_picture(&mark);
        let old = doc(&[waits(&mark, "a.png")]);
        let other = new_mark();
        let mut changes = Vec::new();
        let mut text = vec![words("New text")];
        if with_picture {
            text.push(waits(&other, "b.png"));
            changes.push(s.file("b.png", "b", Some(&other)));
        }
        changes.push(describe(old, doc(&text)));
        s.chain(id, changes);
        s.send_all();
        assert!(s.edits().is_empty(), "{:?}", s.edits());
        let real = s.made_one()["id"].as_str().unwrap().parse().unwrap();
        let text = s.description();
        assert!(text.contains("New text") && !text.contains("a.png"));
        assert_eq!(text.contains("media of b.png"), with_picture);
        let names: &[&str] = if with_picture { &["b.png"] } else { &[] };
        assert_eq!(s.names(real), names);
    }
}

#[test]
fn required_text_with_a_picture() {
    let mut s = setup();
    let id = new_id();
    let mut new = new_one(Value::Null);
    new.fields.remove("description");
    s.add(id, Change::Create(new));
    s.fake
        .trouble(Trouble::Refuse(400, "Description is required"));
    s.send_all();
    let mark = new_mark();
    let file = s.file("a.png", "a", Some(&mark));
    s.add(id, describe(Value::Null, doc(&[waits(&mark, "a.png")])));
    s.add(id, file);
    let create = s.creating();
    s.retry(create);
    s.send_all();
    let mut made = s
        .fake
        .writes()
        .into_iter()
        .filter(|(line, _)| line == "POST /rest/api/3/issue");
    let (_, body) = made.next_back().unwrap();
    assert_eq!(adf::plain(&body["fields"]["description"]), "a.png");
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert!(s.description().contains("media of a.png"));
    s.no_mark_was_sent();
}

#[test]
fn file_taken_back_before_the_new_item_goes() {
    let mut s = setup();
    let mark = new_mark();
    s.new_with_picture(&mark);
    let file = s.id_of(|it| is_named(it, "a.png"));
    assert!(s.syncer.store.discard_edit(file).unwrap());
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!(adf::plain(&s.made_one()["fields"]["description"]), "a.png");
}

#[test]
fn saved_after_the_file_arrived() {
    let mut s = setup();
    let mark = new_mark();
    let shot = waits(&mark, "a.png");
    let draft = |text: &str| Draft::Document(doc(&[words(text), shot.clone()]));
    let store = &mut s.syncer.store;
    store
        .set_draft(1, "description", Some(&draft("Draft")))
        .unwrap();
    let file = s.file("a.png", "a", Some(&mark));
    s.add(1, file);
    s.send_all();
    let media = s.media(1, "a.png");
    // The draft has it, and still when the editor writes it once more.
    let real = |text: &str| doc(&[words(text), picture(&media, "a.png")]);
    let store = &mut s.syncer.store;
    let found = store.draft(1, "description").unwrap().unwrap();
    assert!(found == Draft::Document(real("Draft")));
    store
        .set_draft(1, "description", Some(&draft("More")))
        .unwrap();
    let found = store.draft(1, "description").unwrap().unwrap();
    assert!(found == Draft::Document(real("More")));

    // The editor that was open all the time.
    let text = |text: &str| doc(&[words(text), shot.clone()]);
    s.add(1, describe(Value::Null, text("First")));
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    // A second change while the first one is sent.
    s.add(1, describe(text("First"), text("Second")));
    s.syncer.store.release_edit(id).unwrap();
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let in_jira = s.fake.get_item(1)["fields"]["description"].clone();
    assert_eq!(in_jira, real("Second"));

    // A comment, changed right after it was sent.
    s.add(
        1,
        Change::AddComment {
            body: text("Comment"),
            to_customer: false,
            reply_to: None,
        },
    );
    s.send_all();
    let comments = s.fake.get_item(1)["fields"]["comment"]["comments"].clone();
    let id = comments[1]["id"].as_str().unwrap().to_string();
    let (from, to) = (text("Comment"), text("Changed"));
    s.add(
        1,
        Change::EditComment {
            id,
            from,
            to,
            to_customer: false,
        },
    );
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let comments = s.fake.get_item(1)["fields"]["comment"]["comments"].clone();
    assert_eq!(comments[1]["body"], real("Changed"));
    assert_eq!(s.names(1), ["a.png"]);
}

#[test]
fn two_pictures_one_refused() {
    let mut s = setup();
    let marks = [new_mark(), new_mark()];
    let text = |more: &str| {
        doc(&[
            words(more),
            waits(&marks[0], "a.png"),
            waits(&marks[1], "b.png"),
        ])
    };
    let (a, b) = (
        s.file("a.png", "a", Some(&marks[0])),
        s.file("b.png", "b", Some(&marks[1])),
    );
    s.chain(
        1,
        vec![
            a,
            b,
            Change::AddComment {
                body: text("First"),
                to_customer: false,
                reply_to: None,
            },
        ],
    );
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send_all();
    let comment = s.id_of(is_text);
    let id = format!("edit-{comment}");
    let from = text("First");
    let to = text("Second");
    s.add(
        1,
        Change::EditComment {
            id,
            from,
            to,
            to_customer: false,
        },
    );
    assert_eq!(s.states(), ["Refused", "Waiting", "Refused"]);
    assert_eq!(s.reason(), "No");
    // On the text or on the file: both go.
    s.retry(comment);
    assert_eq!(s.states(), ["Waiting"; 3]);
    s.send_all_after(130);
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let comment = s.fake.get_item(1)["fields"]["comment"]["comments"][1]["body"].clone();
    let shots = ["a.png", "b.png"].map(|name| picture(&s.media(1, name), name));
    assert_eq!(comment, doc(&[&[words("Second")], &shots[..]].concat()));
}

#[test]
fn a_changed_field_waits_for_a_refused_file_too() {
    let mut s = setup();
    let mark = new_mark();
    let text = |more: &str| doc(&[words(more), waits(&mark, "a.png")]);
    let file = s.file("a.png", "a", Some(&mark));
    s.chain(1, vec![file, describe(Value::Null, text("First"))]);
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.send_all();
    s.add(1, describe(Value::Null, text("Second")));
    assert!(s.states().iter().all(|it| *it == "Refused"));
    let last = s.edits().pop().unwrap().id;
    s.retry(last);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let text = s.fake.get_item(1)["fields"]["description"].clone();
    assert_eq!(adf::plain(&text), "Second");
    assert!(text.to_string().contains(&s.media(1, "a.png")));
}

#[test]
fn a_file_no_text_needs() {
    let mut s = setup();
    let marks = [new_mark(), new_mark(), new_mark()];
    let names = ["a.png", "b.png", "c.png"];
    let files: Vec<Change> = (0..3)
        .map(|at| s.file(names[at], names[at], Some(&marks[at])))
        .collect();
    let normal = s.file("normal.txt", "normal", None);
    // One is only in a draft, one in a comment.
    let store = &mut s.syncer.store;
    let draft = Draft::Document(doc(&[waits(&marks[2], "c.png")]));
    store.set_draft(1, "comment", Some(&draft)).unwrap();
    s.chain(1, files);
    s.add(1, normal);
    let body = doc(&[waits(&marks[1], "b.png")]);
    s.chain(
        1,
        vec![
            Change::AddComment {
                body,
                to_customer: false,
                reply_to: None,
            },
            describe(Value::Null, doc(&[waits(&marks[0], "a.png")])),
        ],
    );
    assert_eq!(s.shown_files(), ["a.png", "b.png", "c.png", "normal.txt"]);
    let old = doc(&[waits(&marks[0], "a.png")]);
    s.add(1, describe(old, doc(&[words("Without")])));
    assert_eq!(s.shown_files(), ["b.png", "c.png", "normal.txt"]);
    let comment = s.id_of(|it| matches!(it, Change::AddComment { .. }));
    assert!(s.syncer.store.discard_edit(comment).unwrap());
    assert_eq!(s.shown_files(), ["c.png", "normal.txt"]);
    // An editor can put it back.
    let text = doc(&[words("Without"), waits(&marks[0], "a.png")]);
    s.add(1, describe(doc(&[words("Without")]), text));
    s.send_all();
    let text = s.fake.get_item(1)["fields"]["description"].to_string();
    assert!(text.contains(&s.media(1, "a.png")), "{text}");
    assert_eq!(s.names(1), ["c.png", "normal.txt", "a.png"]);
}

#[test]
fn text_from_another_work_item() {
    let mut s = setup();
    let source = s.fake.put_file(2, "a.png", "a", "kim");
    let elsewhere = json!({"type": "mediaSingle", "content": [
        {"type": "media", "attrs": {"type": "external", "url": "https://example.com/a.png"}},
    ]});
    let text = doc(&[
        elsewhere.clone(),
        picture(&media_id(&source), "a.png"),
        picture(&media_id("9"), "lost.png"),
        picture(&media_id(&source), "a.png"),
    ]);
    assert_eq!(picture_names(&text), ["a.png", "lost.png", "a.png"]);
    let found = Some((source, "a.png".to_string()));
    let (text, files) = bring_along(&text, &[found.clone(), None, found]);
    assert_eq!(files.len(), 1);
    let mut changes = files;
    changes.push(describe(Value::Null, text));
    s.chain(1, changes);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let shot = picture(&s.media(1, "a.png"), "a.png");
    let text = s.fake.get_item(1)["fields"]["description"].clone();
    assert_eq!(
        text,
        doc(&[elsewhere, shot.clone(), words("lost.png"), shot])
    );
    assert_eq!(s.fake.files(1), [("a.png".into(), "a".into())]);
}

#[test]
fn names_in_place_of_pictures() {
    let mark = new_mark();
    let file = |name: &str| waits(&mark, name)["content"][0].clone();
    let real = picture("real", "real.png")["content"][0].clone();
    let caption = json!({"type": "caption", "content": [{"type": "text", "text": "Below"}]});
    let inline =
        json!({"type": "mediaInline", "attrs": {"id": format!("jirst:{mark}"), "alt": "c.png"}});
    let text = doc(&[
        json!({"type": "mediaGroup", "content": [file("a.png"), real.clone(), file("")]}),
        json!({"type": "mediaSingle", "content": [file("b.png"), caption]}),
        json!({"type": "panel", "content": [json!({"type": "paragraph", "content": [inline]})]}),
    ]);
    let expected = doc(&[
        json!({"type": "mediaGroup", "content": [real]}),
        words("a.png"),
        words("file"),
        words("b.png"),
        words("Below"),
        json!({"type": "panel", "content": [words("c.png")]}),
    ]);
    assert_eq!(without_waiting(&text), Some(expected.clone()));
    assert_eq!(without_waiting(&expected), None);
}

fn entry(note: Value) -> TimeEntry {
    TimeEntry {
        seconds: 3600,
        started: Utc::now().fixed_offset(),
        note: Some(note),
        left: Left::Auto,
    }
}

#[test]
fn note_waits_for_its_picture() {
    let mut s = setup();
    let mark = new_mark();
    let file = s.file("a.png", "a", Some(&mark));
    let note = entry(doc(&[waits(&mark, "a.png")]));
    s.chain(1, vec![Change::LogTime(note), file]);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    let item = s.fake.get_item(1);
    let note = &item["fields"]["worklog"]["worklogs"][0]["comment"];
    assert_eq!(*note, doc(&[picture(&s.media(1, "a.png"), "a.png")]));
}

#[test]
fn a_mark_is_never_sent() {
    let mut s = setup();
    // Marks without a file, such as from a text that was copied elsewhere.
    let text = |more: &str| doc(&[words(more), waits(&new_mark(), "a.png")]);
    let form = json!({"customfield_1": text("Form")});
    s.add(1, describe(Value::Null, text("Description")));
    s.add(1, fill_in("1", "2", Some(form.clone())));
    s.add(
        1,
        Change::Action {
            transition: "22".into(),
            name: "Ping".into(),
            form: Some(form),
        },
    );
    s.add(
        1,
        Change::AddComment {
            body: text("Comment"),
            to_customer: false,
            reply_to: None,
        },
    );
    let change = Change::EditComment {
        id: "7".into(),
        from: super::text("Old"),
        to: text("Changed"),
        to_customer: false,
    };
    s.add(1, change);
    s.add(new_id(), Change::Create(new_one(text("New"))));
    s.add(1, Change::LogTime(entry(text("Note"))));
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!(s.fake.writes().len(), 7);
    s.no_mark_was_sent();
}

#[test]
fn address_we_do_not_know() {
    for address in [
        "",
        "https://media.example/v2/00000000-0000-4000-8000-000000000000",
        "https://media.example/file/not-an-id/binary",
        "https://media.example/file/00000000-0000-4000-8000-00000000000g/binary",
    ] {
        let mut s = setup();
        s.fake.set_file_address(address);
        let mark = new_mark();
        let file = s.file("a.png", "a", Some(&mark));
        let body = doc(&[waits(&mark, "a.png")]);
        s.chain(
            1,
            vec![
                file,
                Change::AddComment {
                    body,
                    to_customer: false,
                    reply_to: None,
                },
            ],
        );
        s.send_all();
        assert!(s.edits().is_empty(), "{:?}", s.edits());
        assert_eq!(s.names(1), ["a.png"]);
        assert_eq!(s.comments_in_jira(), ["Old", "a.png"]);
    }
}

#[test]
fn address_when_jira_is_busy() {
    let mut s = setup();
    let mark = new_mark();
    let file = s.file("a.png", "a", Some(&mark));
    let body = doc(&[waits(&mark, "a.png")]);
    s.chain(
        1,
        vec![
            file,
            Change::AddComment {
                body,
                to_customer: false,
                reply_to: None,
            },
        ],
    );
    // The file is there, and its address can't be asked.
    s.fake.break_path(Some(("/attachment/content/", 503)));
    s.send_all();
    assert_eq!(s.states(), ["Waiting", "Waiting"]);
    s.fake.break_path(None);
    s.send_all_after(10);
    assert!(s.edits().is_empty(), "{:?}", s.edits());
    assert_eq!((s.names(1).len(), s.count(UPLOAD)), (1, 1));
    let comment = s.fake.get_item(1)["fields"]["comment"]["comments"][1]["body"].to_string();
    assert!(comment.contains(&s.media(1, "a.png")));
}

#[test]
fn dead_token_during_an_upload() {
    let mut s = setup();
    let file = s.file("a.txt", "a", None);
    s.add(1, file);
    s.send().unwrap();
    s.fake.set_token_valid(false);
    s.start_files();
    assert!(is_sign_in(s.send()));
    assert_eq!(s.states(), ["Waiting"]);
    s.fake.set_token_valid(true);
    s.send_all_after(200);
    assert!(s.edits().is_empty());
    assert_eq!(s.names(1), ["a.txt"]);
}

#[test]
fn names_never_in_debug() {
    let mut s = setup();
    let file = s.file("Made-up.txt", "a", Some("m"));
    s.add(1, file);
    s.add(1, from_jira("7", "Made-up too.txt"));
    let text = format!(
        "{:?} {:?}",
        s.edits(),
        FileFrom::Disk {
            path: "Made-up".into(),
            modified: Utc::now(),
        }
    );
    assert!(!text.contains("Made-up"), "{text}");
}

impl Setup {
    /// What the app does after someone adds a file from the disk.
    fn copy(&mut self, from: &FileFrom, size: u64) -> i64 {
        let bytes = from.read_to_keep(size).unwrap().unwrap();
        let kept = self.syncer.files.as_mut().unwrap().keep(&bytes).unwrap();
        self.syncer.store.file_is_kept(from, kept).unwrap();
        kept
    }

    /// A file that waits for a text with its mark.
    fn new_file(&mut self, name: &str, bytes: &str) -> String {
        let mark = new_mark();
        let file = NewFile {
            name: name.into(),
            size: bytes.len() as u64,
            from: FileFrom::Kept(self.keep(bytes)),
        };
        self.syncer.store.add_new_file(&mark, &file).unwrap();
        mark
    }
}

#[test]
fn new_file_goes_with_its_text() {
    let mut s = setup();
    let mark = s.new_file("a.png", "one");
    assert!(s.edits().is_empty());
    let body = doc(&[words("Look"), waits(&mark, "a.png")]);
    s.add(
        1,
        Change::AddComment {
            body: body.clone(),
            to_customer: false,
            reply_to: None,
        },
    );
    assert_eq!(s.shown_files(), ["a.png"]);
    // The same comment on another work item, which needs a file of its own.
    s.add(
        2,
        Change::AddComment {
            body,
            to_customer: false,
            reply_to: None,
        },
    );
    assert_eq!(s.edits().len(), 4);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.states());
    for item in [1, 2] {
        assert_eq!(s.names(item), ["a.png"]);
        let media = s.media(item, "a.png");
        let comments = s.fake.get_item(item)["fields"]["comment"].to_string();
        assert!(comments.contains(&media), "{comments}");
    }
    s.no_mark_was_sent();
}

#[test]
fn new_file_goes_with_a_new_work_item() {
    let mut s = setup();
    let mark = s.new_file("a.png", "one");
    let id = new_id();
    let text = doc(&[words("Look"), waits(&mark, "a.png")]);
    s.chain(id, vec![Change::Create(new_one(text))]);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.states());
    let text = s.description();
    assert!(text.contains("media of a.png"), "{text}");
    s.no_mark_was_sent();
}

#[test]
fn new_file_stays_with_a_draft() {
    let mut s = setup();
    let (used, lost) = (s.new_file("a.png", "one"), s.new_file("b.png", "two"));
    let draft = Draft::Document(doc(&[waits(&used, "a.png")]));
    let store = &mut s.syncer.store;
    store.set_draft(1, "comment", Some(&draft)).unwrap();
    s.start_files();
    let store = &s.syncer.store;
    assert_eq!(store.new_file(&used).unwrap().unwrap().name, "a.png");
    assert!(store.new_file(&lost).unwrap().is_none());
    assert_eq!(s.kept_files(), 1);
    s.syncer.store.set_setting(UPLOAD_LIMIT, "2").unwrap();
    let file = s.syncer.store.new_file(&used).unwrap().unwrap();
    let added = s.syncer.store.add_new_file("large", &file);
    assert!(matches!(added, Err(EditError::TooLarge(2))));
}

#[test]
fn original_can_go_once_it_is_kept() {
    let mut s = setup();
    let path = s.path.with_file_name("a.png");
    std::fs::write(&path, "one").unwrap();
    let (size, from) = FileFrom::on_disk(&path).unwrap();
    let file = NewFile {
        name: "a.png".into(),
        size,
        from: from.clone(),
    };
    s.syncer.store.add_new_file("mark", &file).unwrap();
    s.add(
        1,
        Change::AddFile {
            name: "a.png".into(),
            size,
            from: from.clone(),
            mark: None,
        },
    );
    let kept = s.copy(&from, size);
    std::fs::remove_file(&path).unwrap();
    assert!(from.read_to_keep(size).is_err());
    let file = s.syncer.store.new_file("mark").unwrap().unwrap();
    assert!(file.from == FileFrom::Kept(kept));
    s.send_all();
    assert_eq!(s.fake.files(1), [("a.png".into(), "one".into())]);
}

#[test]
fn original_can_go_during_the_upload() {
    let mut s = setup();
    let path = s.path.with_file_name("film.mp4");
    std::fs::write(&path, vec![b'a'; 12 << 20]).unwrap();
    let (size, from) = FileFrom::on_disk(&path).unwrap();
    s.fake.set_pace(Duration::from_millis(3));
    let change = Change::AddFile {
        name: "film.mp4".into(),
        size,
        from: from.clone(),
        mark: None,
    };
    s.add(1, change);
    s.send().unwrap();
    assert!(s.syncer.upload.is_some());
    s.copy(&from, size);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.states());
    assert_eq!(s.names(1), ["film.mp4"]);
    assert_eq!(s.kept_files(), 0);
}

#[test]
fn copy_stays_when_jira_refuses_the_file() {
    let mut s = setup();
    let path = s.path.with_file_name("a.txt");
    std::fs::write(&path, "one").unwrap();
    let (size, from) = FileFrom::on_disk(&path).unwrap();
    let change = Change::AddFile {
        name: "a.txt".into(),
        size,
        from: from.clone(),
        mark: None,
    };
    s.add(1, change);
    let old = s.edits()[0].clone();
    let kept = s.copy(&from, size);
    let reason = "No".to_string();
    let state = EditState::Refused { reason };
    s.syncer.store.stop_edit(&old, state).unwrap();
    let now = s.edits()[0].change.clone();
    assert!(matches!(now, Change::AddFile { from: FileFrom::Kept(id), .. } if id == kept));
}

#[test]
fn a_cut_picture_can_go_in_another_text() {
    for has_row in [true, false] {
        cut_and_paste(has_row);
    }
}

/// A clone adds the files of its pictures itself, and no text brings them along.
fn cut_and_paste(has_row: bool) {
    let mut s = setup();
    let mark = match has_row {
        true => s.new_file("a.png", "one"),
        false => new_mark(),
    };
    let with = doc(&[words("Look"), waits(&mark, "a.png")]);
    let without = doc(&[words("Look")]);
    let text = describe(Value::Null, with.clone());
    match has_row {
        true => s.add(1, text),
        false => {
            let file = s.file("a.png", "one", Some(&mark));
            s.chain(1, vec![file, text]);
        }
    }
    s.add(1, describe(Value::Null, without));
    assert!(s.shown_files().is_empty());
    s.add(
        1,
        Change::AddComment {
            body: with,
            to_customer: false,
            reply_to: None,
        },
    );
    assert_eq!(s.shown_files(), ["a.png"]);
    s.send_all();
    assert!(s.edits().is_empty(), "{:?}", s.states());
    let media = s.media(1, "a.png");
    let comments = s.fake.get_item(1)["fields"]["comment"].to_string();
    assert!(comments.contains(&media), "{comments}");
}

#[test]
fn progress_is_told() {
    let mut s = setup();
    let (events, told) = async_channel::unbounded();
    s.syncer.events = events;
    let file = s.file("a.txt", &"x".repeat(1 << 20), None);
    s.add(1, file);
    let id = s.edits()[0].id;
    s.send_all();
    let told: Vec<u8> = std::iter::from_fn(|| told.try_recv().ok())
        .filter_map(|event| match event {
            SyncEvent::Uploading { edit, percent } if edit == id => Some(percent),
            _ => None,
        })
        .collect();
    assert!(told.is_sorted() && told.len() > 3, "{told:?}");
    assert_eq!(told.last(), Some(&99));
}
