//! What only the text of a page has: its blocks as a whole, columns, more buttons and keys, and
//! finding words.

use gpui_kit::{KeyDownEvent, Keystroke};

use super::{tables::on_page, *};

fn heading(level: u8, text: &str) -> Value {
    json!({"type": "heading", "attrs": {"level": level}, "content": [{"type": "text", "text": text}]})
}

fn bullets(texts: &[&str]) -> Value {
    json!({"type": "bulletList", "content": texts.iter().map(|it| item(it)).collect::<Vec<_>>()})
}

/// Two columns with these blocks.
fn beside(left: Value, right: Value) -> Value {
    let column =
        |blocks| json!({"type": "layoutColumn", "attrs": {"width": 50}, "content": blocks});
    json!({"type": "layoutSection", "content": [column(left), column(right)]})
}

impl Page<'_> {
    /// The key of an outermost block.
    fn block(&mut self, at: usize) -> u64 {
        self.read(|it| it.editor.nodes()[at].key())
    }

    fn bounds(&mut self, block: u64) -> Bounds<Pixels> {
        self.read(|it| it.places.borrow().blocks[&block])
    }

    /// The names in the open menu, without what is in the menus in it.
    fn offers(&mut self, name: &str) -> bool {
        self.window(|window, _| window.try_find_by_label(name).is_some())
    }

    /// Goes to a line of the open menu with the arrows, and presses it.
    fn choose_by_key(&mut self, steps: &str) {
        self.press(steps);
        self.window(|_, _| ());
    }

    /// It only shows with the pointer there.
    fn press_handle(&mut self, block: u64) {
        let at = self.middle(("block-handle", block));
        point_at(self, at);
        self.press_button(("block-handle", block));
    }

    fn drag_block(&mut self, from: u64, to: Point<Pixels>) {
        let handle = self.middle(("block-handle", from));
        self.hold(handle, to);
        self.window(|_, _| ());
    }
}

#[gpui_kit::test]
fn drag_to_columns(cx: &mut TestAppContext) {
    let content = json!([paragraph("one"), paragraph("two"), paragraph("three")]);
    let mut page = on_page(cx, content);
    let (one, two, three) = (page.block(0), page.block(1), page.block(2));

    // At the right of the last one: the line says that a column comes there.
    let to = page.bounds(three);
    let to = point(to.right() - px(10.), to.center().y);
    page.drag_block(one, to);
    assert!(page.is_said("A new column here"));
    assert!(page.read(|it| it.is_busy()), "a sync waits");
    page.let_go(to);
    assert_eq!(
        page.shown(),
        "two | layoutSection(layoutColumn(three), layoutColumn(one))"
    );
    assert!(!page.has("block-drop"));

    // A third one beside those, and back below them.
    let to = page.bounds(three);
    let to = point(to.left() + px(5.), to.center().y);
    page.drag_block(two, to);
    assert!(page.is_said("A new column here"));
    page.let_go(to);
    assert_eq!(
        page.shown(),
        "layoutSection(layoutColumn(two), layoutColumn(three), layoutColumn(one))"
    );
    page.press("secondary-z secondary-z");
    assert_eq!(page.shown(), "one | two | three", "each is one step");

    // Between the others is a line without a column.
    let (one, three) = (page.block(0), page.block(2));
    let bounds = page.bounds(three);
    let to = point(bounds.center().x, bounds.bottom() - px(2.));
    page.drag_block(one, to);
    assert!(page.has("block-drop") && !page.is_said("A new column here"));
    page.press("escape");
    page.let_go(to);
    assert_eq!(
        page.shown(),
        "one | two | three",
        "Escape leaves all as it was"
    );
    page.drag_block(one, to);
    page.let_go(to);
    assert_eq!(page.shown(), "two | three | one");
}

/// Columns can't be in a column, so they go below all of them.
#[gpui_kit::test]
fn columns_go_around_columns(cx: &mut TestAppContext) {
    let first = beside(json!([paragraph("a")]), json!([paragraph("b")]));
    let second = beside(json!([paragraph("c")]), json!([paragraph("d")]));
    let mut page = on_page(cx, json!([first, second]));
    let (first, second) = (page.block(0), page.block(1));
    let to = page.bounds(second);
    let to = point(to.left() + px(4.), to.bottom() - px(2.));
    page.drag_block(first, to);
    assert!(page.has("block-drop") && !page.is_said("A new column here"));
    page.let_go(to);
    let shown = page.shown();
    assert!(shown.find("(c)") < shown.find("(a)"), "{shown}");
    assert_eq!(shown.matches("layoutSection").count(), 2);
}

#[gpui_kit::test]
fn keys(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one"), paragraph("two")]));
    let kinds = [
        ("secondary-alt-1", "h1(one)"),
        ("secondary-alt-2", "h2(one)"),
        ("secondary-alt-3", "h3(one)"),
        ("secondary-alt-4", "h4(one)"),
        ("secondary-alt-5", "h5(one)"),
        ("secondary-alt-6", "h6(one)"),
        ("secondary-alt-0", "one"),
    ];
    for (key, expected) in kinds {
        page.press(key);
        assert_eq!(page.shown(), format!("{expected} | two"), "{key}");
    }
    page.put((0, 0), (0, 3));
    for (key, expected) in [
        ("secondary-shift-,", "<sub one>"),
        ("secondary-shift-.", "<sup one>"),
    ] {
        page.press(key);
        assert_eq!(page.shown(), format!("{expected} | two"), "{key}");
        page.press("secondary-z");
    }
    page.press("secondary-alt-y");
    assert_eq!(page.shown(), format!("<{} one> | two", toolbar::HIGHLIGHT));
    page.press("secondary-z");
    let align = |page: &mut Page| page.read(|it| it.look_here().align);
    for (key, expected) in [
        ("secondary-alt-e", Align::Center),
        ("secondary-alt-t", Align::End),
        ("secondary-shift-l", Align::Start),
    ] {
        page.press(key);
        assert_eq!(align(&mut page), expected, "{key}");
    }
    page.press("ctrl-shift-down");
    assert_eq!(page.shown(), "two | one");
    page.press("ctrl-shift-up");
    assert_eq!(page.shown(), "one | two");

    page.press("secondary-m");
    assert_eq!(
        page.said.borrow_mut().pop(),
        Some(RichTextEvent::Wants(Wants::Files))
    );
    page.press("secondary-shift-a");
    assert!(page.read(|it| matches!(it.popup, Some(Popup::Macros { .. }))));
    page.press("escape");
    page.press("secondary-shift-h");
    assert!(page.read(|it| it.menu.is_some()));
    page.press("escape");
    page.press("shift-f10");
    assert!(
        page.read(|it| it.menu.is_some()),
        "outside a table it is the block's"
    );
    page.press("escape");
    page.press("secondary-f");
    assert!(page.has("find-bar"));
    page.press("escape");
    assert!(!page.has("find-bar"));

    page.put((1, 3), (1, 3));
    page.press("secondary-shift-i");
    let size = |page: &mut Page| {
        let rows = page.rows();
        (rows.len(), rows[0].split(' ').count())
    };
    assert_eq!(size(&mut page), (3, 3));
    page.press("secondary-alt-- secondary-alt-=");
    assert_eq!(size(&mut page), (5, 3));
    page.press("secondary-alt-[ secondary-alt-]");
    assert_eq!(size(&mut page), (5, 5));
}

/// With AltGr a Dutch keyboard types é and other letters, and Windows says that it holds Ctrl and
/// Alt then. The letter goes before the shortcut with the same keys.
#[gpui_kit::test]
fn letters_with_alt_gr(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one")]));
    for (key, letter) in [
        ("ctrl-alt-e", "é"),
        ("ctrl-alt-t", "þ"),
        ("ctrl-alt-5", "€"),
    ] {
        let handled = page.window(|window, cx| {
            let event = KeyDownEvent {
                keystroke: Keystroke {
                    key_char: Some(letter.into()),
                    ..Keystroke::parse(key).unwrap()
                },
                is_held: false,
                prefer_character_input: true,
            };
            window.dispatch_event(PlatformInput::KeyDown(event), cx)
        });
        assert!(handled.propagate, "{key} is left for the letter");
        assert_eq!(page.shown(), "one");
        assert_eq!(page.read(|it| it.look_here().align), Align::Start);
    }
}

/// A description has nothing that Jira doesn't know, and its keys go to what is around it.
#[gpui_kit::test]
fn jira_stays_the_same(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("one")]));
    for id in [
        "alignment",
        "columns",
        "pin-toolbar",
        "Undo",
        "Indent",
        "Find and replace",
    ] {
        assert!(!page.has(id), "{id}");
    }
    let key = page.block(0);
    assert!(!page.has(("block-handle", key)));
    let before = page.shown();
    for (_, keys, _) in PAGE_SHORTCUTS.iter().filter(|it| it.1 != "secondary-/") {
        page.press(keys);
        assert_eq!(page.shown(), before, "{keys}");
        let has_opened =
            page.read(|it| it.popup.is_some() || it.menu.is_some() || it.find_bar.is_some());
        assert!(!has_opened, "{keys}");
    }
    page.press("end enter");
    page.write("/");
    let offered = page.offered();
    assert!(
        offered.iter().all(|it| !it.contains("column")),
        "{offered:?}"
    );
    assert_eq!(offered[0], "Action item", "in Jira's order");
    page.write("colu");
    assert!(page.offered().iter().all(|it| !it.contains("columns")));
    page.press("escape secondary-a backspace");
    page.write("//");
    assert_eq!(page.offered(), [""; 0], "no days");
}

#[gpui_kit::test]
fn several_blocks(cx: &mut TestAppContext) {
    let texts = ["a", "b", "c", "d", "e"];
    let mut page = on_page(cx, texts.iter().map(|it| paragraph(it)).collect());
    let (first, last) = (page.block(0), page.block(4));
    // The menu of one closes, and Shift takes all to the last.
    page.press_handle(first);
    page.press("escape");
    let at = page.middle(("block-handle", last));
    point_at(&mut page, at);
    page.window(|window, cx| {
        let options = ClickOptions::new().with_modifiers(SHIFT);
        window.click_with_options(("block-handle", last), options, cx);
    });
    assert_eq!(page.selection(), ((0, 0), (4, 1)));
    assert_eq!(page.read(|it| it.chosen_blocks.len()), 5);
    // Its menu is about all of them.
    page.press_handle(last);
    assert!(page.offers("Delete 5 blocks"));
    page.press("escape");
    let bullets = block_menu::TURNS
        .iter()
        .position(|it| it.name == "Bullet list");
    let command = Command::Page(PageAct::Turn(bullets.unwrap()));
    let editor = page.editor();
    page.window(|window, cx| editor.update(cx, |it, cx| it.press(&command, window, cx)));
    let items = "listItem(a), listItem(b), listItem(c), listItem(d), listItem(e)";
    assert_eq!(page.shown(), format!("bulletList({items})"));
    page.press("secondary-z");
    assert_eq!(page.shown(), "a | b | c | d | e");
}

#[gpui_kit::test]
fn find_in_a_closed_expand(cx: &mut TestAppContext) {
    let expand =
        json!({"type": "expand", "attrs": {"title": "More"}, "content": [paragraph("a pear")]});
    let mut page = on_page(
        cx,
        json!([paragraph("Pear one"), expand, paragraph("last pear")]),
    );
    let expand = page.block(1);
    page.press_button(("fold", expand));
    assert!(page.read(|it| it.folded.contains(&expand)));
    page.press("secondary-f");
    page.type_in("pear");
    let count = |page: &mut Page| {
        page.read(|it| {
            let bar = it.find_bar.as_ref().unwrap();
            (it.hit_here(), bar.hits.len())
        })
    };
    assert_eq!(count(&mut page), (Some(0), 3));
    assert_eq!(page.selection(), ((0, 0), (0, 4)));
    assert!(page.read(|it| it.folded.contains(&expand)), "not there yet");
    page.press("enter");
    assert_eq!(page.selection(), ((1, 2), (1, 6)));
    assert!(page.read(|it| !it.folded.contains(&expand)), "it opens");
    assert!(page.read(|it| it.sees_caret()));
    page.press("shift-enter shift-enter");
    assert_eq!(count(&mut page), (Some(2), 3), "round to the last");

    page.press_button("find-case");
    assert_eq!(count(&mut page).1, 2);
    page.press_button("find-case");
    page.press_button("find-whole");
    assert_eq!(count(&mut page).1, 3);

    // Replacing goes on to the next. All of them are one step.
    page.put((0, 0), (0, 4));
    page.window(|window, cx| {
        let with = window.find_by_label("Replace with").bounds().center();
        window.pointer_down(with, MouseButton::Left, cx);
        window.pointer_up(with, MouseButton::Left, cx);
    });
    page.type_in("fig");
    page.press_button("replace");
    assert_eq!(page.shown(), "fig one | expand(a pear) | last pear");
    assert_eq!(page.selection(), ((1, 2), (1, 6)));
    page.press_button("replace-all");
    assert_eq!(page.shown(), "fig one | expand(a fig) | last fig");
    page.press("escape");
    assert!(!page.has("find-bar"));
    page.press("secondary-z");
    assert_eq!(page.shown(), "fig one | expand(a pear) | last pear");
}

/// Everything in the menu of a block without a mouse.
#[gpui_kit::test]
fn menu_by_keyboard(cx: &mut TestAppContext) {
    let mut page = on_page(
        cx,
        json!([heading(2, "Plan"), paragraph("one"), paragraph("two")]),
    );
    page.put((1, 1), (1, 1));
    let open = |page: &mut Page| {
        page.press("secondary-shift-h");
        page.window(|_, _| ());
    };
    // The first line is "Turn into", with the most used kinds at its top.
    open(&mut page);
    page.choose_by_key("down right enter");
    assert_eq!(page.shown(), "h2(Plan) | panel(one) | two");
    page.press("secondary-z");
    // From the bottom: Delete, Move down, Move up.
    open(&mut page);
    page.choose_by_key("up up enter");
    assert_eq!(page.shown(), "h2(Plan) | two | one");
    open(&mut page);
    // It is the last one, so it can only go up.
    page.choose_by_key("up up enter");
    assert_eq!(page.shown(), "h2(Plan) | one | two");
    // From the top: Insert below, Copy, Duplicate, Copy link.
    open(&mut page);
    page.choose_by_key("down down enter");
    assert_eq!(page.shown(), "h2(Plan) | one | / | two");
    assert!(page.offered().contains(&"Two columns".to_string()));
    page.press("escape secondary-z secondary-z");
    page.put((1, 1), (1, 1));
    open(&mut page);
    page.choose_by_key("down down down enter");
    let copied = page.window(|_, cx| cx.read_from_clipboard().and_then(|it| it.text()));
    assert_eq!(copied.as_deref(), Some("one"));
    page.put((1, 1), (1, 1));
    open(&mut page);
    page.choose_by_key("down down down down enter");
    assert_eq!(page.shown(), "h2(Plan) | one | one | two");
    page.press("secondary-z");
    page.put((1, 1), (1, 1));
    open(&mut page);
    page.choose_by_key("down down down down down enter");
    let link = RichTextEvent::Wants(Wants::CopyLink { heading: Some(0) });
    assert_eq!(
        page.said.borrow_mut().pop(),
        Some(link),
        "the heading above it"
    );
    open(&mut page);
    page.choose_by_key("up enter");
    assert_eq!(page.shown(), "h2(Plan) | two");
}

/// The list of `/` on a page, and what is only in there.
#[gpui_kit::test]
fn insert_list(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one")]));
    page.press("end");
    page.press_button("insert");
    assert_eq!(page.shown(), "one /");
    assert_eq!(page.offered()[0], "Normal text");
    assert!(page.is_said("Suggestions"));
    page.write("narrow column on the left");
    page.press("enter");
    let shown = page.shown();
    assert!(
        shown.starts_with("layoutSection(layoutColumn(one"),
        "{shown}"
    );
    let widths = page.read(|it| it.editor.columns_here()).unwrap();
    assert_eq!(widths, [33.33, 66.66]);

    // Everything has a heading, and what isn't in it is about a table.
    let without = insert::INSERTS
        .iter()
        .filter(|it| insert::group_of(it).2 == "This table");
    assert_eq!(without.map(|it| it.name).collect::<Vec<_>>(), [""; 0]);

    page.show(json!([paragraph("at")]));
    page.press("end");
    page.write(" //");
    assert_eq!(page.offered()[..2], ["Today", "Tomorrow"]);
    page.write("tom");
    page.press("enter");
    assert_eq!(page.shown(), "at <date>");
    page.write(" {");
    assert_eq!(page.offered(), [""; 0], "a brace is a brace");
    page.write("table of");
    assert!(page.offered().iter().any(|it| it.contains("contents")));
}

/// Where letters are in a text that isn't at the left.
#[gpui_kit::test]
fn aligned_text(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one two")]));
    let left = page.at(0, 0);
    page.press("secondary-alt-t");
    let (start, end) = (page.at(0, 0), page.at(0, 7));
    assert!(start.x > left.x + px(50.));
    let key = page.block(0);
    let bounds = page.bounds(key);
    assert!((bounds.right() - end.x).abs() < px(3.));
    page.click(0, 4, 1, NONE);
    assert_eq!(page.caret(), (0, 4));
    page.press("secondary-alt-e");
    page.click(0, 2, 1, NONE);
    assert_eq!(page.caret(), (0, 2));
}

/// Tab makes a step at the start of a text, and goes to the next field elsewhere.
#[gpui_kit::test]
fn tab_on_a_page(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one"), bullets(&["a", "b"])]));
    let indent = |page: &mut Page| page.read(|it| it.look_here().indent);
    page.press("tab tab");
    assert_eq!(indent(&mut page), 2);
    page.press("end shift-tab");
    assert_eq!(indent(&mut page), 1);
    page.press("tab");
    assert_eq!(indent(&mut page), 1);
}

/// The buttons at the selected words.
#[gpui_kit::test]
fn unpinned(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one"), paragraph("two")]));
    page.press_button("pin-toolbar");
    assert_eq!(
        page.said.borrow_mut().pop(),
        Some(RichTextEvent::Wants(Wants::ToolsMoved))
    );
    assert!(!page.has("toolbar"));
    page.put((1, 0), (1, 3));
    assert!(page.has("floating-toolbar"));
    page.press_button("bold");
    assert_eq!(page.shown(), "one | <strong two>");
    page.press("right");
    assert!(!page.has("floating-toolbar"));
}

fn turn(name: &str) -> Command {
    let at = block_menu::TURNS.iter().position(|it| it.name == name);
    Command::Page(PageAct::Turn(at.unwrap()))
}

fn expand(title: &str, content: Value) -> Value {
    json!({"type": "expand", "attrs": {"title": title}, "content": content})
}

impl Page<'_> {
    fn act_on_page(&mut self, command: Command) {
        let editor = self.editor();
        self.window(|window, cx| editor.update(cx, |it, cx| it.press(&command, window, cx)));
    }
}

/// "Copy" takes what holds the text together too.
#[gpui_kit::test]
fn copy_keeps_the_expand(cx: &mut TestAppContext) {
    let more = expand("More", json!([paragraph("a"), paragraph("b")]));
    let mut page = on_page(cx, json!([paragraph("x"), more, paragraph("")]));
    page.put((1, 0), (1, 0));
    page.act_on_page(Command::Page(PageAct::Copy));
    page.put((3, 0), (3, 0));
    page.press("secondary-v");
    let document = page.read(|it| it.document()).unwrap();
    let blocks = document["content"].as_array().unwrap().iter();
    let titles: Vec<_> = blocks
        .filter(|it| it["type"] == "expand")
        .map(|it| it["attrs"]["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["More", "More"]);
    assert_eq!(page.shown().matches("expand(a, b)").count(), 2);

    // With the keys too, after its handle selected it.
    page.show(json!([
        expand("More", json!([paragraph("a")])),
        paragraph("")
    ]));
    let more = page.block(0);
    page.press_handle(more);
    page.press("escape secondary-c");
    page.put((1, 0), (1, 0));
    page.press("secondary-v");
    assert_eq!(page.shown().matches("expand(a)").count(), 2);
    let more = page.block(0);
    page.press_handle(more);
    page.press("escape secondary-x");
    assert_eq!(page.shown().matches("expand(").count(), 1);

    // An empty line says that there is nothing.
    page.show(json!([paragraph("x"), paragraph("")]));
    page.put((1, 0), (1, 0));
    page.act_on_page(Command::Page(PageAct::Copy));
    assert!(page.offers("There is nothing in this block to copy."));
}

/// The handle of a layout is about the layout, also with one column.
#[gpui_kit::test]
fn layout_with_one_column(cx: &mut TestAppContext) {
    let one = json!({"type": "layoutSection", "content": [{"type": "layoutColumn",
        "attrs": {"width": 100}, "content": [paragraph("a"), paragraph("b")]}]});
    let mut page = on_page(cx, json!([one, paragraph("below")]));
    let layout = page.block(0);
    page.press_handle(layout);
    assert_eq!(page.read(|it| it.blocks_here()), [layout]);
    page.choose("Delete");
    assert_eq!(page.shown(), "below");
    page.press("secondary-z");
    // The same text selected by hand is about the blocks in it.
    page.put((0, 0), (1, 1));
    assert_eq!(page.read(|it| it.blocks_here().len()), 2);
}

#[gpui_kit::test]
fn escape_closes_find_first(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one")]));
    page.press("secondary-f");
    page.click(0, 1, 1, NONE);
    assert!(page.has("find-bar"));
    page.said.borrow_mut().clear();
    page.press("escape");
    assert!(!page.has("find-bar"));
    assert!(!page.said.borrow().contains(&RichTextEvent::Leave));
    page.press("escape");
    assert!(page.said.borrow().contains(&RichTextEvent::Leave));
}

/// They go when the words are out of sight.
#[gpui_kit::test]
fn unpinned_and_scrolled_away(cx: &mut TestAppContext) {
    let texts = (0..80).map(|_| paragraph("words")).collect();
    let mut page = on_page(cx, texts);
    page.press_button("pin-toolbar");
    page.put((0, 0), (0, 3));
    assert!(page.has("floating-toolbar"));
    let editor = page.editor();
    page.window(|_, cx| {
        editor.update(cx, |it, cx| {
            it.list.scroll_to(ListOffset {
                item_ix: 60,
                offset_in_item: px(0.),
            });
            cx.notify();
        });
    });
    page.window(|_, _| ());
    assert!(!page.has("floating-toolbar"));
}

#[gpui_kit::test]
fn columns_and_small_text(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one")]));
    page.act_on_page(Command::Page(PageAct::Small));
    assert!(page.read(|it| it.look_here().small));
    page.act_on_page(Command::Page(PageAct::Small));
    assert!(page.read(|it| !it.look_here().small));

    page.act_on_page(Command::Page(PageAct::Layout(0)));
    page.act_on_page(Command::Page(PageAct::AddColumn { right: true }));
    let state = |page: &mut Page| page.read(|it| it.columns_state()).unwrap();
    assert_eq!(state(&mut page).0.len(), 3);
    for to in [Width::Wide, Width::Full, Width::Text] {
        page.act_on_page(Command::Page(PageAct::LayoutWidth(to)));
        assert!(state(&mut page).1 == to);
    }
    page.act_on_page(Command::Page(PageAct::RemoveColumn));
    assert_eq!(state(&mut page).0.len(), 2);
    page.act_on_page(Command::Page(PageAct::DeleteLayout));
    assert_eq!(page.shown(), "");

    page.show(json!([paragraph("one")]));
    page.act_on_page(turn("Quote"));
    assert_eq!(page.shown(), "blockquote(one)");
}

/// What has no room in a narrow window is in another menu.
#[gpui_kit::test]
fn narrow_toolbar(cx: &mut TestAppContext) {
    let mut page = on_page(cx, json!([paragraph("one")]));
    assert!(page.has("columns") && page.has("alignment"));
    let handle = page.window;
    let size = gpui_kit::size(px(360.), px(640.));
    gpui_kit::VisualTestContext::from_window(handle, page.cx).simulate_resize(size);
    page.window(|_, _| ());
    assert!(!page.has("columns") && !page.has("alignment"));
    page.press_button("more-formatting");
    for name in [
        "Undo",
        "Redo",
        "Indent",
        "Outdent",
        "Columns",
        "Align in the middle",
    ] {
        assert!(page.offers(name), "{name}");
    }
}
