//! Putting macros in a page and setting them up, in the whole window.

use gpui_kit::{
    Bounds, ClipboardItem, ElementInputHandler, EntityInputHandler, Modifiers, TestAppContext,
    VisualTestContext,
    test::{TestEventExt, TestInput, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    adf,
    wiki::{Content, WikiEvent, macros::forms},
};
use serde_json::{Value, json};

use super::{
    edit::EditPage,
    page_tests::{
        click_id, content, go, heading, line, on_page, open, resize, settle, text, wiki, with,
    },
};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

const PAGE: u64 = 9;

fn makro(key: &str, params: &[(&str, &str)]) -> Value {
    let params = params
        .iter()
        .map(|(name, value)| (name.to_string(), json!({"value": value})));
    let params: serde_json::Map<String, Value> = params.collect();
    json!({"type": "extension", "attrs": {
        "extensionType": "com.atlassian.confluence.macro.core",
        "extensionKey": key,
        "parameters": {"macroParams": params, "macroMetadata": {"title": format!("The {key}")}}}})
}

fn excerpt(blocks: Vec<Value>) -> Value {
    let mut it = makro("excerpt", &[]);
    it["type"] = "bodiedExtension".into();
    it["content"] = blocks.into();
    it
}

/// Edits a page with this text, with the caret at the start of a block.
fn edit(app: &mut TestApp, blocks: Vec<Value>, block: usize) {
    wiki(app, |store| {
        store.put_content(&[content(PAGE, "With macros")]).unwrap();
        store
            .put_text(PAGE, &text("With macros", blocks, 1))
            .unwrap();
    });
    go(app, PAGE);
    press(app, "e");
    settle(app);
    in_text(app, |it, _, cx| it.stand_at(block, cx));
    settle(app);
}

fn in_page<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut EditPage, &mut gpui_kit::Window, &mut gpui_kit::Context<EditPage>) -> R,
) -> R {
    let editor = on_page(app, |page, _| page.editor.clone()).expect("the editor is open");
    let done = app.window(|window, cx| editor.update(cx, |it, cx| act(it, window, cx)));
    app.settle();
    done
}

fn in_text<R>(
    app: &mut TestApp,
    act: impl FnOnce(
        &mut crate::editor::RichText,
        &mut gpui_kit::Window,
        &mut gpui_kit::Context<crate::editor::RichText>,
    ) -> R,
) -> R {
    in_page(app, |page, window, cx| {
        page.text.update(cx, |it, cx| act(it, window, cx))
    })
}

fn doc(app: &mut TestApp) -> Value {
    in_text(app, |it, _, _| it.document().unwrap_or_default())
}

/// The macros in the text: what kind, and the settings that its form shows.
fn macros(app: &mut TestApp) -> Vec<(String, Value)> {
    fn find(node: &Value, all: &mut Vec<(String, Value)>) {
        if let Some(key) = node["attrs"]["extensionKey"].as_str() {
            let params = &node["attrs"]["parameters"]["macroParams"];
            all.push((key.into(), params.clone()));
        }
        for it in node["content"].as_array().into_iter().flatten() {
            find(it, all);
        }
    }
    let mut all = Vec::new();
    find(&doc(app), &mut all);
    all
}

fn has_form(app: &mut TestApp) -> bool {
    let is_open = in_page(app, |it, _, _| it.form.is_some());
    assert_eq!(is_on_screen(app, "macro-form"), is_open);
    is_open
}

fn in_the_text(app: &mut TestApp) -> bool {
    use gpui_kit::Focusable;
    in_page(app, |it, window, cx| {
        it.text.focus_handle(cx).is_focused(window)
    })
}

fn types(app: &mut TestApp, words: &str) {
    type_text(app, words);
    settle(app);
}

fn presses(app: &mut TestApp, keys: &str) {
    for key in keys.split(' ') {
        press(app, key);
    }
    settle(app);
}

#[gpui_kit::test]
fn from_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("Above"), line("")], 1);
    types(&mut app, "/anchor");
    presses(&mut app, "enter");
    assert!(has_form(&mut app));
    assert!(!in_the_text(&mut app), "the first field has the keyboard");
    // Nothing is filled in, and it says so.
    presses(&mut app, "enter");
    assert!(has_form(&mut app));
    assert!(has_label(&mut app, "Fill this in"));
    types(&mut app, "Costs");
    presses(&mut app, "enter");
    assert!(!has_form(&mut app));
    assert!(in_the_text(&mut app));
    let all = macros(&mut app);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].1[""]["value"], "Costs");
    // Putting it in and setting it up is one step.
    presses(&mut app, "secondary-z");
    assert!(macros(&mut app).is_empty());
    presses(&mut app, "secondary-shift-z");
    assert_eq!(macros(&mut app), all);
    presses(&mut app, "secondary-z secondary-z");
    // What was typed to find it is a step before that.
    assert_eq!(adf::plain(&doc(&mut app)).trim(), "Above /anchor");
}

/// Each macro of the list opens its form, and Cancel leaves the page as it was.
#[gpui_kit::test]
fn cancel_changes_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("Above"), line(""), line("Below")], 1);
    let before = doc(&mut app);
    for offer in forms::offers() {
        in_text(&mut app, |it, window, cx| {
            it.stand_at(1, cx);
            it.add_macro(&offer, None, window, cx);
        });
        let key = offer.about.key;
        assert!(has_form(&mut app), "{key}");
        assert_eq!(macros(&mut app)[0].0, key);
        press(&mut app, "escape");
        assert!(!has_form(&mut app), "{key}");
        assert!(in_the_text(&mut app), "{key}");
        assert_eq!(doc(&mut app), before, "{key}");
    }
}

#[gpui_kit::test]
fn cancel_of_one_that_was_there(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let own = [("maxLevel", "3"), ("mine", "stays")];
    edit(&mut app, vec![line("Above"), makro("toc", &own)], 0);
    let before = doc(&mut app);
    presses(&mut app, "down");
    presses(&mut app, "enter");
    assert!(is_on_screen(&mut app, "popup"));
    // The first button has the keyboard.
    presses(&mut app, "enter");
    assert!(has_form(&mut app));
    click_label(&mut app, "Include section numbers");
    settle(&mut app);
    let changed = macros(&mut app);
    assert_eq!(changed[0].1["outline"]["value"], "true");
    assert_eq!(changed[0].1["mine"]["value"], "stays");
    assert_eq!(changed[0].1["maxLevel"]["value"], "3");
    click_id(&mut app, "cancel-macro");
    settle(&mut app);
    assert_eq!(doc(&mut app), before);
    // The choices weren't lost either.
    presses(&mut app, "secondary-z");
    assert_eq!(macros(&mut app), changed);
}

#[gpui_kit::test]
fn typing_on_ends_the_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("Above"), makro("toc", &[])], 0);
    presses(&mut app, "down");
    in_page(&mut app, EditPage::set_up_here);
    assert!(has_form(&mut app));
    click_label(&mut app, "Include section numbers");
    settle(&mut app);
    in_text(&mut app, |it, window, cx| {
        use gpui_kit::Focusable;
        it.stand_at(0, cx);
        it.focus_handle(cx).focus(window, cx);
    });
    assert!(has_form(&mut app), "a look at the text doesn't close it");
    types(&mut app, "More ");
    assert!(!has_form(&mut app));
    assert_eq!(macros(&mut app)[0].1["outline"]["value"], "true");
    // Undo of what a form did closes it, because it shows something else then.
    in_text(&mut app, |it, _, cx| it.stand_at(0, cx));
    presses(&mut app, "down");
    in_page(&mut app, EditPage::set_up_here);
    click_label(&mut app, "Include section numbers");
    settle(&mut app);
    in_text(&mut app, |it, window, cx| {
        use gpui_kit::Focusable;
        it.focus_handle(cx).focus(window, cx);
    });
    presses(&mut app, "secondary-z");
    assert!(!has_form(&mut app));
    assert_eq!(macros(&mut app)[0].1["outline"]["value"], "true");
}

/// What was typed a moment ago is published too.
#[gpui_kit::test]
fn publishing_takes_the_last_letters(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("Above"), line("")], 1);
    types(&mut app, "/anchor");
    presses(&mut app, "enter");
    type_text(&mut app, "Costs");
    click_id(&mut app, "publish");
    settle(&mut app);
    assert!(on_page(&mut app, |page, _| page.editor.is_none()));
    let all = wiki(&mut app, |store| store.layers(PAGE).unwrap());
    assert!(all.last().unwrap().text.doc.to_string().contains("Costs"));
}

#[gpui_kit::test]
fn macro_in_a_macro(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![excerpt(vec![line("In it")]), line("Out")], 1);
    let keys = |app: &mut TestApp| -> Vec<&'static str> {
        in_text(app, |it, _, _| {
            it.macro_offers().iter().map(|it| it.about.key).collect()
        })
    };
    assert!(keys(&mut app).contains(&"excerpt"));
    presses(&mut app, "up");
    let inside = keys(&mut app);
    assert!(!inside.contains(&"excerpt") && !inside.contains(&"details"));
    assert!(inside.contains(&"toc"));
}

#[gpui_kit::test]
fn around_what_is_selected(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("One"), line("Two"), line("Out")], 0);
    let before = doc(&mut app);
    presses(&mut app, "shift-down shift-end");
    in_text(&mut app, |it, window, cx| it.open_macros(window, cx));
    assert!(is_on_screen(&mut app, "popup"));
    types(&mut app, "excerpt");
    presses(&mut app, "enter");
    assert!(has_form(&mut app));
    let now = doc(&mut app);
    let body = &now["content"][0]["content"];
    assert_eq!(
        adf::plain(&json!({"type": "doc", "content": body})).trim(),
        "One Two"
    );
    // Cancel takes the frame away, and never the text.
    presses(&mut app, "escape");
    assert_eq!(doc(&mut app), before);
}

/// Buttons in the title of a macro with text.
#[gpui_kit::test]
fn take_out_copy_and_delete(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let blocks = vec![excerpt(vec![line("In it")]), line("Out")];
    edit(&mut app, blocks, 0);
    click_label(&mut app, "Copy: Excerpt");
    settle(&mut app);
    in_text(&mut app, |it, _, cx| it.stand_at(1, cx));
    presses(&mut app, "end enter");
    presses(&mut app, "secondary-v");
    assert_eq!(macros(&mut app).len(), 2);
    assert_eq!(adf::plain(&doc(&mut app)).matches("In it").count(), 2);
    presses(&mut app, "secondary-z secondary-z");
    in_text(&mut app, |it, _, cx| it.stand_at(0, cx));
    settle(&mut app);
    click_label(&mut app, "Take the text out of the macro: Excerpt");
    settle(&mut app);
    assert!(macros(&mut app).is_empty());
    assert!(adf::plain(&doc(&mut app)).contains("In it"));
    presses(&mut app, "secondary-z");
    assert_eq!(macros(&mut app).len(), 1);
    click_label(&mut app, "Delete: Excerpt");
    settle(&mut app);
    assert_eq!(adf::plain(&doc(&mut app)).trim(), "Out");
}

/// The macro shows what it does, also before anything is published.
#[gpui_kit::test]
fn shows_what_it_does(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let below = |id, title| Content {
            parent: Some(PAGE),
            ..content(id, title)
        };
        let both = [below(20, "First"), below(21, "Second")];
        store.put_content(&both).unwrap();
    });
    edit(&mut app, vec![line("Above"), line("")], 1);
    types(&mut app, "/child");
    presses(&mut app, "enter");
    assert_eq!(macros(&mut app)[0].0, "children");
    assert!(has_label(&mut app, "Pages below this one, 2 items"));
    click_id(&mut app, "edit-macro-first");
    types(&mut app, "1");
    // First the form waits for more letters, then the macro.
    for _ in 0..2 {
        app.wait(std::time::Duration::from_secs(1));
        settle(&mut app);
    }
    assert_eq!(macros(&mut app)[0].1["first"]["value"], "1");
    assert!(has_label(
        &mut app,
        "Pages below this one, 1 item, and there are more"
    ));
}

/// Jirst doesn't know its settings.
#[gpui_kit::test]
fn macro_of_an_app(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let theirs = makro("their-thing", &[("a", "b")]);
    edit(&mut app, vec![line("Above"), theirs], 0);
    presses(&mut app, "down");
    presses(&mut app, "enter");
    assert!(has_label(&mut app, "Set up in browser: The their-thing"));
    assert!(!has_label(&mut app, "Set up: The their-thing"));
    presses(&mut app, "escape");
    assert!(in_the_text(&mut app));
    assert_eq!(macros(&mut app)[0].1["a"]["value"], "b");
}

const VIDEO: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";

fn paste(app: &mut TestApp, words: &str) {
    app.window(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(words.into())));
    presses(app, "secondary-v");
}

#[gpui_kit::test]
fn address_becomes_a_video(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line(""), line("")], 0);
    paste(&mut app, VIDEO);
    assert!(is_on_screen(&mut app, "shows-note"));
    assert!(macros(&mut app).is_empty(), "it asks first");
    presses(&mut app, "tab enter");
    let all = macros(&mut app);
    assert_eq!(all[0].0, "widget");
    assert_eq!(all[0].1["url"]["value"], VIDEO);
    assert!(!adf::plain(&doc(&mut app)).contains("youtube"));
    presses(&mut app, "secondary-z");
    assert!(macros(&mut app).is_empty());
    assert!(doc(&mut app).to_string().contains(VIDEO), "a link again");

    // The next one doesn't ask.
    in_text(&mut app, |it, _, cx| it.stand_at(1, cx));
    paste(&mut app, VIDEO);
    assert!(!is_on_screen(&mut app, "popup"));
    assert_eq!(macros(&mut app).len(), 1);
}

#[gpui_kit::test]
fn address_stays_a_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line(""), line(""), line("See ")], 0);
    paste(&mut app, VIDEO);
    click_id(&mut app, "keep-link");
    settle(&mut app);
    assert!(in_the_text(&mut app));
    in_text(&mut app, |it, _, cx| it.stand_at(1, cx));
    paste(&mut app, VIDEO);
    assert!(!is_on_screen(&mut app, "shows-note"));
    // In a sentence it is a link, whatever was chosen.
    in_text(&mut app, |it, _, cx| it.stand_at(2, cx));
    presses(&mut app, "end");
    paste(&mut app, "https://vimeo.com/76979871");
    assert!(!is_on_screen(&mut app, "shows-note"));
    assert!(macros(&mut app).is_empty());
}

#[gpui_kit::test]
fn what_is_wrong(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("Above"), makro("toc", &[])], 0);
    presses(&mut app, "down");
    in_page(&mut app, EditPage::set_up_here);
    click_id(&mut app, "edit-macro-minLevel");
    types(&mut app, "9");
    app.wait(std::time::Duration::from_secs(1));
    settle(&mut app);
    assert!(macros(&mut app)[0].1.get("minLevel").is_none());
    presses(&mut app, "enter");
    assert!(has_form(&mut app), "it stays open with what is wrong");
}

/// The macro shows next to its form, or above it.
#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let headings = ["One", "Two", "Three", "Four"].map(heading).to_vec();
    let blocks = [vec![line("Above"), makro("toc", &[])], headings].concat();
    edit(&mut app, blocks, 0);
    presses(&mut app, "down");
    for (width, is_beside) in [(1280., true), (720., false), (900., false), (1400., true)] {
        resize(&mut app, width, 640.);
        settle(&mut app);
        if !has_form(&mut app) {
            in_page(&mut app, EditPage::set_up_here);
        }
        let (page, form, done) = app.window(|window, _| {
            let find = |id: &'static str| window.find(id).bounds();
            (find("edit-page"), find("macro-form"), find("macro-done"))
        });
        assert_eq!(
            form.left() > page.left() + gpui_kit::px(200.),
            is_beside,
            "{width}"
        );
        let at_the_edge =
            |it: gpui_kit::Pixels| (it - gpui_kit::px(width)).abs() < gpui_kit::px(2.);
        assert!(at_the_edge(form.right()), "{width} {form:?}");
        assert!(done.bottom() <= page.bottom(), "{width}");
    }
}

/// Opens the form of the macro in the second block, below a line.
fn form_of(app: &mut TestApp, one: Value) {
    edit(app, vec![line("Above"), one, line("Below")], 0);
    presses(app, "down");
    in_page(app, EditPage::set_up_here);
    settle(app);
    assert!(has_form(app));
}

/// Confluence stores 0 for a number that nobody chose.
#[gpui_kit::test]
fn numbers_that_nobody_chose(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let own = [("all", "true"), ("depth", "0"), ("first", "0")];
    form_of(&mut app, makro("children", &own));
    click_label(&mut app, "Reverse order");
    settle(&mut app);
    presses(&mut app, "enter");
    assert!(!has_form(&mut app));
    let all = &macros(&mut app)[0].1;
    assert_eq!(all["reverse"]["value"], "true");
    assert_eq!(
        (&all["all"]["value"], &all["depth"]["value"]),
        (&json!("true"), &json!("0"))
    );
}

/// A choice that takes out another one also empties the field of that one.
#[gpui_kit::test]
fn one_choice_or_the_other(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("children", &[("depth", "2")]));
    click_label(&mut app, "Show all levels");
    settle(&mut app);
    let all = macros(&mut app)[0].1.clone();
    assert_eq!(all, json!({"all": {"value": "true"}}));
    click_id(&mut app, "edit-macro-depth");
    types(&mut app, "3");
    presses(&mut app, "enter");
    let all = macros(&mut app)[0].1.clone();
    assert_eq!(all, json!({"depth": {"value": "3"}}), "the field was empty");
    // The last choice counts, also right after a letter.
    in_page(&mut app, EditPage::set_up_here);
    click_id(&mut app, "edit-macro-depth");
    presses(&mut app, "secondary-a backspace");
    app.wait(std::time::Duration::from_secs(1));
    type_text(&mut app, "4");
    app.window(|window, cx| {
        let to = window.find_by_label("Show all levels").bounds().center();
        window.pointer_down(to, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(to, gpui_kit::MouseButton::Left, cx);
    });
    settle(&mut app);
    let all = macros(&mut app)[0].1.clone();
    assert_eq!(all, json!({"all": {"value": "true"}}));
}

/// One work item stays one while someone types another key, also with the field empty for a moment.
#[gpui_kit::test]
fn another_work_item(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("jira", &[("key", "HR-1")]));
    click_id(&mut app, "edit-macro-key");
    presses(&mut app, "secondary-a backspace");
    app.wait(std::time::Duration::from_secs(1));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "edit-macro-key"));
    assert!(!is_on_screen(&mut app, "edit-macro-jqlQuery"));
    // Also after closing it like that.
    in_page(&mut app, EditPage::end_form);
    in_page(&mut app, EditPage::set_up_here);
    settle(&mut app);
    click_id(&mut app, "edit-macro-key");
    types(&mut app, "HR-2");
    presses(&mut app, "enter");
    assert!(!has_form(&mut app));
    assert_eq!(macros(&mut app)[0].1["key"]["value"], "HR-2");
}

/// "Filter by label" of long ago has no query, and doesn't lose its labels.
#[gpui_kit::test]
fn labels_of_long_ago(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let own = [("labels", "vat"), ("spaces", "HR")];
    form_of(&mut app, makro("contentbylabel", &own));
    presses(&mut app, "enter");
    assert!(!has_form(&mut app), "nothing is missing");
    assert_eq!(macros(&mut app)[0].1["labels"]["value"], "vat");
    in_page(&mut app, EditPage::set_up_here);
    settle(&mut app);
    let form = in_page(&mut app, |it, _, _| it.form.as_ref().unwrap().0.clone());
    app.window(|window, cx| {
        let kind = jirst_core::query::Choice {
            name: "Page".into(),
            ids: vec!["page".into()],
        };
        let new = jirst_core::query::FieldFilter {
            field: "type".into(),
            test: jirst_core::query::Test::Any(vec![Some(kind)]),
        };
        form.update(cx, |it, cx| it.choose_condition(new, window, cx));
    });
    settle(&mut app);
    let all = macros(&mut app)[0].1.clone();
    let cql = "label = \"vat\" and space = \"HR\" and type = \"page\"";
    assert_eq!(all, json!({"cql": {"value": cql}}));
}

/// Choosing in a list with the keyboard.
#[gpui_kit::test]
fn choice_in_a_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("toc", &[]));
    presses(&mut app, "enter");
    types(&mut app, "horiz");
    presses(&mut app, "enter");
    assert!(has_form(&mut app), "that Enter was for the list");
    assert_eq!(macros(&mut app)[0].1["type"]["value"], "flat");
}

/// A page and labels, from the copy.
#[gpui_kit::test]
fn names_from_the_copy(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("children", &[]));
    presses(&mut app, "enter");
    types(&mut app, "long page");
    presses(&mut app, "enter");
    assert_eq!(macros(&mut app)[0].1["page"]["value"], "HR:Long page");
}

#[gpui_kit::test]
fn labels_in_a_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("content-report-table", &[]));
    presses(&mut app, "enter");
    types(&mut app, "vat");
    presses(&mut app, "enter");
    assert_eq!(macros(&mut app)[0].1["labels"]["value"], "vat");
}

/// Tab goes from the text to what is next to it, and never in a macro that is only drawn.
#[gpui_kit::test]
fn tab_passes_the_macros(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all = ["pagetree", "livesearch", "children"].map(|key| makro(key, &[]));
    let blocks = [vec![line("Above")], all.to_vec(), vec![line("Below")]].concat();
    edit(&mut app, blocks, 0);
    // Only a window in front is told where the focus goes.
    app.window(|window, _| window.activate_window());
    settle(&mut app);
    // At the start of a text Tab is a step from the edge.
    presses(&mut app, "end");
    for (key, shift) in [("tab", false), ("shift-tab", true)] {
        // A keyboard tells of Shift apart from the key.
        let held = Modifiers {
            shift,
            ..Default::default()
        };
        VisualTestContext::from_window(app.handle, app.cx).simulate_modifiers_change(held);
        // All the way round, until it is back in the text.
        let mut steps = 0;
        loop {
            presses(&mut app, key);
            let is_in = in_text(&mut app, |it, window, cx| it.is_in_macro(window, cx));
            assert!(!is_in, "{key}");
            steps += 1;
            assert!(steps < 100, "{key} never comes back");
            if in_the_text(&mut app) {
                break;
            }
        }
        assert!(steps > 1, "{key} stays in the text");
    }
}

/// Publishing without closing the editor leaves the keyboard in the text.
#[gpui_kit::test]
fn keyboard_after_the_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("toc", &[]));
    in_page(&mut app, |it, window, cx| {
        let how = super::edit::How {
            stays: true,
            ..Default::default()
        };
        it.publish(how, window, cx);
    });
    settle(&mut app);
    assert!(!has_form(&mut app));
    assert!(in_the_text(&mut app));
}

/// The preview has what was typed in the form a moment ago.
#[gpui_kit::test]
fn preview_takes_the_last_letters(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("toc", &[]));
    app.wait(std::time::Duration::from_secs(2));
    settle(&mut app);
    click_id(&mut app, "edit-macro-minLevel");
    type_text(&mut app, "2");
    in_page(&mut app, EditPage::show_preview);
    settle(&mut app);
    assert_eq!(macros(&mut app)[0].1["minLevel"]["value"], "2");
    let shows = in_page(&mut app, |it, _, _| {
        matches!(it.shows, super::edit::Shows::Preview(_))
    });
    assert!(shows);
}

/// What can't be is said, also when the form closes before that.
#[gpui_kit::test]
fn wrong_and_gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("toc", &[]));
    click_id(&mut app, "edit-macro-minLevel");
    type_text(&mut app, "abc");
    in_page(&mut app, EditPage::end_form);
    settle(&mut app);
    let why = "“Include heading levels from” of Table of contents wasn't changed. Use a whole \
        number above 0.";
    assert!(has_label(&mut app, why));
}

/// An address in code is code, also when others become a video.
#[gpui_kit::test]
fn address_in_code(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line(""), json!({"type": "codeBlock"})], 0);
    paste(&mut app, VIDEO);
    presses(&mut app, "tab enter");
    assert_eq!(macros(&mut app).len(), 1);
    in_text(&mut app, |it, _, cx| it.stand_at(1, cx));
    paste(&mut app, VIDEO);
    assert_eq!(macros(&mut app).len(), 1);
    assert_eq!(doc(&mut app)["content"][1]["type"], "codeBlock");
}

/// Confluence gives some macros back in a line of their own.
#[gpui_kit::test]
fn macro_alone_in_a_line(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let mut video = makro("widget", &[("url", VIDEO)]);
    video["type"] = "inlineExtension".into();
    let alone = json!({"type": "paragraph", "content": [video]});
    edit(&mut app, vec![line("Above"), alone], 0);
    app.window(|window, cx| {
        let shown = window.find_by_label("What the macro shows");
        let to = shown.bounds().center();
        window.pointer_down(to, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(to, gpui_kit::MouseButton::Left, cx);
    });
    settle(&mut app);
    click_label(&mut app, "Show as a link: Video or post");
    settle(&mut app);
    assert!(macros(&mut app).is_empty());
    assert!(doc(&mut app).to_string().contains(VIDEO));
    presses(&mut app, "secondary-z");
    assert_eq!(macros(&mut app).len(), 1, "one step");
}

/// The form of a table of contents with a letter that was typed just now.
fn with_a_letter(app: &mut TestApp) {
    form_of(app, makro("toc", &[]));
    app.wait(std::time::Duration::from_secs(2));
    settle(app);
    click_id(app, "edit-macro-minLevel");
    type_text(app, "2");
}

fn min_level(doc: &Value) -> Value {
    doc["content"][1]["attrs"]["parameters"]["macroParams"]["minLevel"]["value"].clone()
}

fn draft(app: &mut TestApp) -> Value {
    let mut doc = Value::Null;
    wiki(app, |store| {
        let layers = store.layers(PAGE).unwrap();
        doc = layers.first().map_or(Value::Null, |it| it.text.doc.clone());
    });
    doc
}

#[gpui_kit::test]
fn letters_when_jirst_stops(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with_a_letter(&mut app);
    with(&mut app, |shell, _, cx| shell.save_open_pages(cx));
    assert_eq!(min_level(&draft(&mut app)), "2");
}

#[gpui_kit::test]
fn letters_after_discard_and_undo(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with_a_letter(&mut app);
    in_page(&mut app, EditPage::discard);
    settle(&mut app);
    assert_eq!(draft(&mut app), Value::Null);
    // It slides in.
    app.wait(std::time::Duration::from_secs(2));
    click_id(&mut app, "undo-discard");
    settle(&mut app);
    assert_eq!(min_level(&draft(&mut app)), "2");
}

#[gpui_kit::test]
fn letters_after_close(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with_a_letter(&mut app);
    in_page(&mut app, EditPage::close);
    settle(&mut app);
    assert!(on_page(&mut app, |page, _| page.editor.is_none()));
    assert_eq!(min_level(&draft(&mut app)), "2");
}

#[gpui_kit::test]
fn letters_in_my_changes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with_a_letter(&mut app);
    in_page(&mut app, EditPage::show_my_changes);
    settle(&mut app);
    assert_eq!(min_level(&doc(&mut app)), "2");
    let shows = in_page(&mut app, |it, _, _| it.comparison().is_some());
    assert!(shows, "there is a difference");
}

#[gpui_kit::test]
fn letters_before_going_on_in_the_text(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with_a_letter(&mut app);
    in_text(&mut app, |it, window, cx| {
        use gpui_kit::Focusable;
        it.stand_at(0, cx);
        it.focus_handle(cx).focus(window, cx);
    });
    type_text(&mut app, "More ");
    settle(&mut app);
    assert!(!has_form(&mut app));
    let all = doc(&mut app);
    assert_eq!(min_level(&all), "2");
    assert!(adf::plain(&all).starts_with("More Above"));
}

/// Someone who is still typing isn't told yet.
#[gpui_kit::test]
fn wrong_after_a_moment(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with_a_letter(&mut app);
    type_text(&mut app, "x");
    assert!(!has_label(&mut app, "Use a whole number above 0"));
    app.wait(std::time::Duration::from_millis(500));
    settle(&mut app);
    assert!(has_label(&mut app, "Use a whole number above 0"));
    assert_eq!(macros(&mut app)[0].1["minLevel"]["value"], "2");
}

#[gpui_kit::test]
fn names_that_come_late(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(
        &mut app,
        vec![line("Above"), makro("children", &[]), line("Below")],
        0,
    );
    presses(&mut app, "down");
    let hears = |app: &mut TestApp, event: WikiEvent| {
        with(app, |shell, _, cx| {
            shell.wiki.finder.update(cx, |it, cx| it.hear(&event, cx));
        });
    };
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    hears(
        &mut app,
        WikiEvent::Unreadable {
            loses_drafts: false,
        },
    );
    in_page(&mut app, EditPage::set_up_here);
    settle(&mut app);
    assert!(is_on_screen(&mut app, "macro-form"));
    assert!(!is_on_screen(&mut app, "macro-form-waits"));
    assert!(is_on_screen(&mut app, "no-names"));
    // Someone goes back to the text, and then it can be read.
    in_text(&mut app, |it, window, cx| {
        use gpui_kit::Focusable;
        it.focus_handle(cx).focus(window, cx);
    });
    with(&mut app, |shell, _, _| shell.wiki.copy.open_again());
    hears(&mut app, WikiEvent::Spaces);
    app.wait(std::time::Duration::from_secs(3));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "no-names"));
    assert!(in_the_text(&mut app), "the names don't take the keyboard");
    click_id(&mut app, "edit-macro-page");
    types(&mut app, "long page");
    presses(&mut app, "enter");
    assert_eq!(macros(&mut app)[0].1["page"]["value"], "HR:Long page");
}

/// An old macro with something that its form can't say.
#[gpui_kit::test]
fn only_in_the_browser(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let own = [("labels", "vat"), ("spaces", "@favourite")];
    edit(
        &mut app,
        vec![line("Above"), makro("contentbylabel", &own)],
        0,
    );
    presses(&mut app, "down");
    in_page(&mut app, EditPage::set_up_here);
    settle(&mut app);
    assert!(!has_form(&mut app));
    let why = "Filter by label can only be set up in the browser";
    assert!(has_label(&mut app, why));
}

/// What was chosen before stays when this Jirst can't read it.
#[gpui_kit::test]
fn sites_that_cant_be_read(cx: &mut TestAppContext) {
    const SHOWN: &str = "app.wiki_shown_addresses";
    let mut app = open(cx);
    edit(&mut app, vec![line("")], 0);
    app.window(|_, cx| {
        let copy = crate::editor::templates::copy(cx).unwrap();
        let mut store = copy.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store.set_setting(SHOWN, "[of a newer Jirst]").unwrap();
    });
    paste(&mut app, VIDEO);
    click_id(&mut app, "keep-link");
    settle(&mut app);
    let stored = app.window(|_, cx| {
        let copy = crate::editor::templates::copy(cx).unwrap();
        let store = copy.store.borrow();
        store.as_ref().unwrap().setting(SHOWN).unwrap()
    });
    assert_eq!(stored.as_deref(), Some("[of a newer Jirst]"));
}

/// On Windows an input method gives its text only after the press.
#[gpui_kit::test]
fn press_while_composing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let mut video = makro("widget", &[("url", VIDEO)]);
    video["type"] = "inlineExtension".into();
    let alone = json!({"type": "paragraph", "content": [video]});
    edit(&mut app, vec![line("Above"), alone], 0);
    let text = in_page(&mut app, |it, _, _| it.text.clone());
    app.window(|window, cx| {
        let to = window
            .find_by_label("What the macro shows")
            .bounds()
            .center();
        text.update(cx, |it, _| it.waits_for_input_method());
        let handler = || ElementInputHandler::new(Bounds::default(), text.clone());
        TestInput::new(handler(), window).compose_text(None, "に", None, cx);
        window.pointer_down(to, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(to, gpui_kit::MouseButton::Left, cx);
        assert!(!text.update(cx, |it, cx| it.accepts_text_input(window, cx)));
        TestInput::new(handler(), window).commit_text("日", cx);
    });
    settle(&mut app);
    assert_eq!(macros(&mut app).len(), 1);
    let words = adf::plain(&doc(&mut app));
    assert_eq!(words.matches('日').count(), 1, "{words}");
    assert!(!words.contains('に'));
    assert!(in_text(&mut app, |it, _, _| it.selected_macro().is_some()));
}

/// Each width can be tried without opening the buttons again.
#[gpui_kit::test]
fn widths(cx: &mut TestAppContext) {
    let mut app = open(cx);
    edit(&mut app, vec![line("Above"), makro("toc", &[])], 0);
    presses(&mut app, "down");
    presses(&mut app, "enter");
    for (label, layout) in [("Wide", "wide"), ("Full width", "full-width")] {
        click_label(&mut app, &format!("{label}: Table of contents"));
        settle(&mut app);
        assert_eq!(doc(&mut app)["content"][1]["attrs"]["layout"], layout);
    }
}

/// Headings in a block that can't be edited here count for the address too.
#[gpui_kit::test]
fn link_to_a_heading_below_a_synced_block(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let synced = json!({"type": "bodiedSyncBlock", "attrs": {"localId": "a", "resourceId": "b"},
        "content": [heading("Inside")]});
    let blocks = vec![synced, heading("Plan"), line("one")];
    edit(&mut app, blocks, 2);
    // Turn into, Insert below, Copy, Duplicate, Copy link.
    presses(&mut app, "secondary-shift-h down down down down down enter");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    let copied = copied.unwrap_or_default();
    assert!(copied.ends_with("#Plan"), "{copied}");
}

/// A template of a block has the panel around the words.
#[gpui_kit::test]
fn template_of_a_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let panel = json!({"type": "panel", "attrs": {"panelType": "info"}, "content": [line("a")]});
    edit(&mut app, vec![line("Above"), panel], 1);
    presses(
        &mut app,
        "secondary-shift-h down down down down down down enter",
    );
    types(&mut app, "Mine");
    presses(&mut app, "enter");
    let own = app.window(|_, cx| crate::editor::templates::own(cx).unwrap());
    let mine = own.iter().find(|it| it.name == "Mine").expect("it is kept");
    assert_eq!(mine.document["content"][0]["type"], "panel");
}

/// Spaces and pages of a task report, which Confluence wants as keys and ids.
#[gpui_kit::test]
fn places_of_a_task_report(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("tasks-report-macro", &[]));
    presses(&mut app, "enter");
    types(&mut app, "people");
    presses(&mut app, "enter");
    assert_eq!(macros(&mut app)[0].1["spaces"]["value"], "HR");
    let places = &macros(&mut app)[0].1["spaceAndPage"]["value"];
    assert_eq!(places, "space:HR");
}

#[gpui_kit::test]
fn task_report_of_a_page_that_is_gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    form_of(&mut app, makro("tasks-report-macro", &[("pages", "2,999")]));
    let chosen = "Pages: Long page, A page that isn't here (999)";
    assert!(has_label(&mut app, chosen));
    assert_eq!(macros(&mut app)[0].1["pages"]["value"], "2,999");
}
