//! Files, web pages and smart links. "Measured" is what `export_view` made of the files in the
//! space C55 of the test site on 2026-12-28.

use super::*;
use crate::{
    adf::Media,
    edits::waiting_id,
    wiki::{AboutFile, FilesOf, edits::FileBytes},
};

const HOST: u64 = 10;
const OTHER: u64 = 11;
const SITE: &str = "https://example.atlassian.net/wiki";

fn file(id: &str, page: u64, minute: u32, size: u64, kind: &str) -> FileOf {
    FileOf {
        id: format!("att{id}"),
        page,
        name: id.into(),
        kind: kind.into(),
        media: format!("m-{id}"),
        version: Version {
            number: 1,
            at: format!("2026-12-28T01:{minute:02}:00Z").parse().unwrap(),
        },
        about: AboutFile {
            size: Some(size),
            by: Some(ME.into()),
            comment: String::new(),
        },
    }
}

/// The pages and files of the space C55, with the labels that they have there.
fn site() -> Copy {
    let mut copy = empty();
    let space = space(7, "C55", "C55 files", Some(1));
    copy.store.put_spaces(&[space]).unwrap();
    copy.put(&[
        page(1, "Home", None),
        page(HOST, "C55 host", Some(1)),
        page(OTHER, "C55 other", Some(1)),
    ]);
    let files = [
        file("b-roof.png", HOST, 1, 90, "image/png"),
        file("A-plan.png", HOST, 2, 400, "image/png"),
        // The second version of it.
        file("notes.txt", HOST, 7, 1500, "text/plain"),
        file("my, list.txt", HOST, 4, 20, "text/plain"),
        file("doc.pdf", HOST, 5, 14, "application/pdf"),
        file("other.png", OTHER, 6, 100, "image/png"),
    ];
    copy.store.put_files(&files).unwrap();
    let labels = |id: &str, all: &[&str]| {
        let all = all.iter().map(|it| it.to_string()).collect::<Vec<_>>();
        (format!("att{id}"), all)
    };
    let labels = [
        labels("b-roof.png", &["red", "big"]),
        labels("A-plan.png", &["red"]),
        labels("notes.txt", &["big"]),
        labels("my, list.txt", &[]),
        labels("doc.pdf", &[]),
        labels("other.png", &[]),
    ];
    copy.store.put_file_labels(&labels, copy.now.at).unwrap();
    copy
}

fn name_in(blocks: &[Block]) -> String {
    match blocks {
        [Block::Paragraph { text, .. }] => match &text[..] {
            [Inline::Media(it)] => it.name.clone().unwrap(),
            _ => panic!("another line"),
        },
        _ => panic!("another block"),
    }
}

impl Copy {
    fn table_of(&self, key: &str, params: &[(&str, &str)]) -> Table {
        match self.out(HOST, key, params) {
            Out::Table(it) => it,
            Out::Problem(why) => panic!("{why}"),
            _ => panic!("{params:?}"),
        }
    }

    fn files(&self, params: &[(&str, &str)]) -> Vec<String> {
        let rows = self.table_of("attachments", params).rows;
        let names = rows.iter().map(|it| match &it.cells[0] {
            Cell::Value { blocks, .. } => name_in(blocks),
            _ => panic!(),
        });
        names.collect()
    }

    fn gallery(&self, params: &[(&str, &str)]) -> Vec<String> {
        match self.out(HOST, "gallery", params) {
            Out::Gallery(it) => {
                let names = it.pictures.into_iter().map(|it| it.file.name.unwrap());
                names.collect()
            }
            _ => panic!("{params:?}"),
        }
    }

    fn why(&self, key: &str, params: &[(&str, &str)]) -> String {
        match self.out(HOST, key, params) {
            Out::Problem(why) => why,
            _ => panic!("{key} {params:?} shows something"),
        }
    }

    fn card(&self, on: u64, url: &str, embed: bool) -> Out {
        let one = link_of(url, embed, &self.site).unwrap();
        work_out(&one, &self.around(on)).unwrap()
    }
}

/// Measured.
#[test]
fn files_macro_with_patterns() {
    let copy = site();
    let (roof, plan, notes) = ("b-roof.png", "A-plan.png", "notes.txt");
    let (list, pdf) = ("my, list.txt", "doc.pdf");
    for (params, names) in [
        // The oldest first, although the help says the newest.
        (&[][..], &[roof, plan, list, pdf, notes][..]),
        (&[("patterns", ".*png")], &[roof, plan]),
        // It has to fit the whole name, and capitals count.
        (&[("patterns", "png")], &[]),
        (&[("patterns", ".*PNG,.*txt")], &[list, notes]),
        (&[("labels", "red,big")], &[roof]),
        (&[("labels", "red")], &[roof, plan]),
        (&[("labels", "nope")], &[]),
        (&[("sortBy", "name")], &[plan, roof, pdf, list, notes]),
        (
            &[("sortBy", "name"), ("sortOrder", "descending")],
            &[notes, list, pdf, roof, plan],
        ),
        (&[("sortBy", "size")], &[pdf, list, roof, plan, notes]),
        (
            &[("sortBy", "createddate")],
            &[roof, plan, list, pdf, notes],
        ),
        (
            &[("sortOrder", "descending")],
            &[notes, pdf, list, plan, roof],
        ),
        (&[("page", "C55 other")], &["other.png"]),
    ] {
        assert_eq!(copy.files(params), names, "{params:?}");
    }
    let why = copy.why("attachments", &[("patterns", ".*(png")]);
    assert_eq!(why, "Jirst can't read the pattern “.*(png”.");
    let why = copy.why("attachments", &[("page", "No such page")]);
    assert!(why.contains("or you can't see it"), "{why}");
    let table = copy.table_of("attachments", &[]);
    assert_eq!(table.gaps, None);
    assert_eq!(table.files, Some(FilesOf::Page(HOST)));
    assert_eq!(
        Out::Table(table).spoken().unwrap(),
        "Files on this page, 5 items"
    );
}

#[test]
fn files_of_a_space() {
    let copy = site();
    let table = copy.table_of("space-attachments", &[]);
    let names = table.rows.iter().map(|it| match &it.cells[0] {
        Cell::Value { blocks, .. } => name_in(blocks),
        _ => panic!(),
    });
    // Measured.
    assert_eq!(
        names.collect::<Vec<_>>(),
        [
            "notes.txt",
            "other.png",
            "doc.pdf",
            "my, list.txt",
            "A-plan.png",
            "b-roof.png"
        ]
    );
    assert_eq!(table.columns.last().unwrap(), "Page");
    let last = table.rows.iter().find(|it| it.id == OTHER).unwrap();
    assert!(last.address.contains("/pages/11"), "{}", last.address);
    let Some(Cell::Value { blocks, .. }) = last.cells.last() else {
        panic!("no page");
    };
    assert_eq!(said(blocks), "C55 other");
    let why = copy.why("space-attachments", &[("space", "NOPE")]);
    assert!(why.starts_with("There is no space"));
}

/// Labels don't come with the files, and none isn't the same as not known.
#[test]
fn labels_that_nobody_asked_for() {
    let mut copy = site();
    let new = file("new.png", HOST, 9, 10, "image/png");
    copy.store.put_files(&[new]).unwrap();
    for (key, params) in [
        ("attachments", ("labels", "red")),
        ("gallery", ("excludeLabel", "red")),
    ] {
        let around = copy.around(HOST);
        let out = work_out(&read(&node(key, &[params])), &around).unwrap();
        let gaps = match out {
            Out::Table(it) => it.gaps,
            Out::Gallery(it) => it.gaps,
            _ => panic!(),
        };
        assert!(gaps.unwrap().contains("labels"), "{key}");
        let asks: Vec<_> = around.labels_of().into_iter().collect();
        assert_eq!(asks, [(FilesOf::Page(HOST), true)]);
    }
    let labels = [("attnew.png".into(), vec!["red".into()])];
    copy.store.put_file_labels(&labels, copy.now.at).unwrap();
    let around = copy.around(HOST);
    let it = node("attachments", &[("labels", "red")]);
    let Out::Table(table) = work_out(&read(&it), &around).unwrap() else {
        panic!();
    };
    assert_eq!((table.rows.len(), table.gaps), (3, None));
    // Someone else can have changed them.
    let asks: Vec<_> = around.labels_of().into_iter().collect();
    assert_eq!(asks, [(FilesOf::Page(HOST), false)]);
    // They don't matter to this one.
    let around = copy.around(HOST);
    work_out(&read(&node("gallery", &[])), &around).unwrap();
    assert!(around.labels_of().is_empty());
}

/// The window finds a file that waits to be sent by this id only.
#[test]
fn a_file_that_waits() {
    let mut copy = site();
    let (store, now) = (&mut copy.store, copy.now.at);
    let bytes = FileBytes::Here(b"new");
    store.add_file(HOST, "new.png", bytes, now).unwrap();
    let rows = store.file_rows(FilesOf::Page(HOST)).unwrap();
    let row = rows.iter().find(|it| it.is_new()).unwrap();
    let id = waiting_id(&row.file.id);
    assert_eq!(copy.files(&[]).last().unwrap(), "new.png");
    let table = Out::Table(copy.table_of("attachments", &[]));
    let gallery = copy.out(HOST, "gallery", &[("sort", "date")]);
    let one = copy.out(HOST, "view-file", &[("name", "new.png")]);
    for out in [table, gallery, one] {
        let shown = format!("{:?}", out.plain());
        assert!(shown.contains(&format!("{id:?}")), "{shown}");
    }
}

/// Measured.
#[test]
fn galleries() {
    let mut copy = site();
    let (roof, plan, other) = ("b-roof.png", "A-plan.png", "other.png");
    for (params, names) in [
        (&[][..], &[plan, roof][..]),
        (&[("exclude", roof)], &[plan]),
        // Capitals count.
        (&[("include", "B-roof.png")], &[]),
        (&[("include", "\"my, list.txt\",b-roof.png")], &[roof]),
        (&[("include", "b-roof.png,A-plan.png")], &[plan, roof]),
        (&[("includeLabel", "red,big")], &[plan, roof]),
        (&[("excludeLabel", "big")], &[plan]),
        (&[("include", roof), ("excludeLabel", "big")], &[]),
        (&[("page", "C55 host,C55 other")], &[plan, roof, other]),
        (&[("page", "C55:C55 other")], &[other]),
        (&[("page", "No such page")], &[]),
        (&[("sort", "name"), ("reverse", "true")], &[roof, plan]),
        (&[("sort", "size")], &[roof, plan]),
        (&[("sort", "date")], &[roof, plan]),
    ] {
        assert_eq!(copy.gallery(params), names, "{params:?}");
    }
    let said = [("A-plan.png", 2, "Zebra"), ("b-roof.png", 1, "attic")];
    let said = said.map(|(id, minute, comment)| {
        let mut file = file(id, HOST, minute, 90, "image/png");
        file.about.comment = comment.into();
        file
    });
    copy.store.put_files(&said).unwrap();
    assert_eq!(copy.gallery(&[("sort", "comment")]), [roof, plan]);
    let out = copy.out(HOST, "gallery", &[("title", "Holiday")]);
    assert_eq!(out.spoken().unwrap(), "Holiday, 2 items");
}

#[test]
fn one_file() {
    let copy = site();
    let media = |key: &str, params: &[(&str, &str)]| -> Media {
        match copy.out(HOST, key, params) {
            Out::Doc(blocks) => match &blocks[..] {
                [Block::Media(all)] => all[0].clone(),
                _ => panic!(),
            },
            _ => panic!("{key}"),
        }
    };
    let pdf = media("viewpdf", &[("name", "doc.pdf")]);
    assert_eq!(pdf.media_id.as_deref(), Some("m-doc.pdf"));
    assert_eq!(pdf.file.unwrap().page, Some(HOST));
    let film = media(
        "multimedia",
        &[
            ("name", "other.png"),
            ("page", "C55 other"),
            ("width", "400px"),
            ("height", "300"),
        ],
    );
    assert_eq!((film.width, film.height), (Some(400.), Some(300.)));
    assert_eq!(film.file.unwrap().page, Some(OTHER));
    // A part of the window has no size here, and neither does one that is too large.
    for size in ["50%", "1e30", "-4", "NaN"] {
        let params = [("name", "doc.pdf"), ("width", size), ("height", "300")];
        assert_eq!(media("viewppt", &params).width, None, "{size}");
    }
    assert_eq!(
        copy.why("viewxls", &[("name", "nope.xls")]),
        "There is no file called “nope.xls” on that page."
    );
    assert!(copy.why("viewpdf", &[]).contains("Choose a file"));
}

#[test]
fn nothing_loads_by_itself() {
    let copy = site();
    let web = |key: &str, param: &str, url: &str| match copy.out(HOST, key, &[(param, url)]) {
        Out::Web(it) => (it.name, it.url),
        Out::Problem(why) => (String::new(), why),
        _ => panic!("{url}"),
    };
    let video = "https://www.youtube.com/watch?v=CNeuec8ybc4";
    assert_eq!(
        web("widget", "url", video),
        ("YouTube".into(), video.into())
    );
    let page = web("iframe", "src", "www.example.com/a");
    assert_eq!(
        page,
        ("example.com".into(), "https://www.example.com/a".into())
    );
    for (written, whole) in [
        ("example.com:8080", "https://example.com:8080"),
        ("example.com/a:b", "https://example.com/a:b"),
        ("//example.com/a", "https://example.com/a"),
        ("/wiki/x", "https://example.atlassian.net/wiki/x"),
    ] {
        assert_eq!(web("iframe", "src", written).1, whole);
    }
    let drive = "https://docs.google.com/document/d/1/edit";
    assert_eq!(web("google-drive-docs", "url", drive).0, "Google Drive");
    // Only what a browser may open.
    for url in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "mailto:kim@example.com",
    ] {
        assert_eq!(web("iframe", "src", url).0, "", "{url}");
    }
    assert!(copy.why("iframe", &[]).contains("Choose an address"));
    // A card to elsewhere is the same box.
    let Out::Web(card) = copy.card(HOST, "https://example.com/a", true) else {
        panic!();
    };
    assert_eq!(card.name, "example.com");
    assert!(link_of("javascript:alert(1)", true, &copy.site).is_none());
    let has_files = |key| is_about_files(&read(&node(key, &[])));
    assert!(["gallery", "include", "detailssummary"].map(has_files) == [true; 3]);
    assert!(!has_files("iframe") && !has_files("children"));
}

#[test]
fn title_from_the_copy() {
    let mut copy = site();
    copy.write(OTHER, in_doc(json!([paragraph("What it says.")])));
    let to = |url: &str| match copy.card(HOST, url, false) {
        Out::Link(it) => it.to,
        _ => panic!("{url}"),
    };
    for url in [
        format!("{SITE}/spaces/C55/pages/11/An+old+title"),
        format!("{SITE}/display/C55/C55+other"),
    ] {
        let LinkTo::Content {
            title,
            space,
            start,
            by,
            ..
        } = to(&url)
        else {
            panic!("{url}");
        };
        assert_eq!(
            (&*title, space.as_deref()),
            ("C55 other", Some("C55 files"))
        );
        assert_eq!(start, "What it says.");
        assert_eq!(by.unwrap().words(), "Kim Sample");
    }
    assert!(
        matches!(to(&format!("{SITE}/spaces/C55/overview")), LinkTo::Space(it) if it == "C55 files")
    );
    let person = |id: &str| to(&format!("{SITE}/people/{id}"));
    assert!(matches!(person(ME), LinkTo::Person(name) if name == "Kim Sample"));
    assert!(matches!(person("nobody"), LinkTo::Missing));
    let item = "https://example.atlassian.net/browse/AB-12";
    assert!(matches!(to(item), LinkTo::Item(key) if key == "AB-12"));
    let work = |url| is_about_work(&link_of(url, false, &copy.site).unwrap());
    assert!(work(item) && !work("https://example.com"));
}

/// Nothing of a page that this person lost, not even the title in its address.
#[test]
fn embed_of_a_restricted_page() {
    let mut copy = site();
    let secret = "Secret merger";
    copy.put(&[page(20, secret, Some(1))]);
    copy.write(20, in_doc(json!([paragraph("Hidden words")])));
    let url = format!("{SITE}/spaces/C55/pages/20/Secret+merger");
    let words = |copy: &Copy, embed| {
        let out = copy.card(HOST, &url, embed);
        format!("{} {}", out.spoken().unwrap(), said(&out.plain()))
    };
    assert!(words(&copy, true).contains(secret));
    copy.store.remove(&[20]).unwrap();
    for embed in [true, false] {
        let words = words(&copy, embed);
        assert!(words.contains(LinkTo::MISSING), "{words}");
        assert!(!words.contains("Secret"), "{words}");
    }
}

#[test]
fn embed_in_an_embed() {
    let mut copy = site();
    let embed = |id: u64| {
        json!({"type": "embedCard",
            "attrs": {"url": format!("{SITE}/spaces/C55/pages/{id}"), "layout": "wide"}})
    };
    copy.write(OTHER, in_doc(json!([paragraph("Inside"), embed(HOST)])));
    copy.write(HOST, in_doc(json!([embed(OTHER)])));
    let url = |id: u64| format!("{SITE}/spaces/C55/pages/{id}");
    let Out::Own { value, .. } = copy.card(HOST, &url(OTHER), true) else {
        panic!("no embed");
    };
    let shown = value.downcast::<Reused>().ok().unwrap();
    assert!(shown.framed && !shown.is_cut);
    assert!(matches!(
        &shown.blocks[..],
        [Block::Paragraph { .. }, Block::Card { embed: false, .. }]
    ));
    // Itself, and one that isn't an embed.
    assert!(matches!(copy.card(HOST, &url(HOST), true), Out::Link(_)));
    assert!(matches!(copy.card(HOST, &url(OTHER), false), Out::Link(_)));
    // A long page is only a look at it.
    let long: Vec<Value> = (0..200).map(|_| paragraph("Line")).collect();
    copy.write(OTHER, in_doc(json!(long)));
    let Out::Own { value, .. } = copy.card(HOST, &url(OTHER), true) else {
        panic!("no embed");
    };
    let shown = value.downcast::<Reused>().ok().unwrap();
    assert!(shown.is_cut && shown.blocks.len() < 100);
    // All of it is there.
    copy.write(OTHER, in_doc(json!(long[..60])));
    let Out::Own { value, .. } = copy.card(HOST, &url(OTHER), true) else {
        panic!("no embed");
    };
    let shown = value.downcast::<Reused>().ok().unwrap();
    assert!(!shown.is_cut && shown.blocks.len() == 60);
}
