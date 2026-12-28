use std::{fs, io::Write};

use tempfile::{TempDir, tempdir};
use zip::{ZipWriter, write::SimpleFileOptions};

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x18\0\0\0\x0c\x08\x02\0\0\0";

fn zip_of(files: &[(&str, &[u8])]) -> (TempDir, PathBuf) {
    let folder = tempdir().unwrap();
    let path = folder.path().join("in.zip");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    (folder, path)
}

fn folder_of(files: &[(&str, &[u8])]) -> TempDir {
    let folder = tempdir().unwrap();
    for (name, bytes) in files {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    folder
}

/// One file with this name, read by itself.
fn one(name: &str, bytes: &[u8]) -> Imported {
    let folder = folder_of(&[(name, bytes)]);
    read(&folder.path().join(name)).unwrap().remove(0)
}

/// A Word file with this in its body, and with these other parts.
fn word(body: &str, parts: &[(&str, &str, &str)]) -> (TempDir, PathBuf) {
    const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
    let link = |id: &str, kind: &str, to: &str| {
        format!("<Relationship Id=\"{id}\" Type=\"http://x.test/{kind}\" Target=\"{to}\"/>")
    };
    let own: String = parts
        .iter()
        .map(|(kind, file, _)| link(kind, kind, file))
        .collect();
    let own = format!("<Relationships>{own}</Relationships>");
    let whole = link("a", "officeDocument", "word/document.xml");
    let whole = format!("<Relationships>{whole}</Relationships>");
    let document = format!("<w:document {W}><w:body>{body}</w:body></w:document>");
    let names: Vec<_> = parts
        .iter()
        .map(|(_, file, _)| format!("word/{file}"))
        .collect();
    let mut files = vec![
        ("_rels/.rels", whole.as_bytes()),
        ("word/_rels/document.xml.rels", own.as_bytes()),
        ("word/document.xml", document.as_bytes()),
    ];
    files.extend(
        names
            .iter()
            .zip(parts)
            .map(|(name, it)| (&**name, it.2.as_bytes())),
    );
    let (folder, path) = zip_of(&files);
    let to = folder.path().join("in.docx");
    fs::rename(path, &to).unwrap();
    (folder, to)
}

/// The text of a tree of blocks, with a level per depth: enough to compare a shape.
fn outline(node: &Value) -> String {
    let own = match adf::kind(node) {
        "text" => return node["text"].as_str().unwrap().into(),
        "hardBreak" => return "/".into(),
        "doc" => "",
        "paragraph" => "p",
        "heading" => "h",
        "bulletList" => "ul",
        "orderedList" => "ol",
        "listItem" => "li",
        "tableRow" => "tr",
        "tableCell" => "td",
        "tableHeader" => "th",
        "mediaSingle" => {
            let media = &node["content"][0]["attrs"];
            let id = media["id"].as_str().or(media["url"].as_str());
            return format!("img({})", id.unwrap());
        }
        kind => kind,
    };
    let mut name = own.to_string();
    let attrs = &node["attrs"];
    for (attr, sign) in [
        ("level", ""),
        ("order", ""),
        ("colspan", "c"),
        ("rowspan", "r"),
    ] {
        if let Some(it) = attrs[attr].as_u64() {
            name.push_str(&format!("{sign}{it}"));
        }
    }
    let inside: Vec<_> = adf::content(node).iter().map(outline).collect();
    let is_line = matches!(own, "p" | "h" | "taskItem" | "codeBlock");
    format!("{name}[{}]", inside.join(if is_line { "" } else { " " }))
}

fn shape(pages: &[Imported]) -> String {
    let page = |page: &Imported| match page.children.is_empty() {
        true => page.title.clone(),
        false => format!("{}({})", page.title, shape(&page.children)),
    };
    pages.iter().map(page).collect::<Vec<_>>().join(", ")
}

/// The marks of the text with these words.
fn marks_on(node: &Value, words: &str) -> Vec<Value> {
    if node["text"] == words {
        return node["marks"].as_array().cloned().unwrap_or_default();
    }
    adf::content(node)
        .iter()
        .flat_map(|it| marks_on(it, words))
        .collect()
}

#[test]
fn word_file() {
    // Made with Word 16 in Dutch, so the ids of its styles aren't English.
    let page = one("Drill plan.docx", include_bytes!("tests/word.docx"));
    assert_eq!(page.title, "Fire drill");
    assert_eq!(
        outline(&page.doc),
        "[h1[What to do] p[Plain bold italic under gone red H2O/next line the plan] \
         p[With a note[1].] h2[Steps] \
         ol4[li[p[Four] ol1[li[p[Four one] ol1[li[p[Four one one]]]]]] li[p[Five]]] \
         ul[li[p[Dot]] li[p[Dash]]] \
         table[tr[th[p[11]] thc2[p[12] p[13]]] tr[tdr2[p[21] p[31]] td[p[22]] td[p[23]]] \
         tr[td[p[32]] td[p[33]]]] \
         img(image1.png) rule[] p[After the break] p[[Equation: x= 1 2]] \
         p[The end[Shape: Exit here]] rule[] ol1[li[p[Ask the porter]]]]"
    );
    let has = |words: &str, mark: Value| assert_eq!(marks_on(&page.doc, words), [mark], "{words}");
    has("bold", json!({"type": "strong"}));
    has("italic", json!({"type": "em"}));
    has("under", json!({"type": "underline"}));
    has("gone", json!({"type": "strike"}));
    has(
        "red",
        json!({"type": "textColor", "attrs": {"color": "#ff0000"}}),
    );
    has("2", json!({"type": "subsup", "attrs": {"type": "sub"}}));
    let link = json!({"type": "link", "attrs": {"href": "https://example.com/plan"}});
    has("the plan", link);
    assert_eq!(page.left_out, ["1 equation", "1 shape"]);
    let [(name, bytes)] = &page.files[..] else {
        panic!("{} files", page.files.len());
    };
    assert!(name == "image1.png" && bytes.starts_with(b"\x89PNG"));
    let text = page.doc.to_string();
    assert!(
        text.contains(r#""alt":"A blue dot""#) && text.contains(r#""width":24"#),
        "{text}"
    );
}

const NUMBERING: &str = "<w:numbering><w:abstractNum w:abstractNumId='7'>\
    <w:lvl w:ilvl='0'><w:start w:val='4'/><w:numFmt w:val='decimal'/></w:lvl>\
    <w:lvl w:ilvl='1'><w:start w:val='1'/><w:numFmt w:val='bullet'/></w:lvl>\
    <w:lvl w:ilvl='2'><w:start w:val='1'/><w:numFmt w:val='lowerLetter'/></w:lvl></w:abstractNum>\
    <w:num w:numId='1'><w:abstractNumId w:val='7'/></w:num>\
    <w:num w:numId='2'><w:abstractNumId w:val='7'/><w:lvlOverride w:ilvl='0'>\
    <w:startOverride w:val='1'/></w:lvlOverride></w:num></w:numbering>";

fn item(number: u8, level: u8, words: &str) -> String {
    format!(
        "<w:p><w:pPr><w:numPr><w:ilvl w:val='{level}'/><w:numId w:val='{number}'/></w:numPr></w:pPr>\
         <w:r><w:t>{words}</w:t></w:r></w:p>"
    )
}

#[test]
fn nested_lists() {
    let read_items = |body: &str| {
        let (_folder, path) = word(body, &[("numbering", "numbering.xml", NUMBERING)]);
        outline(&read(&path).unwrap()[0].doc)
    };
    let all = [
        item(1, 0, "four"),
        item(1, 1, "dot"),
        item(1, 2, "a"),
        item(1, 2, "b"),
        item(1, 1, "dot two"),
        item(1, 0, "five"),
        item(1, 2, "deep"),
        "<w:p><w:r><w:t>between</w:t></w:r></w:p>".into(),
        item(1, 0, "six"),
        item(2, 0, "one"),
        item(2, 0, "two"),
        // 0 takes a list away.
        item(0, 0, "none"),
    ];
    assert_eq!(
        read_items(&all.concat()),
        "[ol4[li[p[four] ul[li[p[dot] ol1[li[p[a]] li[p[b]]]] li[p[dot two]]]] \
         li[p[five] ol1[li[p[deep]]]]] p[between] ol6[li[p[six]]] ol1[li[p[one]] li[p[two]]] \
         p[none]]"
    );
    // It starts at a deeper level, and goes on at a higher one.
    let all = [item(1, 1, "dot"), item(1, 0, "four")];
    assert_eq!(
        read_items(&all.concat()),
        "[ul[li[p[dot]]] ol4[li[p[four]]]]"
    );
}

#[test]
fn what_word_hides() {
    let body = "<w:p><w:r><w:fldChar w:fldCharType='begin'/></w:r>\
        <w:r><w:instrText>HYPERLINK \"https://x.test/a\"</w:instrText></w:r>\
        <w:r><w:fldChar w:fldCharType='separate'/></w:r><w:r><w:t>field</w:t></w:r>\
        <w:r><w:fldChar w:fldCharType='end'/></w:r><w:r><w:t xml:space='preserve'>  after &amp; &lt;b&gt;</w:t></w:r>\
        <w:del><w:r><w:delText>old</w:delText></w:r></w:del><w:ins><w:r><w:t>new</w:t></w:r></w:ins><w:hyperlink w:id='far'><w:r><w:t>file</w:t></w:r></w:hyperlink>\
        <w:moveFrom><w:r><w:t>away</w:t></w:r></w:moveFrom>\
        <w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>\
        <w:r><w:rPr><w:b w:val='0'/></w:rPr><w:t>thin</w:t></w:r></w:p>\
        <w:sdt><w:sdtContent><w:p><w:pPr><w:pStyle w:val='q'/></w:pPr><w:r><w:t>quote</w:t></w:r></w:p>\
        </w:sdtContent></w:sdt>\
        <w:p><w:pPr><w:pStyle w:val='q'/></w:pPr><w:r><w:t>more</w:t></w:r></w:p>\
        <w:p><w:pPr><w:pStyle w:val='c'/></w:pPr><w:r><w:t>Chapter 1</w:t></w:r></w:p>\
        <w:p><w:pPr><w:pStyle w:val='own'/></w:pPr><w:r><w:t>loud</w:t></w:r></w:p>\
        <w:sectPr><w:headerReference/></w:sectPr>";
    let styles = "<w:styles><w:style w:styleId='q'><w:name w:val='Quote'/></w:style>\
        <w:style w:styleId='c'><w:name w:val='toc 1'/></w:style>\
        <w:style w:styleId='loud'><w:name w:val='Loud'/><w:rPr><w:b/></w:rPr></w:style>\
        <w:style w:styleId='own'><w:basedOn w:val='loud'/><w:name w:val='Own'/></w:style></w:styles>";
    let (_folder, path) = word(
        body,
        &[
            ("styles", "styles.xml", styles),
            ("far", "file:///C:/x.xls", ""),
        ],
    );
    let page = read(&path).unwrap().remove(0);
    assert_eq!(
        outline(&page.doc),
        "[p[field  after & <b>newfilethin] blockquote[p[quote] p[more]] p[loud]]"
    );
    assert_eq!(
        marks_on(&page.doc, "field")[0]["attrs"]["href"],
        "https://x.test/a"
    );
    assert_eq!(marks_on(&page.doc, "loud"), [json!({"type": "strong"})]);
    assert_eq!(page.title, "in");
    assert_eq!(
        page.left_out,
        [
            "1 link to another file",
            "Hidden text",
            "The table of contents",
            "The top and bottom of each sheet of paper"
        ]
    );
}

#[test]
fn merged_cells() {
    let cell = |about: &str, words: &str| {
        format!("<w:tc><w:tcPr>{about}</w:tcPr><w:p><w:r><w:t>{words}</w:t></w:r></w:p></w:tc>")
    };
    let (first, more) = ("<w:vMerge w:val='restart'/>", "<w:vMerge/>");
    let row = |cells: &[String]| format!("<w:tr>{}</w:tr>", cells.concat());
    let inner = format!("<w:tbl>{}</w:tbl><w:p/>", row(&[cell("", "in")]));
    let rows = [
        row(&[cell(first, "a"), cell("<w:gridSpan w:val='2'/>", "wide")]),
        row(&[cell(more, ""), cell(first, "b"), cell("", "c")]),
        // Wholly part of the rows above it.
        row(&[cell(more, ""), cell(more, ""), cell(more, "d")]),
        row(&[cell(more, ""), cell(more, ""), cell(more, "")]),
        row(&[
            cell("", "e"),
            cell("", "f"),
            format!("<w:tc>{inner}</w:tc>"),
        ]),
    ];
    let body = format!("<w:tbl>{}</w:tbl>", rows.concat());
    let (_folder, path) = word(&body, &[]);
    let page = read(&path).unwrap().remove(0);
    assert_eq!(
        outline(&page.doc),
        "[table[tr[tdr3[p[a]] tdc2[p[wide]]] tr[tdr2[p[b]] td[p[c]]] tr[td[p[d]]] \
         tr[td[p[e]] td[p[f]] td[p[in]]]]]"
    );
    assert_eq!(page.left_out, ["1 table in a table, now as text"]);
}

#[test]
fn zip_bomb() {
    let zeros = vec![0; 64 << 20];
    let bomb = |count: usize, name: &dyn Fn(usize) -> String| {
        let names: Vec<_> = (0..count).map(name).collect();
        let files: Vec<_> = names.iter().map(|name| (&**name, &zeros[..])).collect();
        zip_of(&files)
    };
    // 1.06 GB, in 1 MB of zip.
    let (_folder, path) = bomb(17, &|i| format!("{i}.html"));
    assert!(fs::metadata(&path).unwrap().len() < 2 << 20);
    assert_eq!(read(&path).unwrap_err(), ImportError::LargeUnpacked);
    // Below the limit, but no page is this long.
    let (_folder, path) = bomb(1, &|_| "a.html".into());
    assert_eq!(read(&path).unwrap_err(), ImportError::LongText);

    // The size that the zip promises is a lie: 9 bytes in both of its lists.
    let (_folder, path) = bomb(1, &|_| "a.html".into());
    let mut bytes = fs::read(&path).unwrap();
    let size = (64_u32 << 20).to_le_bytes();
    let at: Vec<_> = (0..bytes.len() - 4)
        .filter(|i| bytes[*i..i + 4] == size)
        .collect();
    assert!(!at.is_empty());
    for i in at {
        bytes[i..i + 4].copy_from_slice(&9_u32.to_le_bytes());
    }
    fs::write(&path, bytes).unwrap();
    assert!(read(&path).is_err());

    // What is really unpacked counts, also for the same file again.
    let mut source = Source::folder(folder_of(&[]).path()).unwrap();
    let folder = folder_of(&[("a", &[0; 60])]);
    if let Source::Folder { root, .. } = &mut source {
        *root = folder.path().canonicalize().unwrap();
    }
    let room = &mut Room {
        unpacked: 100,
        held: 0,
    };
    assert_eq!(source.read("a", room, 100).unwrap().unwrap().len(), 60);
    assert_eq!(
        source.read("a", room, 100).unwrap_err(),
        ImportError::LargeUnpacked
    );

    // Too many files, by the end of the zip alone.
    let mut end = b"PK\x05\x06\0\0\0\0".to_vec();
    end.extend([0x11, 0x27, 0x11, 0x27, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let folder = folder_of(&[("in.zip", &end)]);
    let many = read(&folder.path().join("in.zip"));
    assert_eq!(many.unwrap_err(), ImportError::ManyInside);
}

/// The most memory that this program ever used, so only by itself:
/// `cargo test -p jirst-core --lib -- --ignored --exact wiki::import::tests::bomb_memory`
#[test]
#[ignore = "measures the whole program"]
#[cfg(target_os = "linux")]
fn bomb_memory() {
    let mut names = Vec::new();
    let folder = tempdir().unwrap();
    let path = folder.path().join("in.zip");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let part = vec![0; 1 << 20];
    let mut page = String::new();
    for i in 0..10 {
        names.push(format!("{i}.png"));
        page.push_str(&format!("<img src='{i}.png'>"));
    }
    for name in &names {
        zip.start_file(&**name, SimpleFileOptions::default())
            .unwrap();
        // Starts like a picture, so it's kept.
        zip.write_all(PNG).unwrap();
        (0..95).for_each(|_| zip.write_all(&part).unwrap());
    }
    zip.start_file("a.html", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(page.as_bytes()).unwrap();
    zip.finish().unwrap();
    let page = read(&path).unwrap().remove(0);
    assert_eq!((page.files.len(), page.left_out.len()), (1, 9));
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let most = status
        .lines()
        .find(|line| line.starts_with("VmHWM"))
        .unwrap();
    let most: usize = most.split_whitespace().nth(1).unwrap().parse().unwrap();
    println!("{} MB", most / 1024);
    assert!(most < 200 * 1024, "{} MB", most / 1024);
}

#[test]
fn path_out_of_the_zip() {
    let page = b"<p>Hi <img src='../../x.png'> <img src='/etc/x.png'></p>";
    let (_folder, path) = zip_of(&[
        ("../../x.html", b"out"),
        ("..\\y.html", b"out"),
        ("/z.html", b"out"),
        ("C:/w.html", b"out"),
        ("../../x.png", PNG),
        ("sub/../in.html", page),
    ]);
    let pages = read(&path).unwrap();
    assert_eq!(shape(&pages), "in");
    assert_eq!(
        outline(&pages[0].doc),
        "[p[Hi] p[[Picture: x.png]] p[[Picture: x.png]]]"
    );
    assert!(pages[0].files.is_empty());
    let lost = "5 files from outside the zip".to_string();
    assert!(pages[0].left_out.contains(&lost), "{:?}", pages[0].left_out);

    // From a file on disk no picture leads outside its folder either.
    let folder = folder_of(&[
        ("secret.png", PNG),
        ("a/in.html", b"<img src='../secret.png'>"),
    ]);
    let page = read(&folder.path().join("a/in.html")).unwrap().remove(0);
    assert!(page.files.is_empty());
    #[cfg(unix)]
    {
        let to = folder.path().join("a/link.png");
        std::os::unix::fs::symlink(folder.path().join("secret.png"), to).unwrap();
        fs::write(folder.path().join("a/in.html"), "<img src='link.png'>").unwrap();
        let page = read(&folder.path().join("a/in.html")).unwrap().remove(0);
        assert!(page.files.is_empty());
    }
}

#[test]
fn broken_file() {
    let error = |name: &str, bytes: &[u8]| {
        let folder = folder_of(&[(name, bytes)]);
        read(&folder.path().join(name)).unwrap_err()
    };
    let old = [
        &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1][..],
        &[0; 600],
    ]
    .concat();
    assert_eq!(error("a.docx", &old), ImportError::OldWord);
    assert_eq!(error("a.doc", &old), ImportError::OldWord);
    for bytes in [
        &b""[..],
        b"PK",
        b"PK\x03\x04",
        b"Not a zip at all",
        &[0xff; 100],
    ] {
        assert_eq!(error("a.docx", bytes), ImportError::Broken);
        assert_eq!(error("a.zip", bytes), ImportError::Broken);
    }
    assert_eq!(error("a.pdf", b"%PDF"), ImportError::UnknownKind);
    let gone = read(Path::new("/nowhere/a.docx")).unwrap_err();
    assert_eq!(gone, ImportError::Unreadable(io::ErrorKind::NotFound));
    let (_folder, path) = zip_of(&[("a.txt", b"a")]);
    assert_eq!(read(&path).unwrap_err(), ImportError::NoPages);

    // Every place where a real file can be cut off or damaged gives an error or a page.
    let whole = include_bytes!("tests/word.docx");
    let folder = tempdir().unwrap();
    let path = folder.path().join("a.docx");
    for i in (0..whole.len()).step_by(whole.len() / 60) {
        fs::write(&path, &whole[..i]).unwrap();
        assert!(read(&path).is_err());
        let mut bytes = whole.to_vec();
        bytes[i] ^= 0xff;
        fs::write(&path, bytes).unwrap();
        let _ = read(&path);
    }
    for body in [
        "<w:p>",
        "<w:p></w:tbl>",
        "<w:tbl><w:tr><w:tc>",
        "&nope;<w:p/>",
    ] {
        let (_folder, path) = word(body, &[]);
        let _ = read(&path);
    }
    // Deeper than any stack.
    let deep = "<w:tbl><w:tr><w:tc>".repeat(50_000);
    let (_folder, path) = word(&deep, &[]);
    assert_eq!(read(&path).unwrap_err(), ImportError::Broken);
    let deep = "<w:smartTag>".repeat(50_000);
    let (_folder, path) = word(&format!("<w:p>{deep}"), &[]);
    assert!(read(&path).is_err());
    // Entities in xml can grow without end, or open a file.
    let (_folder, path) = word("<w:p><w:r><w:t>a&x;b</w:t></w:r></w:p>", &[]);
    assert_eq!(outline(&read(&path).unwrap()[0].doc), "[p[a&x;b]]");
}

#[test]
fn html_file() {
    let page = r##"<html><head><title>Fire &eacute;xits</title><style>p{}</style></head><body>
        <h1>Fire éxits</h1><p>See <a href="plan.html">the plan</a>, <a href="https://x.test">x</a>
        <span style="color: rgb(255, 0, 0); background-color:#ff0">red</span><a href="#top">up</a><a href="file:///C:/x.xls">!</a></p>
        <ul><li>One<img src="a%20b.png" alt="Map"></li></ul>
        <img src="sub/a b.png"><img src="a%20b.png"><img src="gone.png">
        <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw="><img src="x.emf">
        <img src="https://x.test/far.png">
        <iframe src="https://x.test"></iframe><video></video><video></video>
        <input type="checkbox" checked>Done</body></html>"##;
    let folder = folder_of(&[
        ("in.html", page.as_bytes()),
        ("a b.png", PNG),
        ("sub/a b.png", PNG),
        ("x.emf", b"\x01\0\0\0"),
    ]);
    let page = read(&folder.path().join("in.html")).unwrap().remove(0);
    assert_eq!(page.title, "Fire éxits");
    assert_eq!(
        outline(&page.doc),
        "[p[See the plan, x redup!] ul[li[p[One] img(a b.png)]] img(a b (2).png) img(a b.png) \
         p[[Picture: gone.png]] img(picture.gif) p[[Picture: x.emf]] img(https://x.test/far.png) \
         p[☑ Done]]"
    );
    let names: Vec<_> = page.files.iter().map(|(name, _)| &**name).collect();
    assert_eq!(names, ["a b.png", "a b (2).png", "picture.gif"]);
    let colours = marks_on(&page.doc, "red");
    let colours: Vec<_> = colours.iter().map(|it| &it["attrs"]["color"]).collect();
    assert_eq!(colours, ["#ff0000", "#ffff00"]);
    assert_eq!(
        page.left_out,
        [
            "1 embedded page",
            "2 links to other files",
            "2 videos",
            "Picture gone.png: it isn't next to the file",
            "Picture x.emf: Confluence can't show this kind",
        ]
    );
    // From a program that doesn't write UTF-8.
    let old = one("old.htm", b"<meta charset=windows-1252><p>caf\xe9 \x80</p>");
    assert_eq!(
        (outline(&old.doc), &*old.title),
        ("[p[café €]]".into(), "old")
    );
    let wide: Vec<u8> = "\u{feff}<p>één</p>"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(outline(&one("a.html", &wide).doc), "[p[één]]");
}

#[test]
fn pasting_stays_without_pictures_and_colours() {
    let html = "<title>No</title><p style='color:red'>a<img src='https://x.test/a.png'></p>";
    let doc = crate::editor::from_html(html);
    assert_eq!(outline(&doc), "[p[a]]");
    assert!(marks_on(&doc, "a").is_empty());
}

#[test]
fn markdown_file() {
    let text = "---\nowner: me\n---\n\nTitle\n=====\n\nSee [plan](plan.md), [x][far] ![Map](a.png) \
        and *more*<br>here <!-- not this -->\n\n| A | B |\n|---|---|\n| **1** | ![](a.png) |\n\n\
        - [ ] todo\n- [x] done\n\n1. one\n   - two\n\n<details>\n<b>raw</b>\n</details>\n\n\
        [far]: https://x.test\n";
    let folder = folder_of(&[("in.md", text.as_bytes()), ("a.png", PNG)]);
    let page = read(&folder.path().join("in.md")).unwrap().remove(0);
    assert_eq!(page.title, "Title");
    let doc = outline(&page.doc);
    assert_eq!(
        doc,
        "[codeBlock[owner: me] p[See plan, x] img(a.png) p[and more/here ] \
         table[tr[th[p[A]] th[p[B]]] tr[td[p[1]] td[img(a.png)]]] \
         taskList[taskItem[todo] taskItem[done]] ol[li[p[one] ul[li[p[two]]]]] p[raw]]"
    );
    assert_eq!(
        marks_on(&page.doc, "x")[0]["attrs"]["href"],
        "https://x.test"
    );
    assert!(marks_on(&page.doc, "plan").is_empty());
    assert_eq!(page.files.len(), 1);
    assert_eq!(page.left_out, ["1 link to another file"]);

    // Longer than Jira takes in a field, which is where typed Markdown stops.
    let long = "Some **bold** words.\n\n".repeat(20_000);
    let page = one("Long.md", long.as_bytes());
    assert_eq!(
        (adf::content(&page.doc).len(), &*page.title),
        (20_000, "Long")
    );
    assert_eq!(marks_on(&page.doc["content"][19_999], "bold").len(), 1);
    // This would need more stack than there is.
    let page = one("a.md", "**a ".repeat(100_000).as_bytes());
    assert_eq!(page.left_out.len(), 1);
    assert!(adf::plain(&page.doc).len() >= 399_999);
}

#[test]
fn folder_of_files() {
    let files: &[(&str, &[u8])] = &[
        ("docs/index.md", b"# Home"),
        ("docs/Plan.md", b"# The plan"),
        ("docs/Plan/a.md", b"Text\n\n![](../../img/x.png)"),
        ("docs/Plan/b/readme.md", b"# About b"),
        ("docs/Plan/b/c.html", b"<h2>C</h2>"),
        ("docs/empty/deep/d.md", b"d"),
        ("docs/Trip 0123456789abcdef0123456789abcdef.md", b"trip"),
        ("docs/Trip/day.md", b"day"),
        ("img/x.png", PNG),
        (".git/no.md", b"no"),
        ("docs/w.docx", b"w"),
    ];
    let expected = "empty(deep(d)), Home, The plan(a, About b(C)), Trip(day)";
    let folder = folder_of(files);
    let pages = read(folder.path()).unwrap();
    assert_eq!(shape(&pages), expected);
    assert_eq!(pages[2].children[0].files.len(), 1);
    assert_eq!(pages[0].left_out, ["1 Word file: choose it by itself"]);
    let (_folder, path) = zip_of(files);
    let pages = read(&path).unwrap();
    assert_eq!(shape(&pages), expected);

    // As Notion makes them: a zip in a zip.
    let inner = fs::read(&path).unwrap();
    let (_folder, path) = zip_of(&[("Part-1.zip", &inner)]);
    assert_eq!(shape(&read(&path).unwrap()), expected);

    // One bad file doesn't stop the others.
    let large = "<b>".repeat(400_000);
    let folder = folder_of(&[("a.html", large.as_bytes()), ("b.md", b"b")]);
    let pages = read(folder.path()).unwrap();
    assert_eq!(shape(&pages), "b");
    assert!(pages[0].left_out[0].starts_with("a.html: There is too much text"));
}

#[test]
fn export_of_confluence() {
    let page = |title: &str, above: &[(&str, &str)], text: &str| {
        let crumbs = above
            .iter()
            .map(|(name, to)| format!("<li><span><a href=\"{to}\">{name}</a></span></li>"));
        let crumbs: String = crumbs.collect();
        format!(
            "<html><head><title>Team : {title}</title></head><body><ol id=\"breadcrumbs\">{crumbs}</ol>\
             <h1 id=\"title-heading\"><span id=\"title-text\">Team : {title}</span></h1>\
             <div class=\"page-metadata\">Created by someone</div>\
             <div id=\"main-content\" class=\"wiki-content group\">{text}</div>\
             <div id=\"footer\">Document generated by Confluence</div></body></html>"
        )
    };
    let team = ("Team", "index.html");
    let home = page("Home", &[team], "<p>Hello</p>");
    let zoo = page(
        "Zoo",
        &[team, ("Home", "Home_1.html")],
        "<p>z <img class=\"emoticon\" alt=\"(smile)\" data-emoji-fallback=\"🙂\">\
         <img src=\"attachments/2/3.png\" data-linked-resource-default-alias=\"map.png\"></p>\
         <ul class=\"inline-task-list\"><li class=\"checked\">done</li><li>todo</li></ul>",
    );
    let ant = page("Ant", &[team, ("Home", "Home_1.html")], "<p>a</p>");
    let leg = page(
        "Leg",
        &[team, ("Home", "Home_1.html"), ("Ant", "4.html")],
        "<p>l</p>",
    );
    let index = "<title>Team</title><ul><li><a href=\"Home_1.html\">Home</a><ul>\
        <li><a href=\"Zoo_2.html\">Zoo</a></li><li><a href=\"4.html\">Ant</a></li></ul></li></ul>";
    let (_folder, path) = zip_of(&[
        ("TEAM/4.html", ant.as_bytes()),
        ("TEAM/5.html", leg.as_bytes()),
        ("TEAM/Home_1.html", home.as_bytes()),
        ("TEAM/Zoo_2.html", zoo.as_bytes()),
        ("TEAM/attachments/2/3.png", PNG),
        ("TEAM/index.html", index.as_bytes()),
    ]);
    let pages = read(&path).unwrap();
    // The order of the space, not of the names.
    assert_eq!(shape(&pages), "Home(Zoo, Ant(Leg))");
    let zoo = &pages[0].children[0];
    assert_eq!(
        outline(&zoo.doc),
        "[p[z 🙂] img(3.png) ul[li[p[☑ done]] li[p[☐ todo]]]]"
    );
    assert_eq!(zoo.files.len(), 1);

    // Two pages that are above each other are still both there.
    let one = page("One", &[team, ("Two", "2.html")], "1");
    let two = page("Two", &[team, ("One", "1.html")], "2");
    let (_folder, path) = zip_of(&[("1.html", one.as_bytes()), ("2.html", two.as_bytes())]);
    assert_eq!(shape(&read(&path).unwrap()), "One(Two)");
}

#[test]
fn many_at_once() {
    let folder = folder_of(&[("a.md", b"# A"), ("b.pdf", b"")]);
    let paths = [folder.path().join("b.pdf"), folder.path().join("a.md")];
    let read = read_many(&paths).unwrap();
    assert_eq!(read[0].as_ref().unwrap_err(), &ImportError::UnknownKind);
    assert_eq!(shape(read[1].as_ref().unwrap()), "A");
    let many = vec![paths[1].clone(); 31];
    assert_eq!(read_many(&many).unwrap_err(), ImportError::ManyFiles);
    assert_eq!(read_many(&many[1..]).unwrap().len(), 30);
}

#[test]
fn folded_lines_and_html_in_markdown() {
    let text = "one\ntwo  \nthree H<sub>2</sub>O <kbd>**A**</kbd> <a href=\"https://x.test\">x</a> \
        <a href='b.md'>b</a> Vec<String>\n\n<video></video>\n\n<p><a href='c.md'>c</a></p>\n";
    let page = one("a.md", text.as_bytes());
    assert_eq!(
        outline(&page.doc),
        "[p[one two/three H2O A x b Vec<String>] p[c]]"
    );
    assert_eq!(marks_on(&page.doc, "2")[0]["attrs"]["type"], "sub");
    assert_eq!(marks_on(&page.doc, "A"), [json!({"type": "code"})]);
    assert_eq!(
        marks_on(&page.doc, "x")[0]["attrs"]["href"],
        "https://x.test"
    );
    assert_eq!(page.left_out, ["2 links to other files", "1 video"]);
    // Typed and pasted text keeps its lines.
    let typed = adf::from_markdown("one\ntwo");
    assert_eq!(outline(&typed), "[p[one/two]]");
    let pasted = json!({"type": "doc", "content": adf::from_pasted("one\ntwo")});
    assert_eq!(outline(&pasted), "[p[one/two]]");
}

#[test]
fn tag_in_a_title() {
    let html = "<title>The <table> element</title><p>a</p>";
    assert_eq!(outline(&crate::editor::from_html(html)), "[p[a]]");
    let page = one("a.html", html.as_bytes());
    assert_eq!(
        (outline(&page.doc), &*page.title),
        ("[p[a]]".into(), "The <table> element")
    );
    let page = one(
        "a.html",
        b"<body style='background:#eee'><p>a <span style='background:#eee'>b</span>",
    );
    assert!(marks_on(&page.doc, "a ").is_empty() && marks_on(&page.doc, "b").len() == 1);
}

#[test]
fn website_with_breadcrumbs() {
    let site = b"<ol id='breadcrumbs'><li><a href='a/index.md'>Home</a></li></ol><p>c</p>";
    let export = b"<ol id='breadcrumbs'><li><a href='index.html'>T</a></li></ol>\
        <h1 id='title-heading'>X</h1><div id='main-content'>x</div>";
    let about = b"<ol id='breadcrumbs'><li><a href='index.html'>Home</a></li></ol>\
        <div id='main-content'>about</div><p>after</p>";
    let folder = folder_of(&[
        ("a/index.md", b"# Keep"),
        ("a/b.md", b"b"),
        ("c.html", site),
        ("s/about.html", about),
        ("s/index.html", b"<h1>Welcome</h1><p>Keep me</p>"),
        ("t/index.html", b"<a href='x.html'>x</a>"),
        ("t/x.html", export),
        ("u/index.html", b"<h1>Also</h1>"),
        ("u/readme.md", b"no heading"),
        ("v/readme.md", b"no heading"),
    ]);
    let pages = read(folder.path()).unwrap();
    assert_eq!(
        shape(&pages),
        "Keep(b), c, Welcome(about), t(x), Also(u), v"
    );
    let welcome = &pages[2];
    assert_eq!(outline(&welcome.doc), "[p[Keep me]]");
    assert!(outline(&welcome.children[0].doc).ends_with("p[about] p[after]]"));
    assert_eq!(pages[0].left_out, ["The list of all pages, index.html"]);
}

#[test]
fn parts_of_a_zip() {
    let zip = |files: &[(&str, &[u8])]| fs::read(zip_of(files).1).unwrap();
    let read_all = |files: &[(&str, &[u8])]| read(&zip_of(files).1).unwrap();
    let (good, pictures) = (zip(&[("part 1: b.md", b"# A")]), zip(&[("x.png", PNG)]));
    let pages = read_all(&[
        ("1.zip", b"bad"),
        ("2.zip", &good),
        ("3.zip", &pictures),
        ("__MACOSX/._2.zip", b"mac"),
    ]);
    assert_eq!(shape(&pages), "A");
    let broken = ImportError::Broken;
    let none = ImportError::NoPages;
    let lost = [format!("1.zip: {broken}"), format!("3.zip: {none}")];
    assert_eq!(pages[0].left_out, lost);
}

#[test]
fn links_in_word() {
    let field =
        |code: &str| format!("<w:fldSimple w:instr='{code}'><w:r><w:t>f</w:t></w:r></w:fldSimple>");
    let body = format!(
        "<w:p><w:hyperlink w:id='a' w:anchor='sec'><w:r><w:t>a</w:t></w:r></w:hyperlink>\
         <w:hyperlink w:anchor='here'><w:r><w:t>b</w:t></w:r></w:hyperlink></w:p><w:p>{}</w:p><w:p>{}</w:p>\
         <w:p>{}</w:p>",
        field("HYPERLINK \"https://x.test/p\" \\l \"sec\""),
        field("HYPERLINK \"\" \\l \"part\""),
        field("HYPERLINK \"file.xls\""),
    );
    let (_folder, path) = word(&body, &[("a", "https://x.test/p", "")]);
    let page = read(&path).unwrap().remove(0);
    for words in ["a", "f"] {
        let link = &marks_on(&page.doc, words)[0]["attrs"]["href"];
        assert_eq!(link, "https://x.test/p#sec");
    }
    assert!(marks_on(&page.doc, "b").is_empty());
    assert_eq!(page.left_out, ["1 link to another file"]);
}

#[test]
fn rest_of_word() {
    let run = |inside: &str| format!("<w:r>{inside}</w:r>");
    let drawing = |inside: &str| run(&format!("<w:drawing>{inside}</w:drawing>"));
    let body = [
        "<w:p><w:pPr><w:pStyle w:val='h'/></w:pPr>".into(),
        run("<w:t>Head</w:t>"),
        "</w:p><w:p>".into(),
        run("<w:rPr><w:highlight w:val='yellow'/></w:rPr><w:t>mark</w:t><w:commentReference w:id='1'/>"),
        run("<w:sym w:font='Wingdings' w:char='F0FC'/><w:sym w:font='Webdings' w:char='F001'/>"),
        run("<w:endnoteReference w:id='2'/>"),
        drawing("<c:chart/>"),
        drawing("<d:relIds/>"),
        drawing("<w:txbxContent><w:p><w:r><w:t>Ex</w:t></w:r><w:r><w:t>it</w:t></w:r></w:p><w:p><w:r><w:t>here</w:t></w:r></w:p></w:txbxContent>"),
        "</w:p><w:p><w:pPr><w:pageBreakBefore/></w:pPr>".into(),
        run("<w:t>next</w:t>"),
        "</w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>\
         <w:tr><w:trPr><w:gridBefore w:val='1'/><w:gridAfter w:val='1'/></w:trPr><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>".into(),
        item(3, 0, "own"),
    ];
    let styles = "<w:styles><w:style w:styleId='h'><w:name w:val='heading 1'/><w:pPr><w:numPr>\
        <w:numId w:val='1'/></w:numPr></w:pPr></w:style></w:styles>";
    let notes = "<w:endnotes><w:endnote w:id='2'><w:p><w:r><w:t>End</w:t></w:r></w:p></w:endnote></w:endnotes>";
    // The third numbering has bullets where its kind has numbers.
    let own = "<w:num w:numId='3'><w:abstractNumId w:val='7'/><w:lvlOverride w:ilvl='0'>\
        <w:lvl w:ilvl='0'><w:numFmt w:val='bullet'/></w:lvl></w:lvlOverride></w:num></w:numbering>";
    let numbers = NUMBERING.replace("</w:numbering>", own);
    let (_folder, path) = word(
        &body.concat(),
        &[
            ("styles", "styles.xml", styles),
            ("numbering", "numbering.xml", &numbers),
            ("endnotes", "endnotes.xml", notes),
        ],
    );
    let page = read(&path).unwrap().remove(0);
    assert_eq!(page.title, "Head");
    assert_eq!(
        outline(&page.doc),
        "[p[mark✓\u{fffd}[1][Chart][Diagram][Shape: Exit here]] rule[] p[next] \
         table[tr[td[p[1]] td[p[]] td[p[]]] tr[td[p[]] td[p[2]] td[p[]]]] ul[li[p[own]]] \
         rule[] ol1[li[p[End]]]]"
    );
    let yellow = json!({"type": "backgroundColor", "attrs": {"color": "#ffff00"}});
    assert_eq!(marks_on(&page.doc, "mark"), [yellow]);
    assert_eq!(
        page.left_out,
        [
            "1 chart",
            "1 comment",
            "1 diagram",
            "1 shape",
            "1 sign of a special font",
            "The numbers in front of headings",
        ]
    );

    let long = "word ".repeat(100);
    let styles = "<w:styles><w:style w:styleId='t'><w:name w:val='Title'/></w:style></w:styles>";
    let body =
        format!("<w:p><w:pPr><w:pStyle w:val='t'/></w:pPr><w:r><w:t>{long}</w:t></w:r></w:p>");
    let (_folder, path) = word(&body, &[("styles", "styles.xml", styles)]);
    let page = read(&path).unwrap().remove(0);
    assert_eq!(page.title.chars().count(), 255);
    assert_eq!(adf::plain(&page.doc).trim(), long.trim());
}

#[test]
fn picture_ids_can_be_replaced() {
    let folder = folder_of(&[("a.html", b"<img src='image.php'>"), ("image.php", PNG)]);
    let mut page = read(&folder.path().join("a.html")).unwrap().remove(0);
    assert_eq!(page.files[0].0, "image.png");
    let mut seen = Vec::new();
    crate::edits::new_ids(&mut page.doc["content"], &mut |id, _| {
        seen.push(id.to_string());
        Some("real".into())
    });
    assert_eq!(
        (seen, outline(&page.doc)),
        (vec!["image.png".into()], "[img(real)]".into())
    );
}

#[test]
fn html_in_a_line_of_markdown() {
    let folder = folder_of(&[("b.png", PNG)]);
    let read_text = |text: &str| {
        let path = folder.path().join("a.md");
        fs::write(&path, text).unwrap();
        read(&path).unwrap().remove(0)
    };
    let shape = |text: &str| outline(&read_text(text).doc);
    assert_eq!(shape("run `cargo\ntest` now"), "[p[run cargo test now]]");
    let typed = json!({"type": "doc", "content": adf::from_pasted("run `cargo\ntest` now")});
    assert_eq!(outline(&typed), "[p[run cargo/test now]]");
    assert_eq!(shape("a<br>\nb"), "[p[a/b]]");
    assert_eq!(
        shape("a <svg><path d='x'/><text>t</text></svg> b"),
        "[p[a  b]]"
    );
    assert_eq!(shape("a <embed src='x'> b"), "[p[a  b]]");
    let task = "[taskList[taskItem[press A]]]";
    assert_eq!(shape("- [ ] press <kbd>A</kbd>"), task);

    let page = read_text("see <a href='https://x.test'><img src='b.png'></a>");
    let media = &page.doc["content"][1]["content"][0];
    assert_eq!(media["marks"][0]["attrs"]["href"], "https://x.test");
    for text in [
        "<a href='c.md'><img src='b.png'></a> x",
        "[![](b.png)](c.md)",
    ] {
        let page = read_text(text);
        assert!(!page.doc.to_string().contains("c.md"));
        assert_eq!(page.left_out, ["1 link to another file"], "{text}");
    }
    assert_eq!(
        outline(&crate::editor::from_html("<title/><p>a</p>")),
        "[p[a]]"
    );
}

#[test]
fn shared_room() {
    let folder = folder_of(&[("a.md", b"some words")]);
    let path = folder.path().join("a.md");
    let mut room = Room {
        unpacked: 100,
        held: 5,
    };
    let error = read_in(&path, &mut room).unwrap_err();
    assert_eq!(error, ImportError::Together);
    // Pictures of a file before it count too.
    let mut room = Room {
        unpacked: 1000,
        held: 40,
    };
    let folder = folder_of(&[("a.html", b"<img src='x.png'>"), ("x.png", PNG)]);
    let path = folder.path().join("a.html");
    assert_eq!(read_in(&path, &mut room).unwrap()[0].files.len(), 1);
    let page = read_in(&path, &mut room).unwrap().remove(0);
    assert_eq!(page.left_out, [format!("Picture x.png: {TOO_MANY}")]);
}

#[test]
fn folders_that_stay_closed() {
    let deep = format!("{}a.md", "d/".repeat(folder::DEEPEST + 1));
    let folder = folder_of(&[
        (&*deep, b"deep"),
        ("readme.md", b"words"),
        ("shut/b.md", b"b"),
    ]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shut = folder.path().join("shut");
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        let pages = read(folder.path());
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
        let pages = pages.unwrap();
        let name = folder.path().file_name().unwrap().to_string_lossy();
        assert_eq!(shape(&pages), name);
        assert_eq!(pages[0].left_out.len(), 2, "{:?}", pages[0].left_out);
    }
    let gone = ImportError::Unreadable(io::ErrorKind::NotFound).to_string();
    assert_eq!(gone, "This file isn't there any more.");
}
