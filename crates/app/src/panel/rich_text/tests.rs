use std::cell::RefCell;

use gpui_kit::{
    AnyWindowHandle, Bounds, Context, Point, Render, ScrollDelta, TestAppContext,
    base::{Root, TextSelection},
    point, size,
    test::{ElementSnapshot, TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::adf::read;
use serde_json::{Value, json};

use super::*;
use crate::theme;

/// A window with only a document in it, 400 pixels wide.
struct Page<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    opened: Rc<RefCell<Vec<Open>>>,
    /// Pictures that were asked for.
    asked: Rc<RefCell<Vec<Media>>>,
    picture: Rc<RefCell<Picture>>,
    blocks: Rc<RefCell<Rc<[Block]>>>,
}

struct View {
    blocks: Rc<RefCell<Rc<[Block]>>>,
    around: Rc<Around>,
}

impl Render for View {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = RichText::new("text", self.blocks.borrow().clone(), self.around.clone());
        let page = div().id("page").size_full().overflow_y_scroll();
        page.child(div().w(px(400.)).child(text)).test_support()
    }
}

impl<'a> Page<'a> {
    fn new(cx: &'a mut TestAppContext, content: Value) -> Page<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
        });
        let blocks = Rc::new(RefCell::new(blocks(content)));
        let shown = blocks.clone();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let asked = Rc::new(RefCell::new(Vec::new()));
        let picture = Rc::new(RefCell::new(Picture::Loading));
        let around = Around {
            picture: {
                let (asked, picture) = (asked.clone(), picture.clone());
                Box::new(move |media, _| {
                    asked.borrow_mut().push(media.clone());
                    picture.borrow().clone()
                })
            },
            open: {
                let opened = opened.clone();
                Rc::new(move |open, _, _| opened.borrow_mut().push(open.clone()))
            },
            has_page: std::cell::Cell::new(true),
            // One with a copy of itself in it.
            synced: Box::new(|id, _| {
                let content =
                    json!([line("Shared"), {"type": "syncBlock", "attrs": {"resourceId": id}}]);
                let document = json!({"type": "doc", "version": 1, "content": content});
                match id {
                    "known" => Synced::There(Rc::new(Source {
                        key: "ABC-90".into(),
                        url: Some("https://example.com/browse/ABC-90".into()),
                        changed: None,
                        may_edit: true,
                        blocks: read(&document).into(),
                        document,
                    })),
                    "slow" => Synced::Waits,
                    _ => Synced::Missing,
                }
            }),
            title: Box::new(|url| {
                (url == "https://example.com/7").then(|| Title {
                    text: "AB-7 Rules".into(),
                    status: Some(("Done".into(), "green")),
                })
            }),
            ..Around::default()
        };
        let window = cx.open_window(size(px(800.), px(2000.)), |window, cx| {
            let view = cx.new(|_| View {
                blocks: shown,
                around: Rc::new(around),
            });
            Root::new(view, window, cx)
        });
        Page {
            cx,
            window: window.into(),
            opened,
            asked,
            picture,
            blocks,
        }
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            window.refresh();
            window.render_frame(cx);
            act(window, cx)
        };
        let result = self.cx.update_window(self.window, act).unwrap();
        self.cx.run_until_parked();
        result
    }

    fn find(&mut self, name: &'static str, index: usize) -> ElementSnapshot {
        self.window(|window, _| window.find((name, index)))
    }

    /// Everything that was drawn with this name, such as "cell".
    fn all(&mut self, name: &'static str) -> Vec<ElementSnapshot> {
        let found = |window: &mut Window, _: &mut App| {
            let all = (0..60_usize).filter_map(|index| window.try_find((name, index)));
            all.collect()
        };
        self.window(found)
    }

    fn whole(&mut self) -> Bounds<Pixels> {
        self.window(|window, _| window.find("text").bounds())
    }

    /// Selects with the mouse and presses Ctrl+C.
    fn copy(&mut self, from: Point<Pixels>, to: Point<Pixels>) -> String {
        self.window(|window, cx| window.drag(from, to, cx));
        let selected = self.window(TextSelection::selected_text);
        self.window(|window, cx| window.press("secondary-c", cx));
        let copied = self.cx.read_from_clipboard().and_then(|it| it.text());
        assert_ne!(selected.trim(), "");
        assert_eq!(copied.as_deref(), Some(selected.trim()));
        selected
    }

    fn copy_all(&mut self) -> String {
        let all = self.whole();
        let end = point(all.right() - px(1.), all.bottom() - px(1.));
        self.copy(all.origin + point(px(1.), px(1.)), end)
    }
}

fn blocks(content: Value) -> Rc<[Block]> {
    read(&json!({"type": "doc", "version": 1, "content": content})).into()
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn line(words: &str) -> Value {
    json!({"type": "paragraph", "content": [text(words)]})
}

fn linked(words: &str, url: &str) -> Value {
    json!({"type": "text", "text": words, "marks": [{"type": "link", "attrs": {"href": url}}]})
}

fn picture(attrs: Value) -> Value {
    json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": attrs}]})
}

/// The first bytes of a png of this size, which is all that is read before decoding.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);
    bytes
}

#[gpui_kit::test]
fn rich_text(cx: &mut TestAppContext) {
    let item = |blocks: Value| json!({"type": "listItem", "content": blocks});
    let mut page = Page::new(
        cx,
        json!([
            {"type": "heading", "attrs": {"level": 2}, "content": [text("Heading")]},
            {"type": "paragraph", "content": [
                text("Hello "),
                {"type": "mention", "attrs": {"id": "1", "text": "@Kim"}},
                text(" "),
                {"type": "status", "attrs": {"text": "Ready", "color": "green"}},
                text(" "),
                {"type": "date", "attrs": {"timestamp": "1766534400000"}},
                {"type": "status", "attrs": {"text": "Next", "color": "red"}},
                {"type": "hardBreak"},
                {"type": "text", "text": "x2", "marks": [{"type": "code"}]},
                {"type": "text", "text": "2", "marks": [{"type": "subsup", "attrs": {"type": "sup"}}]},
            ]},
            {"type": "bulletList", "content": [
                item(json!([line("one"), {"type": "orderedList", "content": [item(json!([line("two")]))]}])),
            ]},
            {"type": "taskList", "content": [
                {"type": "taskItem", "attrs": {"state": "DONE"}, "content": [text("task")]},
            ]},
            {"type": "decisionList", "content": [{"type": "decisionItem", "content": [text("decision")]}]},
            {"type": "codeBlock", "content": [text("let a = 1;\n\tlet b;")]},
            {"type": "blockquote", "content": [line("quote")]},
            {"type": "panel", "attrs": {"panelType": "warning"}, "content": [line("panel")]},
            {"type": "expand", "attrs": {"title": "More"}, "content": [line("inside")]},
            {"type": "rule"},
            line("end"),
        ]),
    );
    let words = "Heading\nHello @Kim Ready 24 Dec 2025  Next\nx2²\none\ntwo\ntask\ndecision\n\
                 let a = 1;\n\tlet b;\nquote\npanel\n";
    assert_eq!(page.copy_all(), format!("{words}end"));
    let head = page.all("expand").remove(0);
    assert_eq!(head.expanded(), Some(false));
    let at = page.whole().bottom();
    let index = head.path().last().unwrap().clone();
    page.window(|window, cx| window.click(index, cx));
    assert_eq!(page.all("expand")[0].expanded(), Some(true));
    assert!(page.whole().bottom() > at);
    assert_eq!(page.copy_all(), format!("{words}inside\nend"));
    // A press on something else than a link opens nothing.
    assert!(page.opened.borrow().is_empty());
    assert_eq!(page.all("task")[0].label(), Some("Done"));
}

#[gpui_kit::test]
fn wide_table(cx: &mut TestAppContext) {
    let cell = |words: &str| json!({"type": "tableCell", "content": [line(words)]});
    let row = json!({"type": "tableRow", "content": vec![cell("cell"); 8]});
    let mut page = Page::new(
        cx,
        json!([line("above"), {"type": "table", "content": [row]}]),
    );
    assert_eq!(page.whole().size.width, px(400.));
    let cells = page.all("cell");
    assert_eq!(cells.len(), 8);
    assert!(cells[7].bounds().right() >= px(800.));

    let table = page.all("table").remove(0);
    let id = table.path().last().unwrap().clone();
    let first = |page: &mut Page| page.all("cell")[0].bounds().origin;
    let start = first(&mut page);
    // The wheel scrolls the page and not the table.
    let scroll = |page: &mut Page, x: f32, y: f32| {
        let delta = ScrollDelta::Pixels(point(px(x), px(y)));
        page.window(|window, cx| window.scroll(id.clone(), delta, cx));
        first(page)
    };
    assert_eq!(scroll(&mut page, 0., -50.), start);
    assert_eq!(scroll(&mut page, -50., 0.), start - point(px(50.), px(0.)));

    // Without a mouse: Tab goes to it, and the arrows scroll.
    assert_eq!(page.all("table")[0].role(), Some(Role::Group));
    for (key, x) in [
        ("tab", 50.),
        ("right", 90.),
        ("left", 50.),
        ("left", 10.),
        ("left", 0.),
    ] {
        page.window(|window, cx| window.press(key, cx));
        assert_eq!(first(&mut page), start - point(px(x), px(0.)), "{key}");
    }
}

#[gpui_kit::test]
fn no_stop_for_what_fits(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([{"type": "codeBlock", "content": [text("short")]}]),
    );
    assert_eq!(page.all("code")[0].role(), None);
}

#[gpui_kit::test]
fn deep_nesting(cx: &mut TestAppContext) {
    let mut inside = line("deepest");
    for _ in 0..100 {
        inside =
            json!({"type": "bulletList", "content": [{"type": "listItem", "content": [inside]}]});
    }
    let mut page = Page::new(cx, json!([inside]));
    let words = "Jirst can't show this yet (deep nesting)\nOpen in browser";
    assert_eq!(page.copy_all(), words);
}

#[gpui_kit::test]
fn expand_stays_open(cx: &mut TestAppContext) {
    let expand = |title: &str| json!({"type": "expand", "attrs": {"title": title}, "content": [line("inside")]});
    let mut page = Page::new(cx, json!([expand("One")]));
    page.window(|window, cx| window.click(("expand", 1_usize), cx));
    let open = |page: &mut Page| {
        let all = page.all("expand").into_iter();
        all.map(|it| it.expanded() == Some(true))
            .collect::<Vec<_>>()
    };
    assert_eq!(open(&mut page), [true]);
    *page.blocks.borrow_mut() = blocks(json!([line("new"), expand("One")]));
    assert_eq!(open(&mut page), [true]);
    *page.blocks.borrow_mut() = blocks(json!([expand("New"), expand("One")]));
    assert_eq!(open(&mut page), [false, false]);
}

#[gpui_kit::test]
fn numbered_table(cx: &mut TestAppContext) {
    let cell = |kind: &str, columns: u16, rows: u16| {
        let span = json!({"colspan": columns, "rowspan": rows});
        json!({"type": kind, "attrs": span, "content": [line("cell")]})
    };
    let row = |cells: Value| json!({"type": "tableRow", "content": cells});
    let rows = json!([
        row(json!([
            cell("tableHeader", 1, 1),
            cell("tableHeader", 1, 1)
        ])),
        row(json!([cell("tableCell", 1, 2), cell("tableCell", 1, 1)])),
        row(json!([cell("tableCell", 1, 1)])),
        row(json!([cell("tableCell", 2, 1)])),
    ]);
    let table = json!({"type": "table", "attrs": {"isNumberColumnEnabled": true}, "content": rows});
    let mut page = Page::new(cx, json!([table]));
    let cells: Vec<_> = page.all("cell").iter().map(|it| it.bounds()).collect();
    let [head, head_2, tall, top, below, wide] = cells[..] else {
        panic!("{cells:?}");
    };
    // Room for the numbers in front.
    assert!(head.left() > px(30.) && head.left() < px(60.), "{head:?}");
    assert_eq!((head.right(), head.top()), (head_2.left(), head_2.top()));
    assert_eq!((tall.left(), tall.top()), (head.left(), head.bottom()));
    assert_eq!((top.left(), top.top()), (tall.right(), tall.top()));
    assert_eq!((below.left(), below.top()), (top.left(), top.bottom()));
    assert_eq!(below.bottom(), tall.bottom());
    assert_eq!((wide.left(), wide.right()), (tall.left(), top.right()));
    assert_eq!(wide.top(), tall.bottom());
}

#[test]
fn places_of_cells() {
    let row = |cells: &[(u16, u16)]| -> Vec<Cell> {
        let cell = |&(columns, rows): &(u16, u16)| Cell {
            header: false,
            columns,
            rows,
            colour: None,
            blocks: vec![],
        };
        cells.iter().map(cell).collect()
    };
    let found = |rows: &[Vec<Cell>]| {
        let (places, columns) = places(rows);
        let places = places.iter();
        let places = places.map(|it| (it.column, it.row, it.columns, it.rows));
        (places.collect::<Vec<_>>(), columns.len())
    };
    // The first cell of row 1 goes down into row 2.
    let rows = [
        row(&[(2, 1), (1, 1)]),
        row(&[(1, 2), (1, 1), (1, 1)]),
        row(&[(2, 1)]),
    ];
    let expected = vec![
        (0, 0, 2, 1),
        (2, 0, 1, 1),
        (0, 1, 1, 2),
        (1, 1, 1, 1),
        (2, 1, 1, 1),
        (1, 2, 2, 1),
    ];
    assert_eq!(found(&rows), (expected, 3));
    // Damaged: spans past the end, over another cell, and of nothing.
    let rows = [
        row(&[(u16::MAX, u16::MAX)]),
        row(&[(1, 1)]),
        row(&[(0, 0), (1, 1)]),
    ];
    let (places, columns) = found(&rows);
    assert_eq!((places[0], columns), ((0, 0, 1, 3), 3));
    let rows = [row(&[(1, 1), (1, 2)]), row(&[(5, 1), (1, 1)])];
    let expected = vec![(0, 0, 1, 1), (1, 0, 1, 2), (0, 1, 1, 1), (2, 1, 1, 1)];
    assert_eq!(found(&rows), (expected, 3));
    assert_eq!(found(&[]), (vec![], 0));
    assert_eq!(found(&[vec![]]), (vec![], 0));
}

#[test]
fn file_names() {
    let long = "IMG_20250914_183022_HDR_portrait_edited.HEIC";
    assert_eq!(short_name(long), "IMG_2025091…dited.HEIC");
    assert_eq!(short_name("Timetable 2026.pdf"), "Timetable 2026.pdf");
}

#[test]
fn markers() {
    let numbers = |depth| [0, 3, 26].map(|index| marker(Some(1), index, depth));
    assert_eq!(numbers(0), ["1.", "4.", "27."]);
    assert_eq!(numbers(1), ["a.", "d.", "aa."]);
    assert_eq!(numbers(2), ["i.", "iv.", "27."]);
    assert_eq!(marker(Some(u64::MAX), 5, 0), format!("{}.", u64::MAX));
    assert_eq!(marker(Some(0), 0, 1), "0.");
    assert_eq!(marker(None, 0, 4), "◦");
}

#[gpui_kit::test]
fn links(cx: &mut TestAppContext) {
    let url = "https://example.com/a";
    let long = "words that are long enough for more than one row of text ".repeat(3);
    let mut page = Page::new(
        cx,
        json!([
            {"type": "paragraph", "content": [
                text("See "),
                linked("this", url),
                {"type": "text", "text": " page", "marks": [
                    {"type": "strong"}, {"type": "link", "attrs": {"href": url}}]},
                text(" now"),
            ]},
            {"type": "paragraph", "content": [linked("not safe", "file:///C:/calc.exe")]},
            {"type": "paragraph", "content": [linked(&long, "mailto:kim@example.com")]},
        ]),
    );
    let links = |page: &mut Page, line: usize| {
        page.window(|window, _| {
            let find = |row: usize| {
                let id = ElementId::from((ElementId::from(("link", 0_usize)), row.to_string()));
                let all = window.find_all(id);
                let wanted = ElementId::from(("line", line));
                all.into_iter().find(|it| it.path().contains(&wanted))
            };
            (0..20).map_while(find).collect::<Vec<_>>()
        })
    };
    let first = links(&mut page, 1);
    assert_eq!(first.len(), 1);
    // Partly bold, but one link.
    assert_eq!(first[0].label(), Some("this page"));
    assert_eq!(first[0].role(), Some(Role::Link));
    assert_eq!(links(&mut page, 2).len(), 0);
    let rows = links(&mut page, 3);
    assert!(rows.len() > 1);
    // Only the first row is a stop for the keyboard.
    assert_eq!(rows[1].role(), None);

    let press =
        |page: &mut Page, at: Point<Pixels>| page.window(|window, cx| window.drag(at, at, cx));
    press(&mut page, first[0].bounds().center());
    let web = Open::Link(url.into());
    assert!(*page.opened.borrow() == [web.clone()]);
    press(&mut page, rows[1].bounds().center());
    let mail = Open::Link("mailto:kim@example.com".into());
    assert!(*page.opened.borrow() == [web.clone(), mail.clone()]);

    // Selecting the text of a link doesn't open it.
    let row = rows[0].bounds();
    let (from, to) = (row.origin + point(px(1.), px(5.)), row.center());
    assert!(long.starts_with(page.copy(from, to).trim()));
    assert_eq!(page.opened.borrow().len(), 2);
    page.window(TextSelection::clear);

    page.window(|window, cx| window.press("tab", cx));
    page.window(|window, cx| window.press("enter", cx));
    assert!(*page.opened.borrow() == [web.clone(), mail, web]);
}

#[gpui_kit::test]
fn unknown_content(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([{"type": "extension"}]));
    let link = ElementId::from((ElementId::from(("link", 0_usize)), "0"));
    let found = page.window(|window, _| window.find(link.clone()));
    assert_eq!(found.label(), Some("Open in browser: extension"));
    page.window(|window, cx| window.click(link, cx));
    assert!(*page.opened.borrow() == [Open::Browser(None)]);
    page.window(TextSelection::clear);
    let words = "Jirst can't show this yet (extension)\nOpen in browser";
    assert_eq!(page.copy_all(), words);
}

/// The rows of such text go back through its letters. Only a real text system does that.
#[cfg_attr(
    target_os = "macos",
    ignore = "a Mac draws text on the main thread only"
)]
#[test]
fn from_right_to_left() {
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let dispatcher = gpui_kit::TestDispatcher::new(0);
    let mut cx = TestAppContext::build_with_text_system(dispatcher, None, text_system);
    let words = format!("abc {}", "שלום עולם זה טקסט ארוך ".repeat(12));
    let mention = json!({"type": "mention", "attrs": {"id": "1", "text": words}});
    let link = linked(&words, "https://example.com");
    let lines =
        [text(&words), mention, link].map(|it| json!({"type": "paragraph", "content": [it]}));
    let mut page = Page::new(&mut cx, json!(lines));
    page.copy_all();
}

#[test]
fn addresses() {
    for (url, expected) in [
        ("https://example.com/a@b", "https://example.com/a@b"),
        (
            "https://www.bank.com@evil.example/a",
            "https://evil.example/a",
        ),
        ("HTTPS:////bank.com:1@evil.example", "https://evil.example"),
        (
            "https://evil.example\\@bank.com",
            "https://evil.example\\@bank.com",
        ),
        ("mailto:kim@example.com", "mailto:kim@example.com"),
    ] {
        assert_eq!(&*address(url), expected);
    }
    // Letters that can't be seen or are written in code, in front of the real name.
    let hidden = format!(
        "https://www.bank.com{}.evil.example/a",
        "\u{ad}".repeat(300)
    );
    assert_eq!(&*address(&hidden), "https://www.bank.com.evil.example/a");
    let coded = format!("https://www.bank.com.{}.evil.example/a", "%61".repeat(60));
    assert!(address(&coded).ends_with(".evil.example/a"));
    let long = format!("https://www.bank.com:{}@evil.example/a", "1".repeat(500));
    assert_eq!(&*address(&long), "https://evil.example/a");
    assert_eq!(address(&"a".repeat(500)).chars().count(), 301);
}

#[gpui_kit::test]
fn picture_from_another_site(cx: &mut TestAppContext) {
    let url = "https://pictures.example.com/a.png";
    let external = json!({"type": "external", "url": url, "width": 300, "height": 200});
    let inside_text =
        |url: &str| json!({"type": "mediaInline", "attrs": {"type": "external", "url": url}});
    let mut page = Page::new(
        cx,
        json!([
            picture(external),
            {"type": "paragraph", "content": [inside_text(url)]},
            {"type": "paragraph", "content": [inside_text("file:///C:/calc.exe")]},
        ]),
    );
    let link = ElementId::from((ElementId::from(("link", 0_usize)), "0"));
    let found = page.window(|window, _| window.find_all(link));
    assert_eq!(found.len(), 2);
    for link in found {
        assert_eq!(link.label(), Some(url));
        let at = link.bounds().center();
        page.window(|window, cx| window.drag(at, at, cx));
        assert!(page.opened.borrow_mut().pop() == Some(Open::Link(url.into())));
    }
    assert!(page.asked.borrow().is_empty());
    assert_eq!(page.all("media").len(), 0);
}

#[gpui_kit::test]
fn pictures_keep_their_room(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([
            picture(json!({"id": "a", "width": 1200, "height": 600})),
            picture(json!({"id": "b", "width": 300, "height": 200})),
            picture(json!({"id": "c", "width": -1, "height": 0})),
            {"type": "mediaGroup", "content": [
                {"type": "media", "attrs": {"id": "d"}}, {"type": "media", "attrs": {"id": "e"}}]},
            line("below"),
        ]),
    );
    let sizes = |page: &mut Page| {
        let all = page.all("media").into_iter();
        all.map(|it| it.bounds()).collect::<Vec<_>>()
    };
    let loading = sizes(&mut page);
    let expected = [
        (400., 200.),
        (300., 200.),
        (160., 120.),
        (160., 120.),
        (160., 120.),
    ];
    for (found, (width, height)) in loading.iter().zip(expected) {
        assert_eq!(found.size, size(px(width), px(height)));
    }
    assert_eq!(loading.len(), 5);
    let below = page.whole().bottom();
    for state in [
        Picture::read(png(1200, 600)),
        Picture::TooLarge,
        Picture::Missing("This picture needs a connection".into()),
    ] {
        *page.picture.borrow_mut() = state;
        assert_eq!(sizes(&mut page), loading);
        assert_eq!(page.whole().bottom(), below);
    }
}

#[gpui_kit::test]
fn far_pictures_take_no_memory(cx: &mut TestAppContext) {
    let far = json!({"id": "a", "width": 300, "height": 200});
    let mut content = vec![line("words"); 400];
    content.push(picture(far));
    let mut page = Page::new(cx, content.into());
    let shown = Picture::read(png(300, 200));
    let Picture::Ready(image) = &shown else {
        panic!("a picture")
    };
    let image = image.clone();
    *page.picture.borrow_mut() = shown;
    let mut is_decoded = |y: f32| {
        let delta = ScrollDelta::Pixels(point(px(0.), px(y)));
        page.window(|window, cx| window.scroll("page", delta, cx));
        page.window(|_, _| ());
        page.window(|_, cx| image.is_asset_cached(cx))
    };
    assert!(!is_decoded(0.));
    assert!(is_decoded(-20_000.));
    assert!(!is_decoded(20_000.));
}

#[gpui_kit::test]
fn huge_picture(cx: &mut TestAppContext) {
    assert!(matches!(
        Picture::read(png(10_000, 5_000)),
        Picture::Ready(_)
    ));
    assert!(matches!(
        Picture::read(png(10_001, 5_000)),
        Picture::TooLarge
    ));
    assert!(matches!(
        Picture::read(png(u32::MAX, u32::MAX)),
        Picture::TooLarge
    ));
    // An animation counts for all its pictures: 60 of a million pixels.
    let mut gif = b"GIF89a\xe8\x03\xe8\x03\0\0\0".to_vec();
    assert!(matches!(Picture::read(gif.clone()), Picture::Ready(_)));
    // One pixel each, but decoded as large as the whole.
    let frame = b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";
    let control = [0x21, 0xf9, 4, 0, 5, 0, 0, 0];
    for _ in 0..50 {
        gif.extend(control);
        gif.extend(frame);
    }
    assert!(matches!(Picture::read(gif.clone()), Picture::Ready(_)));
    gif.extend(frame);
    assert!(matches!(Picture::read(gif), Picture::TooLarge));
    // The first piece of data is empty, and the picture goes on.
    let mut gif = b"GIF89a\xe8\x03\xe8\x03\x80\0\0\0\0\0\xff\xff\xff".to_vec();
    for _ in 0..80 {
        gif.extend(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\0\x02\x44\x01\0");
    }
    assert!(matches!(Picture::read(gif), Picture::TooLarge));
    // One that is larger than the whole.
    let mut gif = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
    gif.extend(b"\x2c\0\0\0\0\xff\xff\xff\xff\0\x02\0");
    assert!(matches!(Picture::read(gif), Picture::TooLarge));
    for other in [&b"%PDF-1.7"[..], b"<svg/>", b""] {
        assert!(matches!(Picture::read(other.into()), Picture::File(None)));
    }

    let media = json!({"id": "a", "width": 10_001, "height": 5_000});
    let mut page = Page::new(cx, json!([picture(media)]));
    *page.picture.borrow_mut() = Picture::read(png(10_001, 5_000));
    let open = page.find("open", 1);
    assert_eq!(open.role(), Some(Role::Button));
    page.window(|window, cx| window.click(("open", 1_usize), cx));
    assert!(
        matches!(&page.opened.borrow()[..], [Open::Media(it)] if it.media_id.as_deref() == Some("a"))
    );
}

/// Presses the words with this label, and gives what that opened.
fn press_words(page: &mut Page, label: &str) -> Option<Open> {
    // The end of selecting text isn't a press.
    page.window(TextSelection::clear);
    page.window(|window, cx| {
        let at = window.find_all_by_label(label)[0].bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    page.opened.borrow_mut().pop()
}

#[gpui_kit::test]
fn frame(cx: &mut TestAppContext) {
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "known"}});
    let mut page = Page::new(cx, json!([copy]));
    // The copy inside it isn't looked up, or this would never end.
    let frames = page.window(|window, _| window.find_all_by_label("Synced block").len());
    assert_eq!(frames, 2);
    let url: SharedString = "https://example.com/browse/ABC-90".into();
    let words = page.copy_all();
    assert_eq!(words.matches("Shared").count(), 1, "{words}");
    assert!(words.contains("This text lives in another place."));
    let from = press_words(&mut page, "From ABC-90");
    assert!(from == Some(Open::Link(url.clone())));
    let edit = press_words(&mut page, "Edit in browser");
    assert!(edit == Some(Open::Browser(Some(url))));
}

#[gpui_kit::test]
fn frame_of_a_source(cx: &mut TestAppContext) {
    let source = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "s"},
        "content": [line("Mine")]});
    let mut page = Page::new(cx, json!([source]));
    assert!(page.copy_all().contains("Mine"));
    let edit = press_words(&mut page, "Edit in browser");
    assert!(edit == Some(Open::Browser(None)));
}

#[gpui_kit::test]
fn copy_without_a_source(cx: &mut TestAppContext) {
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "gone"}});
    let mut page = Page::new(cx, json!([copy]));
    let words = page.copy_all();
    assert!(
        words.contains("This text lives in another place."),
        "{words}"
    );
    assert!(!words.contains("Edit in browser"));
    let open = press_words(&mut page, "Open in browser: synced block");
    assert!(open == Some(Open::Browser(None)));
}

#[gpui_kit::test]
fn copy_that_is_looked_up(cx: &mut TestAppContext) {
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "slow"}});
    let mut page = Page::new(cx, json!([copy]));
    let words = page.copy_all();
    // It isn't known yet that the text is elsewhere.
    assert!(words.contains("Looking for this text"), "{words}");
    assert!(!words.contains("lives in another place") && !words.contains("Open in browser"));
}

#[gpui_kit::test]
fn title_for_an_address(cx: &mut TestAppContext) {
    let url = "https://example.com/7";
    let link = |text: &str| {
        json!({"type": "paragraph", "content": [{"type": "text", "text": text,
            "marks": [{"type": "link", "attrs": {"href": url}}]}]})
    };
    let card = json!({"type": "paragraph",
        "content": [{"type": "inlineCard", "attrs": {"url": url}}]});
    let mut page = Page::new(cx, json!([card, link(url), link("our rules")]));
    let labels = page.window(|window, _| {
        let all = window.find_all_by_role(Role::Link).into_iter();
        let all = all.map(|it| it.label().unwrap_or_default().to_string());
        all.collect::<Vec<_>>()
    });
    // Words that someone chose stay.
    assert_eq!(labels, ["AB-7 Rules", "AB-7 Rules", "our rules"]);
}

/// Columns are drawn below each other, with the room that their blocks have without them.
#[test]
fn room_around_columns() {
    let blocks = |content: Value| adf::read(&json!({"type": "doc", "content": content}));
    let text = json!({"type": "paragraph"});
    let heading = json!({"type": "heading", "attrs": {"level": 2}});
    let columns = |all: Value| json!({"type": "layoutSection", "content": all});
    let column = |content: Value| json!({"type": "layoutColumn", "content": content});
    let two = columns(json!([
        column(json!([heading, text])),
        column(json!([heading]))
    ]));
    let blocks = blocks(json!([text, two, text, columns(json!([]))]));
    assert_eq!(gap(Some(&blocks[0]), &blocks[1]), px(20.));
    assert_eq!(gap(Some(&blocks[1]), &blocks[2]), px(4.));
    assert_eq!(gap(Some(&blocks[2]), &blocks[3]), px(8.));
}

#[gpui_kit::test]
fn columns_take_no_more_room(cx: &mut TestAppContext) {
    let heading = json!({"type": "heading", "attrs": {"level": 2}, "content": [
        {"type": "text", "text": "Plan"}]});
    let column = |content: Value| json!({"type": "layoutColumn", "content": content});
    let columns = [
        column(json!([line("a"), line("b")])),
        column(json!([])),
        column(json!([heading, line("c")])),
    ];
    let flat = json!([line("a"), line("b"), heading, line("c")]);
    let mut page = Page::new(cx, flat);
    let height = page.whole().size.height;
    let layout = json!([{"type": "layoutSection", "content": columns}]);
    *page.blocks.borrow_mut() = blocks(layout);
    assert_eq!(page.whole().size.height, height);
}
