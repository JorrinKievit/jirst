use std::{
    collections::BTreeMap,
    sync::atomic::AtomicBool,
    time::{Duration, Instant, SystemTime},
};

use serde_json::json;

use super::*;

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn png() -> Arc<Vec<u8>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    Arc::new(STANDARD.decode(PNG).unwrap())
}

fn some_bytes(key: &str) -> Option<Arc<Vec<u8>>> {
    match key {
        "picture" | "chart" => Some(png()),
        "file" => Some(Arc::new(b"plain".to_vec())),
        _ => None,
    }
}

fn doc(content: Value) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

fn text(words: &str) -> Value {
    json!({"type": "text", "text": words})
}

fn line(words: &str) -> Value {
    json!({"type": "paragraph", "content": [text(words)]})
}

fn heading(words: &str) -> Value {
    json!({"type": "heading", "attrs": {"level": 1}, "content": [text(words)]})
}

fn link(words: &str, to: &str) -> Value {
    let mark = json!({"type": "link", "attrs": {"href": to}});
    json!({"type": "paragraph", "content": [{"type": "text", "text": words, "marks": [mark]}]})
}

fn media(id: &str) -> Value {
    json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {"id": id, "type": "file"}}]})
}

fn page(id: u64, title: &str, level: usize, content: Value) -> ExportPage {
    ExportPage {
        id,
        space: "C10".into(),
        title: title.into(),
        level,
        doc: doc(content),
        macros: Vec::new(),
        files: HashMap::new(),
        comments: Vec::new(),
    }
}

fn pack(pages: Vec<ExportPage>) -> Pack<'static> {
    Pack {
        site: SiteUrl::parse("example").unwrap(),
        pages,
        options: Options {
            contents: true,
            page_break: true,
            paper: Paper::A4,
            landscape: false,
            comments: true,
        },
        links: HashMap::new(),
        bytes: &some_bytes,
    }
}

type Written = BTreeMap<String, Vec<u8>>;

fn written(
    pack: &Pack,
    write: impl Fn(&Pack, &mut Put) -> io::Result<Report>,
) -> (BTreeMap<String, String>, Report) {
    let mut all = Written::new();
    let report = write(pack, &mut |name, bytes| {
        assert!(all.insert(name.into(), bytes.into()).is_none(), "{name}");
        Ok(())
    });
    let texts = all.into_iter();
    let texts = texts.map(|(name, it)| (name, String::from_utf8_lossy(&it).into_owned()));
    (texts.collect(), report.unwrap())
}

/// The body of all pages in one file.
fn on_paper(pack: &Pack) -> (String, Report) {
    let set = Set::new(pack, "html");
    let mut saver = Saver::new(None);
    let text = html::one_file(&set, html::For::Paper, &mut saver).unwrap();
    let body = text.split_once("<body>").unwrap().1.to_string();
    (body, set.report.into_inner())
}

/// The words between the tags.
fn words_of(html: &str) -> String {
    let parts = html
        .split('<')
        .map(|it| it.split_once('>').map_or(it, |it| it.1));
    let text = parts.collect::<Vec<_>>().join("");
    let text = text.replace("&lt;", "<").replace("&gt;", ">");
    let text = text.replace("&quot;", "\"").replace("&amp;", "&");
    text.split_whitespace().collect()
}

fn each_text(node: &Value, act: &mut impl FnMut(&str)) {
    let attrs = &node["attrs"];
    let has_text = ["status", "mention", "placeholder"].contains(&adf::kind(node));
    act(node["text"].as_str().unwrap_or_default());
    act(attrs["text"]
        .as_str()
        .filter(|_| has_text)
        .unwrap_or_default());
    adf::content(node).iter().for_each(|it| each_text(it, act));
}

#[test]
fn everything() {
    for source in [
        include_str!("../../adf/everything.json"),
        include_str!("../../adf/confluence.json"),
    ] {
        let mut page = page(1, "All", 0, json!([]));
        page.doc = serde_json::from_str(source).unwrap();
        let pack = pack(vec![page]);
        let (html, _) = on_paper(&pack);
        let (markdown, _) = written(&pack, super::markdown);
        let markdown = markdown["All.md"].replace('\\', "").replace("<br>", "");
        // Without the marks inside a word, so only the letters and numbers count.
        let letters = |it: &str| {
            it.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        };
        let (words, markdown) = (words_of(&html), letters(&markdown));
        let mut count = 0;
        each_text(&pack.pages[0].doc, &mut |it| {
            let it: String = it.split_whitespace().collect();
            assert!(words.contains(&it), "{it} in HTML");
            assert!(markdown.contains(&letters(&it)), "{it} in Markdown");
            count += 1;
        });
        assert!(count > 20);
        // The character of an emoji that only has a name.
        assert!(!html.contains(":smile:") && !markdown.contains("smile"));
        assert!(html.contains("24 Dec 2025") || html.contains("26 Dec 2025"));
        assert_eq!(
            html.matches("<table").count(),
            html.matches("</table>").count()
        );
        assert_eq!(html.matches("<div").count(), html.matches("</div>").count());
        assert_eq!(html.matches("<a ").count(), html.matches("</a>").count());
    }
}

#[test]
fn scripts_are_text() {
    let evil = "<script>alert(1)</script>";
    let quote = "red;\" onload=\"alert(1)";
    let mut page = page(
        1,
        evil,
        0,
        json!([
            line(evil),
            link("run", "javascript:alert(1)"),
            link("quote", "https://example.com/\" onclick=\"alert(1)"),
            {"type": "inlineCard", "attrs": {"url": "javascript:alert(2)"}},
            {"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": [
                {"type": "textColor", "attrs": {"color": quote}},
                {"type": "backgroundColor", "attrs": {"color": "url(https://example.com/x)"}}]}]},
            {"type": "panel", "attrs": {"panelType": "custom", "panelColor": quote, "panelIconText": evil},
             "content": [line("p")]},
            {"type": "expand", "attrs": {"title": evil}, "content": [line("e")]},
            {"type": "codeBlock", "content": [text(evil)]},
            {"type": "table", "content": [{"type": "tableRow", "content": [
                {"type": "tableCell", "attrs": {"background": quote}, "content": [line("c")]}]}]},
            {"type": "mediaSingle", "content": [{"type": "media", "attrs": {
                "id": "picture", "alt": quote}, "marks": [
                {"type": "border", "attrs": {"size": 2, "color": quote}},
                {"type": "link", "attrs": {"href": "javascript:alert(3)"}}]}]},
            {"type": "extension", "attrs": {"extensionKey": evil}},
            {"type": evil},
        ]),
    );
    page.comments.push(ExportComment {
        by: evil.into(),
        at: evil.into(),
        about: Some(evil.into()),
        resolved: false,
        level: 0,
        doc: doc(json!([line(evil)])),
    });
    let pack = pack(vec![page]);
    let (files, _) = written(&pack, super::html);
    let html = files.iter().find(|it| it.0.ends_with(".html")).unwrap().1;
    assert!(!html.contains("<script"), "{html}");
    assert!(html.matches("&lt;script&gt;").count() >= 9);
    for tag in html
        .split('<')
        .filter_map(|it| it.split_once('>'))
        .map(|it| it.0)
    {
        // Between quotes everything is a value.
        let names: String = tag.split('"').step_by(2).collect();
        assert!(
            !names.contains("onload") && !names.contains("onclick"),
            "{tag}"
        );
        assert!(
            !tag.contains("javascript:") && !tag.contains("url("),
            "{tag}"
        );
    }
    assert!(
        html.contains("javascript:alert(2)"),
        "the address is there as text"
    );

    let (files, _) = written(&pack, super::markdown);
    let markdown = files.iter().find(|it| it.0.ends_with(".md")).unwrap().1;
    assert!(!markdown.contains("](javascript"), "{markdown}");
    let outside_code: String = markdown.split("```").step_by(2).collect();
    assert_eq!(
        outside_code.matches("<script").count(),
        outside_code.matches("\\<script").count()
    );
}

#[test]
fn links_between_pages() {
    let site = "https://example.atlassian.net/wiki";
    let pages = || {
        vec![
            page(
                11,
                "First",
                1,
                json!([
                    link("in", &format!("{site}/spaces/C10/pages/12/Second#More-words.1")),
                    link("relative", "/wiki/spaces/C10/pages/12"),
                    link("title", &format!("{site}/display/C10/Second+one")),
                    link("gone", &format!("{site}/spaces/C10/pages/12#Nothing")),
                    link("version", &format!("{site}/pages/viewpage.action?pageId=12&pageVersion=3")),
                    link("out", &format!("{site}/spaces/C10/pages/99")),
                    link("here", "#Own-place"),
                    heading("Own place"),
                    {"type": "paragraph", "content": [
                        {"type": "inlineCard", "attrs": {"url": format!("{site}/spaces/C10/pages/12")}}]},
                ]),
            ),
            page(
                12,
                "Second one",
                2,
                json!([heading("More words"), heading("More words")]),
            ),
        ]
    };
    let pack = pack(pages());
    let (html, _) = on_paper(&pack);
    for expected in [
        "<a href=\"#p1-1\">in</a>",
        "<a href=\"#p1\">relative</a>",
        "<a href=\"#p1\">title</a>",
        "<a href=\"#p1\">gone</a>",
        "<a href=\"https://example.atlassian.net/wiki/pages/viewpage.action?pageId=12&amp;pageVersion=3\">version</a>",
        "<a href=\"https://example.atlassian.net/wiki/spaces/C10/pages/99\">out</a>",
        "<a href=\"#p0-0\">here</a>",
        "<a href=\"#p1\">Second one</a>",
        // The list of contents, and the levels counted from the highest page.
        "margin-left:24px\"><a href=\"#p1\">Second one</a>",
        "<h1><a id=\"p0\" name=\"p0\"></a>First</h1>",
        "<h2><a id=\"p1\" name=\"p1\"></a>Second one</h2>",
        "<h3><a id=\"p1-1\" name=\"p1-1\"></a>More words</h3>",
    ] {
        assert!(html.contains(expected), "{expected}\n{html}");
    }
    let (files, _) = written(&pack, super::html);
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        ["First.html", "Second one.html", "index.html"]
    );
    assert!(files["First.html"].contains("<a href=\"Second%20one.html#p1-1\">in</a>"));
    assert!(files["First.html"].contains("<a href=\"#p0-0\">here</a>"));
    assert!(files["Second one.html"].contains("<h1><a id=\"p1-1\""));
    assert!(files["index.html"].contains("<a href=\"Second%20one.html\">Second one</a>"));
    let (files, _) = written(&pack, super::markdown);
    assert!(files["First.md"].contains("[in](Second%20one.md#more-words-1)"));
    assert!(files["First.md"].contains("[here](#own-place)"));
    assert_eq!(
        files["index.md"],
        "# Contents\n\n- [First](First.md)\n  - [Second one](Second%20one.md)\n"
    );

    let mut pack = self::pack(pages());
    pack.options.contents = false;
    assert!(!on_paper(&pack).0.contains("Contents"));
    assert!(!written(&pack, super::html).0.contains_key("index.html"));
}

#[test]
fn macros() {
    let node = |key: &str, body: Value| match body.is_null() {
        true => json!({"type": "extension", "attrs": {"extensionKey": key}}),
        false => {
            json!({"type": "bodiedExtension", "attrs": {"extensionKey": key}, "content": body})
        }
    };
    let nodes = [
        node("children", Value::Null),
        node("details", json!([heading("Same"), line("inside")])),
        node("toc", Value::Null),
        node("loop", Value::Null),
        json!({"type": "extension", "attrs": {
            "extensionType": "com.atlassian.chart", "extensionKey": "chart:default"}}),
        node("nobody", Value::Null),
        heading("Same"),
        json!({"type": "paragraph", "content": [
            {"type": "inlineExtension", "attrs": {"extensionKey": "in-line"}}]}),
    ];
    let mut page = page(1, "P", 0, json!(nodes));
    let blocks = adf::read(&page.doc);
    let of = |at: usize| match &blocks[at] {
        Block::Macro(it) | Block::Chart(it) => it.clone(),
        Block::Paragraph { text, .. } => match &text[0] {
            adf::Inline::Macro(it) => it.clone(),
            _ => panic!("no macro"),
        },
        _ => panic!("no macro"),
    };
    let result = |content: Value| adf::read(&doc(content));
    page.macros = vec![
        (of(0), result(json!([heading("Same"), line("a child")]))),
        (of(1), of(1).bodies[0].clone()),
        (of(2), result(json!([link("to the second", "#Same.1")]))),
        (of(3), result(json!([line("again"), nodes[3]]))),
        (of(4), result(json!([media("chart")]))),
        (
            of(7),
            result(json!([
                line("one"),
                line("two"),
                {"type": "codeBlock", "content": [text("let x;")]},
                {"type": "blockCard", "attrs": {"url": "https://example.com/card"}},
                node("nobody", Value::Null),
                {"type": "syncBlock", "attrs": {"resourceId": "r"}},
            ])),
        ),
    ];
    let pack = pack(vec![page]);
    let (html, report) = on_paper(&pack);
    // Not the heading of the result, which isn't in the page.
    assert!(html.contains("<h1>Same</h1><p>a child</p>"), "{html}");
    assert!(html.contains("<h1><a id=\"p0-0\" name=\"p0-0\"></a>Same</h1><p>inside</p>"));
    assert!(html.contains("<h1><a id=\"p0-1\" name=\"p0-1\"></a>Same</h1>"));
    assert!(html.contains("<a href=\"#p0-1\">to the second</a>"));
    assert_eq!(html.matches("again").count(), DEEPEST_RESULT);
    assert!(html.contains("<img src=\"files/Picture.png\""));
    assert!(html.contains("<p>one two <code>let x;</code> <a href=\"https://example.com/card\">"));
    let left_out: Vec<_> = report.left_out.iter().map(|it| &*it.what).collect();
    assert_eq!(
        left_out,
        ["loop macro", "nobody macro", "nobody macro", "Synced text"]
    );
    assert!(html.contains("[nobody macro isn't in this export]"));
    let (files, other) = written(&pack, super::markdown);
    assert_eq!(other, report);
    assert!(files["P.md"].contains("a child") && files["P.md"].contains("one two `let x;` "));
}

#[test]
fn pictures_and_files() {
    let group =
        json!({"type": "mediaGroup", "content": [{"type": "media", "attrs": {"id": "file"}}]});
    let external = json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {
        "type": "external", "url": "https://example.com/a.png", "alt": "Elsewhere"}}]});
    let content = json!([
        media("picture"),
        media("picture"),
        group,
        media("gone"),
        external
    ]);
    let names = [
        ("picture", "My #1.png"),
        ("file", "notes.html"),
        ("gone", "gone.png"),
    ];
    let names: HashMap<_, _> = names.map(|(id, name)| (id.into(), name.into())).into();
    let mut pages = vec![page(1, "A", 0, content.clone()), page(2, "B", 0, content)];
    pages.iter_mut().for_each(|it| it.files = names.clone());
    let pack = pack(pages);
    let (files, report) = written(&pack, super::html);
    let names: Vec<_> = files.keys().map(|it| &**it).collect();
    assert_eq!(
        names,
        [
            "A.html",
            "B.html",
            "files/My #1.png",
            "files/notes.html",
            "index.html"
        ]
    );
    for page in ["A.html", "B.html"] {
        assert_eq!(
            files[page]
                .matches("<img src=\"files/My%20%231.png\"")
                .count(),
            2
        );
        assert!(files[page].contains("<a href=\"files/notes.html\">notes.html</a>"));
        assert!(files[page].contains("[gone.png isn't in this export]"));
        // Opening the file asks nothing of another site.
        assert!(files[page].contains("<a href=\"https://example.com/a.png\">Elsewhere</a>"));
    }
    let left_out: Vec<_> = report
        .left_out
        .iter()
        .map(|it| (&*it.page, &*it.what))
        .collect();
    let expected = [
        ("A", "gone.png"),
        ("A", "Elsewhere"),
        ("B", "gone.png"),
        ("B", "Elsewhere"),
    ];
    assert_eq!(left_out, expected);
    let (files, _) = written(&pack, super::markdown);
    assert!(
        files["A.md"].contains("![My #1.png](files/My%20%231.png)"),
        "{}",
        files["A.md"]
    );
    assert!(files["A.md"].contains("[notes.html](files/notes.html)"));

    let mut word = Vec::new();
    let report = super::word(&pack, &mut word).unwrap();
    assert!(report.left_out.iter().any(|it| it.what == "notes.html"));
    let word = String::from_utf8(word).unwrap();
    assert_eq!(
        word.matches("Content-Location: file:///C:/export/files/")
            .count(),
        1
    );
    assert!(word.replace("\r\n", "").contains(PNG));
    assert!(word.ends_with("------=_Jirst_Part--\r\n"));
    let mut parts = word.split("\r\n\r\n");
    let text = parts.nth(2).unwrap().replace("\r\n", "");
    use base64::{Engine, engine::general_purpose::STANDARD};
    let text = String::from_utf8(STANDARD.decode(text).unwrap()).unwrap();
    assert!(text.contains("<img src=\"files/My%20%231.png\" alt=\"\" width=\"1\" height=\"1\""));
}

#[test]
fn an_error_stops_it() {
    let pack = pack(vec![
        page(1, "A", 0, json!([media("picture"), media("file")])),
        page(2, "B", 0, json!([])),
    ]);
    let asked = std::cell::Cell::new(0);
    let bytes = |key: &str| {
        asked.set(asked.get() + 1);
        some_bytes(key)
    };
    let pack = Pack {
        bytes: &bytes,
        ..pack
    };
    for write in [super::html, super::markdown] {
        let mut names = Vec::new();
        let result = write(&pack, &mut |name, _| {
            names.push(name.to_string());
            match name.starts_with("files/") {
                true => Err(io::ErrorKind::StorageFull.into()),
                false => Ok(()),
            }
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::StorageFull);
        assert_eq!(asked.replace(0), 1, "nothing is asked after the error");
        assert_eq!(names.len(), 2, "the list of contents and the picture");
    }
}

#[test]
fn strange_titles() {
    let long = "x".repeat(300);
    let titles = [
        "CON",
        "a/b",
        &long,
        "🚀 go",
        "a_b",
        "Index",
        "",
        "same",
        "SAME",
        "..",
        "caf\u{e9}",
        "cafe\u{301}",
    ];
    let pages = titles.iter().enumerate();
    let pages = pages.map(|(at, title)| page(at as u64 + 1, title, 0, json!([media("picture")])));
    let pack = pack(pages.collect());
    for (ending, write) in [
        (
            "html",
            super::html as fn(&Pack, &mut Put) -> io::Result<Report>,
        ),
        ("md", super::markdown),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(&pack, &mut in_folder(dir.path())).unwrap();
        let names = fs::read_dir(dir.path()).unwrap();
        let names: HashSet<_> = names
            .map(|it| it.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), titles.len() + 2, "{names:?}");
        for name in [
            "_CON",
            "a_b",
            "a_b (1)",
            "🚀 go",
            "Index (1)",
            "same",
            "SAME (1)",
            "Untitled",
            "Untitled (1)",
            "caf\u{e9}",
            "cafe\u{301} (1)",
        ] {
            assert!(
                names.contains(&format!("{name}.{ending}")),
                "{name} in {names:?}"
            );
        }
        assert!(names.iter().all(|it| it.len() <= 160));
        // A file that is there stays as it was.
        let again = write(&pack, &mut in_folder(dir.path()));
        assert_eq!(again.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    }
}

fn table(rows: &[&[&str]]) -> Value {
    let cell = |it: &&str| json!({"type": "tableCell", "content": [line(it)]});
    let row = |row: &&[&str]| {
        let cells: Vec<_> = row.iter().map(cell).collect();
        json!({"type": "tableRow", "content": cells})
    };
    json!({"type": "table", "content": rows.iter().map(row).collect::<Vec<_>>()})
}

#[test]
fn wide_tables() {
    let small = |html: &str| {
        let size = html.split_once("font-size:")?.1.split_once("pt")?.0;
        size.parse::<f32>().ok()
    };
    let on = |columns: usize, landscape: bool| {
        let row = vec!["elephants"; columns];
        let mut pack = self::pack(vec![page(1, "Wide", 0, json!([table(&[&row])]))]);
        pack.options.landscape = landscape;
        let (html, report) = on_paper(&pack);
        (small(&html), html.contains("grid tight"), report.too_wide)
    };
    // In Word a second class takes the borders away.
    let row = vec!["elephants"; 16];
    let pack = pack(vec![page(1, "Wide", 0, json!([table(&[&row])]))]);
    let set = Set::new(&pack, "doc");
    let word = html::one_file(&set, html::For::Word, &mut Saver::new(None)).unwrap();
    assert!(word.contains("<table class=\"grid\" style=\"font-size:6.0pt;"));
    assert_eq!(on(3, false), (None, false, vec![]));
    let (size, tight, too_wide) = on(10, false);
    assert!(
        (6.0..11.).contains(&size.unwrap()) && !tight && too_wide.is_empty(),
        "{size:?}"
    );
    assert_eq!(on(16, false), (Some(6.), true, vec!["Wide".to_string()]));
    let (size, tight, too_wide) = on(16, true);
    assert!(
        (6.0..11.).contains(&size.unwrap()) && !tight && too_wide.is_empty(),
        "{size:?}"
    );
}

#[test]
fn tables() {
    let cell = |kind: &str, columns: u16, rows: u16, words: &str| {
        let attrs = json!({"colspan": columns, "rowspan": rows, "background": "#deebff",
            "colwidth": vec![100; columns.into()]});
        json!({"type": kind, "attrs": attrs, "content": [line(words)]})
    };
    let row = |cells: Value| json!({"type": "tableRow", "content": cells});
    let of = |rows: Value| {
        let attrs = json!({"isNumberColumnEnabled": true});
        let table = json!({"type": "table", "attrs": attrs, "content": rows});
        let pack = pack(vec![page(1, "T", 0, json!([table]))]);
        (
            on_paper(&pack).0,
            written(&pack, super::markdown).0["T.md"].clone(),
        )
    };
    let (html, markdown) = of(json!([
        row(json!([
            cell("tableHeader", 1, 1, "H|1"),
            cell("tableHeader", 2, 1, "H2")
        ])),
        row(json!([
            cell("tableCell", 1, 2, "down"),
            cell("tableCell", 1, 1, "b"),
            cell("tableCell", 1, 2, "c")
        ])),
        row(json!([cell("tableCell", 1, 1, "d")])),
    ]));
    assert!(html.contains("<thead><tr><th></th><th style=\"background-color:#deebff\"><p>H|1"));
    assert!(html.contains("</tr></thead><tbody><tr><td class=\"number\">1</td><td rowspan=\"2\""));
    assert!(html.contains("width:342px;table-layout:fixed;"));
    assert_eq!(html.matches("<col style=\"width:100.0px\">").count(), 3);
    let expected = "| H\\|1 | H2 |  |\n| --- | --- | --- |\n| down | b | c |\n|  | d |  |\n";
    assert_eq!(markdown.trim_start_matches("# T\n\n"), expected);
    // A backslash at the end stays one.
    let cell_of = |content: Value| json!({"type": "tableCell", "content": content});
    let folder = line("C:\\temp\\");
    let two =
        json!({"type": "paragraph", "content": [text("a\\"), {"type": "hardBreak"}, text("b")]});
    let (_, markdown) = of(json!([row(json!([cell_of(json!([folder, two]))]))]));
    let back = &adf::from_file(&markdown).unwrap().blocks[1]["content"][1]["content"][0];
    assert_eq!(adf::plain(back), "C:\\temp\\ a\\ b", "{markdown}");
    // A header that goes on below the head can't be in a head of its own.
    let (html, _) = of(json!([
        row(json!([
            cell("tableHeader", 1, 2, "a"),
            cell("tableHeader", 1, 1, "b")
        ])),
        row(json!([cell("tableCell", 1, 1, "c")])),
    ]));
    assert!(!html.contains("<thead>"));
    // As damaged as they come.
    let (html, _) = of(json!([
        row(json!([cell("tableCell", 1, 65535, "x")])),
        {},
        5
    ]));
    assert!(html.ends_with("</tbody></table></body></html>"));
}

#[test]
fn markdown_reads_back() {
    let mark =
        |words: &str, kind: &str| json!({"type": "text", "text": words, "marks": [{"type": kind}]});
    let content = json!([
        line("<b> &amp; [x]: https://example.com ![no](x) </b> a | b 1. * _ `"),
        line("[name]: address"),
        line("==="),
        {"type": "heading", "attrs": {"level": 2}, "content": [text("one"), {"type": "hardBreak"}, text("two")]},
        {"type": "paragraph", "content": [text("a | b"), {"type": "hardBreak"}, text("--- | ---")]},
        {"type": "paragraph", "content": [text("one"), {"type": "hardBreak"}, text("two")]},
        {"type": "paragraph", "content": [mark("bold", "strong"), mark("slanted", "em"), text(" H"),
            {"type": "text", "text": "2", "marks": [{"type": "subsup", "attrs": {"type": "sub"}}]},
            text("O "), mark("under", "underline")]},
        {"type": "paragraph", "content": [text("Look!"),
            {"type": "text", "text": "here", "marks": [
                {"type": "link", "attrs": {"href": "https://example.com/"}}]}]},
    ]);
    let pack = pack(vec![page(1, "T", 0, content.clone())]);
    let (files, _) = written(&pack, super::markdown);
    let back = adf::from_file(&files["T.md"]).unwrap().blocks;
    let expected = content.as_array().unwrap();
    assert_eq!(back.len(), expected.len() + 1, "{}", files["T.md"]);
    for (back, expected) in back[1..].iter().zip(expected) {
        assert!(
            adf::same(back, expected),
            "{back}\n{expected}\n{}",
            files["T.md"]
        );
    }
}

#[test]
fn comments_are_a_choice() {
    let mut page = page(1, "P", 0, json!([line("text")]));
    let comment = |level, resolved, about: Option<&str>, words| ExportComment {
        by: "Kim".into(),
        at: "3 Dec 2026".into(),
        about: about.map(str::to_string),
        resolved,
        level,
        doc: doc(json!([line(words)])),
    };
    page.comments = vec![
        comment(0, true, Some("the words"), "first"),
        comment(1, false, None, "an answer"),
    ];
    let mut pack = pack(vec![page]);
    let (html, _) = on_paper(&pack);
    assert!(html.contains("Kim, 3 Dec 2026, about “the words”, resolved</p><p>first</p>"));
    assert!(html.contains("margin-left:24px\"><p class=\"about\">Kim, 3 Dec 2026</p>"));
    let markdown = &written(&pack, super::markdown).0["P.md"];
    assert!(
        markdown.contains("> **Kim, 3 Dec 2026**\n>\n> an answer"),
        "{markdown}"
    );
    pack.options.comments = false;
    assert!(!on_paper(&pack).0.contains("Kim"));
    assert!(!written(&pack, super::markdown).0["P.md"].contains("Kim"));
}

/// The temporary folders of exports whose first page has this title.
fn folders_with(title: &str) -> usize {
    let entries = fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    let is_it = |path: std::path::PathBuf| {
        let text = fs::read_to_string(path.join("pages.html"));
        text.is_ok_and(|it| it.contains(title))
    };
    entries.filter(|it| is_it(it.path())).count()
}

/// A program that starts another one and never ends.
fn hanging(folder: &Path) -> std::path::PathBuf {
    #[cfg(windows)]
    let (name, script) = ("hang.cmd", "ping -n 1000 127.0.0.1 >nul\r\n".to_string());
    #[cfg(unix)]
    let (name, script) = {
        let place = folder.join("child").display().to_string();
        (
            "hang.sh",
            format!("#!/bin/sh\nsleep 1000 &\necho $! > '{place}'\nwait\n"),
        )
    };
    let path = folder.join(name);
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

#[test]
fn browser_hangs() {
    let dir = tempfile::tempdir().unwrap();
    let browser = hanging(dir.path());
    let to = dir.path().join("out.pdf");
    fs::write(&to, "what was there").unwrap();
    let pack = pack(vec![page(1, "C10 hangs", 0, json!([line("x")]))]);
    let stop = AtomicBool::new(false);
    let limit = Duration::from_millis(1500);
    let result = pdf::pdf_within(&pack, &to, Some(&browser), &stop, limit);
    assert!(matches!(result, Err(PdfError::TooLong)));
    // The other program works in that folder, so on Windows the folder stays as long as it runs.
    assert_eq!(folders_with("C10 hangs"), 0);
    assert_eq!(fs::read_to_string(&to).unwrap(), "what was there");
    #[cfg(unix)]
    {
        let child = fs::read_to_string(dir.path().join("child")).unwrap();
        let runs = || {
            let state = fs::read_to_string(format!("/proc/{}/stat", child.trim()));
            state.is_ok_and(|it| !it.contains(") Z "))
        };
        let start = Instant::now();
        while runs() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!runs());
    }
    // Someone who stops it doesn't wait for the limit.
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let result = pdf(&pack, &to, Some(&browser), &stop);
        assert!(matches!(result, Err(PdfError::Stopped)));
    });
    assert!(start.elapsed() < Duration::from_secs(30));
    assert_eq!(folders_with("C10 hangs"), 0);
}

#[test]
fn no_browser() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("out.pdf");
    let pack = pack(vec![page(1, "C10 none", 0, json!([line("x")]))]);
    let stop = AtomicBool::new(false);
    let error = pdf(&pack, &to, None, &stop).err().unwrap();
    assert_eq!(
        error.to_string(),
        "Install Edge or Chrome, or export HTML and print it"
    );
    // One that ends without a PDF.
    let other = std::env::current_exe().unwrap();
    let error = pdf(&pack, &to, Some(&other), &stop).err().unwrap();
    assert!(matches!(error, PdfError::Browser));
    assert!(!to.exists());
    assert_eq!(folders_with("C10 none"), 0);
}

#[test]
fn old_folders_go() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["jirst-pdf-1", "other"] {
        fs::create_dir(dir.path().join(name)).unwrap();
        fs::write(dir.path().join(name).join("pages.html"), "x").unwrap();
    }
    let hour = Duration::from_secs(3600);
    pdf::clean_up_before(SystemTime::now() - hour, dir.path());
    assert!(
        dir.path().join("jirst-pdf-1").exists(),
        "it can still be busy"
    );
    pdf::clean_up_before(SystemTime::now() + hour, dir.path());
    assert!(!dir.path().join("jirst-pdf-1").exists());
    assert!(dir.path().join("other").exists());
}

/// With the browser of this computer. Without one there is nothing to test, except on Windows,
/// which always has Edge.
#[test]
fn on_windows() {
    let Some(browser) = find_browser() else {
        if cfg!(windows) {
            panic!("Edge isn't where it should be");
        }
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("é 日 😀.pdf");
    let mut pack = pack(vec![
        page(1, "C10 é", 0, json!([line("日本 😀 é"), media("picture")])),
        page(2, "Two", 0, json!([line("second")])),
    ]);
    pack.options.contents = false;
    let report = pdf(&pack, &to, Some(&browser), &AtomicBool::new(false)).unwrap();
    assert_eq!(report, Report::default());
    let bytes = fs::read(&to).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    let pages = text.matches("/Type /Page").count() - text.matches("/Type /Pages").count();
    assert_eq!(pages, 2);
    assert!(text.contains("/Subtype /Image"));
    assert_eq!(folders_with("C10 é"), 0);
}

#[test]
fn picture_that_goes_away() {
    let asked = std::cell::Cell::new(0);
    let once = |_: &str| {
        asked.set(asked.get() + 1);
        (asked.get() == 1).then(png)
    };
    let of = |id, title| {
        let mut page = page(id, title, 0, json!([media("picture")]));
        page.files = [("picture".to_string(), "my.png".to_string())].into();
        page
    };
    let pack = Pack {
        bytes: &once,
        ..pack(vec![of(1, "A"), of(2, "B")])
    };
    let report = super::word(&pack, &mut Vec::new()).unwrap();
    let left_out: Vec<_> = report
        .left_out
        .iter()
        .map(|it| (&*it.page, &*it.what))
        .collect();
    assert_eq!(left_out, [("A", "my.png"), ("B", "my.png")]);
}

#[test]
fn anchors_in_results() {
    let anchor = json!({"type": "paragraph", "content": [{"type": "inlineExtension", "attrs": {
        "extensionKey": "anchor", "parameters": {"macroParams": {"": {"value": "here"}}}}}]});
    let include = json!({"type": "extension", "attrs": {"extensionKey": "include"}});
    let mut page = page(
        1,
        "P",
        0,
        json!([include, anchor, anchor, link("go", "#here")]),
    );
    let blocks = adf::read(&page.doc);
    let Block::Macro(it) = &blocks[0] else {
        panic!("no macro")
    };
    page.macros = vec![(it.clone(), adf::read(&doc(json!([anchor]))))];
    let (html, _) = on_paper(&pack(vec![page]));
    assert_eq!(html.matches("id=\"p0-0\"").count(), 1);
    assert!(
        html.contains("<p></p><p><a id=\"p0-0\" name=\"p0-0\"></a></p>"),
        "{html}"
    );
}

#[test]
fn room_of_a_cell() {
    let picture = json!({"type": "mediaSingle", "attrs": {"width": 550, "widthType": "pixel"},
        "content": [{"type": "media", "attrs": {"id": "picture"}}]});
    let cell = |columns: usize, widths: Value, content: &Value| {
        let attrs = json!({"colspan": columns, "colwidth": widths});
        json!({"type": "tableCell", "attrs": attrs, "content": [content]})
    };
    let row = |cells: Value| json!({"type": "tableRow", "content": cells});
    let width = |rows: Value| {
        let table = json!({"type": "table", "content": rows});
        let (html, _) = on_paper(&pack(vec![page(1, "T", 0, json!([table]))]));
        let width = html
            .split_once("<img ")
            .unwrap()
            .1
            .split_once(" width=\"")
            .unwrap()
            .1;
        width.split_once('"').unwrap().0.parse::<f32>().unwrap()
    };
    let x = line("x");
    // 600 of the 700 pixels are about 550 of the paper.
    let wide = width(json!([row(json!([
        cell(1, json!([100]), &x),
        cell(1, json!([600]), &picture)
    ]))]));
    assert!((530.0..550.).contains(&wide), "{wide}");
    let narrow = width(json!([row(json!([
        cell(1, json!([100]), &picture),
        cell(1, json!([600]), &x)
    ]))]));
    assert!((70.0..92.).contains(&narrow), "{narrow}");
    // One without a width gets what is left, not the 40 pixels that a sum of 200 leaves.
    let rest = width(json!([row(json!([
        cell(1, json!([200]), &x),
        cell(1, json!([0]), &picture)
    ]))]));
    assert!((400.0..440.).contains(&rest), "{rest}");
    // Over all columns, and below a cell that goes on.
    let all = width(json!([
        row(json!([cell(1, json!([]), &x), cell(1, json!([]), &x)])),
        row(json!([cell(2, json!([]), &picture)])),
    ]));
    assert_eq!(all, 550.);
}

#[test]
fn tables_and_columns_in_word() {
    let column = json!({"type": "layoutColumn", "attrs": {"width": 100}, "content": [line("c")]});
    let layout = json!({"type": "layoutSection", "content": [column]});
    let pack = pack(vec![page(
        1,
        "P",
        0,
        json!([layout, layout, table(&[&["t"]])]),
    )]);
    let set = Set::new(&pack, "doc");
    let word = html::one_file(&set, html::For::Word, &mut Saver::new(None)).unwrap();
    // Word would make one table of them.
    assert!(!word.contains("</table><table"));
    assert_eq!(word.matches("</table><p ").count(), 3);
}

#[test]
fn list_of_pages_in_markdown() {
    let index = |levels: &[usize]| {
        let pages = levels.iter().zip(1..);
        let pages = pages.map(|(level, id)| page(id, &id.to_string(), *level, json!([])));
        written(&pack(pages.collect()), super::markdown).0["index.md"].clone()
    };
    let start = "# Contents\n\n";
    assert_eq!(index(&[3, 1]), format!("{start}- [1](1.md)\n- [2](2.md)\n"));
    assert_eq!(
        index(&[1, 4, 4, 2]),
        format!("{start}- [1](1.md)\n  - [2](2.md)\n  - [3](3.md)\n  - [4](4.md)\n")
    );
}

#[test]
fn heading_with_the_words_of_the_title() {
    let to = "https://example.atlassian.net/wiki/spaces/C10/pages/1#Setup";
    let content = json!([link("go", to), heading("Setup 1"), heading("Setup")]);
    let (files, _) = written(&pack(vec![page(1, "Setup", 0, content)]), super::markdown);
    assert!(
        files["Setup.md"].contains("[go](#setup-2)"),
        "{}",
        files["Setup.md"]
    );
}

#[test]
fn zip_reads_back() {
    let pack = pack(vec![page(
        1,
        "Été",
        0,
        json!([line("a"), media("picture")]),
    )]);
    let mut out = io::Cursor::new(Vec::new());
    let report = in_zip(&mut out, |put| html(&pack, put)).unwrap();
    assert_eq!(report.left_out, []);
    let mut zip = zip::ZipArchive::new(out).unwrap();
    let names = (0..zip.len()).map(|at| zip.by_index(at).unwrap().name().unwrap().to_string());
    let mut names: Vec<_> = names.collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().any(|it| it.starts_with(FILES)), "{names:?}");
    let mut text = String::new();
    io::Read::read_to_string(&mut zip.by_name("Été.html").unwrap(), &mut text).unwrap();
    assert!(text.contains("files/"));
    // What stops an export stops the zip.
    let full = in_zip(io::Cursor::new(Vec::new()), |put| {
        put("a", b"a")?;
        Err(io::ErrorKind::StorageFull.into())
    });
    assert_eq!(full.unwrap_err().kind(), io::ErrorKind::StorageFull);
}
