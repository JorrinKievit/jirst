//! Files that go along with a new work item.

use jirst_core::edits::mark_in;

use super::*;
use crate::{
    new_files,
    panel::tests::files::{added, copy_files, drop_on, hold, on_disk},
};

fn begin(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = start(cx);
    store(&mut app, |store| {
        let may = May {
            attach: true,
            ..may_create()
        };
        know(store, "1", story(), &may);
    });
    press(&mut app, "c");
    type_text(&mut app, "Boat");
    app
}

fn draft_files(app: &mut TestApp) -> Vec<String> {
    let shell = app.shell();
    app.cx.read(|cx| {
        let form = shell.read(cx).creating.clone().unwrap();
        form.read(cx).draft.files.clone()
    })
}

fn choose_file(app: &mut TestApp, path: std::path::PathBuf) {
    app.click("attach-new");
    app.cx.simulate_path_prompt_response(|_| Some(vec![path]));
    app.settle();
}

fn names(app: &mut TestApp) -> Vec<String> {
    added(app).into_iter().map(|it| it.1).collect()
}

#[gpui_kit::test]
fn files_of_a_new_one(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let paths = ["one.pdf", "two.pdf", "three.pdf"];
    let [one, two, three] = paths.map(|name| on_disk(&app, name, b"1"));
    choose_file(&mut app, one.clone());
    hold(&mut app, "create-item", std::slice::from_ref(&two));
    assert!(has_label(&mut app, "Drop to attach"));
    drop_on(&mut app, "create-item", std::slice::from_ref(&two));
    assert!(has_label(&mut app, "one.pdf, 1 B") && has_label(&mut app, "two.pdf, 1 B"));
    // A picture in the description.
    let png = include_bytes!("../../../assets/sample.png");
    let picture = on_disk(&app, "boat.png", png);
    app.click("edit-description");
    copy_files(&mut app, vec![picture]);
    press(&mut app, "secondary-v");
    app.settle();
    assert_eq!(draft_files(&mut app).len(), 2);
    assert!(edits(&mut app).is_empty());

    app.click("put-away");
    app.restart();
    let large = gpui_kit::size(px(1200.), px(1400.));
    app.cx.simulate_window_resize(app.handle, large);
    app.settle();
    assert!(is_on_screen(&mut app, "new-item-bar"));
    press(&mut app, "c");
    assert!(has_label(&mut app, "one.pdf, 1 B") && has_label(&mut app, "two.pdf, 1 B"));
    let second = draft_files(&mut app).remove(1);
    assert!(mark_in(&second).is_some());
    app.click(format!("remove-{second}"));
    assert_eq!(draft_files(&mut app).len(), 1);
    app.click("create-item");
    let (id, new) = new_ones(&mut app).remove(0);
    let mut all = added(&mut app);
    all.sort();
    let both = ["boat.png", "one.pdf"].map(|name| (id, name.to_string()));
    assert_eq!(all, both);
    // Jira gets the text with only the name first, because it has no picture yet.
    assert!(!new.fields["description"].to_string().contains("jirst:"));
    assert!(edits(&mut app)[0].change == Change::Create(new));

    // One that Jira refused has its files, and they can change.
    refuse(&mut app, "No");
    let create = edits(&mut app).remove(0);
    with(&mut app, |shell, window, cx| {
        shell.change_refused(&create, window, cx)
    });
    app.settle();
    let files = draft_files(&mut app);
    let [file] = &files[..] else {
        panic!("{files:?}")
    };
    assert!(new_files::is_waiting(file) && has_label(&mut app, "one.pdf, 1 B"));
    choose_file(&mut app, three);
    app.click(format!("remove-{file}"));
    app.click("create-item");
    assert!(!dialog(&mut app));
    let mut left = names(&mut app);
    left.sort();
    assert_eq!(left, ["boat.png", "three.pdf"]);
    assert!(
        edits(&mut app)
            .iter()
            .all(|it| it.state == EditState::Waiting)
    );
}

#[gpui_kit::test]
fn next_one_has_no_files(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let one = on_disk(&app, "one.pdf", b"1");
    choose_file(&mut app, one);
    app.click("another");
    app.click("create-item");
    assert!(draft_files(&mut app).is_empty());
    assert_eq!(names(&mut app), ["one.pdf"]);
    // Only a file is worth keeping too.
    let two = on_disk(&app, "two.pdf", b"2");
    choose_file(&mut app, two);
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "new-item-bar"));
}
