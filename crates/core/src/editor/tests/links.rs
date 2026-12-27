//! Pictures, files and links on a page of Confluence.

use super::super::{LinkAs, NewMedia, OnMedia, Stands};
use super::*;
use crate::adf::{Align, Border};

const PAGE: &str = "https://x.atlassian.net/wiki/spaces/A/pages/12";

fn file(name: &str, size: Option<(u32, u32)>) -> NewMedia {
    NewMedia {
        id: format!("jirst:{name}"),
        collection: "contentId-1".into(),
        name: name.into(),
        size,
    }
}

fn red() -> NewMedia {
    file("red.png", Some((40, 20)))
}

/// One step, that Confluence takes, and that can go back and forth.
#[track_caller]
fn one_step(editor: &mut Editor, start: &str) {
    schema::check(&editor.as_document(&editor.nodes));
    let end = show_nodes(&editor.nodes, None);
    assert!(editor.undo());
    assert_eq!(show_nodes(&editor.nodes, None), start);
    assert!(!editor.undo() && editor.redo());
    assert_eq!(show_nodes(&editor.nodes, None), end);
}

fn plain(editor: &Editor) -> String {
    show_nodes(&editor.nodes, None)
}

fn put(before: &str, url: &str, how: LinkAs, words: &str) -> (Editor, Result<(), Refused>) {
    let mut editor = editor(before);
    let over = editor.selection();
    let result = editor.put_link(over, url, how, words);
    (editor, result)
}

fn raw(editor: &Editor) -> Value {
    editor.as_document(&editor.nodes)["content"].clone()
}

#[test]
fn files_come_as_blocks_in_one_step() {
    let mut editor = editor("p(one| two)");
    let at = editor.selection().head;
    editor
        .insert_media(at, &[red(), file("a.pdf", None)])
        .unwrap();
    let shown = plain(&editor);
    assert!(
        shown.starts_with("p(one) mediaSingle() mediaGroup()"),
        "{shown}"
    );
    assert_eq!(raw(&editor)[1]["content"][0]["attrs"]["width"], 40);
    one_step(&mut editor, "p(one two)");
}

#[test]
fn a_late_file_does_not_move_someone_who_typed_on() {
    let mut editor = editor("p(one) p(two|)");
    let at = Spot {
        text: editor.nodes[0].key(),
        at: 1,
    };
    editor.insert_media(at, &[red()]).unwrap();
    assert_eq!(show(&editor), "p(one) mediaSingle() p(two|)");
}

#[test]
fn the_block_for_a_file_is_gone() {
    let mut editor = editor("p(one|)");
    let at = Spot { text: 0, at: 9 };
    editor.insert_media(at, &[red()]).unwrap();
    assert!(plain(&editor).starts_with("p(one) mediaSingle()"));
}

#[test]
fn a_picture_changes() {
    let mut editor = editor("p(one|)");
    editor
        .insert_media(editor.selection().head, &[red()])
        .unwrap();
    let at = Spot {
        text: editor.nodes[1].key(),
        at: 0,
    };
    let border = Border {
        size: 2.,
        colour: "#091e4224".into(),
    };
    for change in [
        OnMedia::Align(Align::WrapStart),
        OnMedia::Border(Some(border.clone())),
        OnMedia::Alt("A red box".into()),
        OnMedia::Link(Some(PAGE.into())),
        OnMedia::Caption(vec![json!({"type": "text", "text": "Red"})]),
    ] {
        assert_eq!(editor.change_media(at, change), Ok(at));
        schema::check(&editor.as_document(&editor.nodes));
    }
    let now = editor.media_at(at).unwrap();
    assert_eq!(now.stands, Stands::Picture);
    assert_eq!(now.caption.len(), 1);
    let node = &raw(&editor)[1];
    assert_eq!(node["attrs"]["layout"], "wrap-left");
    assert_eq!(node["content"][0]["attrs"]["alt"], "A red box");
    assert_eq!(node["content"][0]["marks"].as_array().unwrap().len(), 2);
    // What someone wrote about the old one goes, what it looks like stays.
    let blue = file("blue.png", Some((10, 10)));
    editor.change_media(at, OnMedia::File(blue)).unwrap();
    let node = &raw(&editor)[1];
    assert_eq!(node["content"][0]["attrs"]["alt"], "blue.png");
    assert_eq!(node["content"][0]["marks"].as_array().unwrap().len(), 2);
    assert_eq!(node["content"][1]["type"], "caption");
    let bad = OnMedia::Link(Some("javascript:alert(1)".into()));
    assert_eq!(editor.change_media(at, bad), Err(Refused::NotAllowed));
}

#[test]
fn a_picture_goes_between_the_words_and_back() {
    let mut editor = editor("p(one|)");
    editor
        .insert_media(editor.selection().head, &[red()])
        .unwrap();
    let at = Spot {
        text: editor.nodes[1].key(),
        at: 0,
    };
    let caption = vec![json!({"type": "text", "text": "Red"})];
    editor.change_media(at, OnMedia::Caption(caption)).unwrap();
    let at = editor.change_media(at, OnMedia::InLine(true)).unwrap();
    assert!(
        plain(&editor).starts_with("p(one) p(? Red)"),
        "{}",
        plain(&editor)
    );
    assert_eq!(editor.media_at(at).unwrap().stands, Stands::InLine);
    schema::check(&editor.as_document(&editor.nodes));
    let at = editor.change_media(at, OnMedia::Block(true)).unwrap();
    assert_eq!(editor.media_at(at).unwrap().stands, Stands::Picture);
    schema::check(&editor.as_document(&editor.nodes));
}

#[test]
fn files_in_one_block_come_apart() {
    let mut editor = editor("p(one|)");
    let files = json!({"type": "mediaGroup", "content": [
        {"type": "media", "attrs": {"type": "file", "id": "a", "collection": "c"}},
        {"type": "media", "attrs": {"type": "file", "id": "b", "collection": "c"}},
    ]});
    editor.nodes.push(Node::whole(files));
    let at = Spot {
        text: editor.nodes[1].key(),
        at: 0,
    };
    let alt = OnMedia::Alt("x".into());
    assert_eq!(editor.change_media(at, alt), Err(Refused::NotAllowed));
    let first = editor.change_media(at, OnMedia::Apart).unwrap();
    assert_eq!(plain(&editor), "p(one) mediaGroup() mediaGroup()");
    assert_eq!(editor.media_at(first).unwrap().stands, Stands::Tile(1));
}

#[test]
fn a_link_shows_in_four_ways() {
    let (mut editor, done) = put("p(see ^this| now)", PAGE, LinkAs::Words, "that");
    assert_eq!(done, Ok(()));
    assert_eq!(show(&editor), "p(see <a:that>| now)");
    one_step(&mut editor, "p(see this now)");
    let (mut editor, _) = put("p(see ^this| now)", PAGE, LinkAs::Title, "");
    assert_eq!(plain(&editor), "p(see ? now)");
    one_step(&mut editor, "p(see this now)");
    for (how, name) in [(LinkAs::Card, "blockCard"), (LinkAs::Embed, "embedCard")] {
        let (mut editor, _) = put("p(see ^this|)", PAGE, how, "");
        assert!(plain(&editor).contains(name), "{}", plain(&editor));
        let key = editor.nodes.iter().find(|it| it.name() == name).unwrap();
        assert_eq!(editor.card_at(key.key()), Some((PAGE.into(), how)));
        one_step(&mut editor, "p(see this)");
    }
}

#[test]
fn the_same_words_keep_their_marks() {
    let (editor, _) = put("p(^a <b:bold> word|)", PAGE, LinkAs::Words, "a bold word");
    assert_eq!(plain(&editor), "p(<a:a ><a:<b:bold>><a: word>)");
}

#[test]
fn a_link_over_blocks_and_to_a_place_on_the_page() {
    let (editor, done) = put("p(^one) p(two|)", "#A heading", LinkAs::Words, "");
    assert_eq!(done, Ok(()));
    assert_eq!(plain(&editor), "p(<a:one>) p(<a:two>)");
    let (_, done) = put("p(^one) p(two|)", PAGE, LinkAs::Card, "");
    assert_eq!(done, Err(Refused::NotAllowed));
}

#[test]
fn javascript_address() {
    for url in [
        "javascript:alert(1)",
        " JavaScript:x",
        "file:///c:/x",
        "data:text/html,x",
        "#",
        "",
    ] {
        for how in [LinkAs::Words, LinkAs::Title, LinkAs::Card, LinkAs::Embed] {
            let (editor, done) = put("p(^one|)", url, how, "one");
            assert_eq!(done, Err(Refused::NotAllowed), "{url}");
            assert_eq!(plain(&editor), "p(one)");
        }
    }
}

fn typed(before: &str, typed: &str) -> String {
    let mut editor = editor(before);
    editor.link_pages(std::sync::Arc::new(|title| {
        format!("https://x.atlassian.net/?title={}", title.replace(' ', "+"))
    }));
    let now = Instant::now();
    for c in typed.chars() {
        match c {
            '\n' => editor.act(Act::Enter, now),
            c => editor.act(Act::Type(c.to_string()), now),
        }
    }
    schema::check(&editor.as_document(&editor.nodes));
    plain(&editor)
}

#[test]
fn a_name_between_brackets_is_a_page() {
    assert_eq!(
        typed("p(|)", "See [New page] now"),
        "p(See <a:New page> now)"
    );
    assert_eq!(typed("p(|)", "[New page]."), "p(<a:New page>.)");
    assert_eq!(typed("p(|)", "[New page]\nx"), "p(<a:New page>) p(x)");
    assert_eq!(typed("p(|)", "a [New page]() b"), "p(a <a:New page> b)");
    // Not a page.
    assert_eq!(typed("p(|)", "a []() b"), "p(a []() b)");
    assert_eq!(typed("p(|)", "a [1] "), "p(a [1] )");
    assert_eq!(typed("p(|)", "a [] b"), "p(a [] b)");
    assert_eq!(typed("code(|)", "a [New page] b"), "code(a [New page] b)");
    let link = typed("p(|)", "[words](https://example.com) ");
    assert_eq!(link, "p(<a:words> )");
    // In Jira it stays as it is.
    let mut jira = editor("p(|)");
    for c in "[New page] ".chars() {
        jira.act(Act::Type(c.to_string()), Instant::now());
    }
    assert_eq!(plain(&jira), "p([New page] )");
}

#[test]
fn undo_makes_the_brackets_plain_again() {
    let mut editor = editor("p(|)");
    editor.link_pages(std::sync::Arc::new(|_| PAGE.into()));
    for c in "[New page] ".chars() {
        editor.act(Act::Type(c.to_string()), Instant::now());
    }
    assert_eq!(plain(&editor), "p(<a:New page> )");
    assert!(editor.undo());
    assert_eq!(plain(&editor), "p([New page] )");
}

#[test]
fn a_pasted_address_is_found() {
    let editor = editor("p(see <a:www.example.com|>)");
    let over = editor.pasted_link("www.example.com").unwrap();
    assert_eq!(over.head.at - over.anchor.at, 15);
    assert_eq!(editor.pasted_link("www.example.org"), None);
}
