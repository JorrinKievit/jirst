//! A list of work items as a file for a spreadsheet.

use std::io::{self, Write};

use crate::{
    adf,
    details::Shown,
    editor::html::escape,
    jql::Names,
    model::{Reference, WorkItem},
    query::cell,
};

/// Writes the names of the columns and then a line per work item. Ends with everything written.
pub fn write_csv(
    out: &mut impl Write,
    items: impl Iterator<Item = WorkItem>,
    columns: &[Reference],
    names: &Names,
) -> io::Result<()> {
    // Without this mark, Excel reads accents in the wrong way.
    out.write_all("\u{feff}".as_bytes())?;
    write_line(out, columns.iter().map(|column| text(&column.name)))?;
    for item in items {
        let cells = columns.iter().map(|column| written(&item, column, names));
        write_line(out, cells)?;
    }
    out.flush()
}

/// A cell of a table that isn't about the fields of work items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plain {
    /// Words from Jira or Jirst.
    Text(String),
    /// A number or date that Jirst wrote, which a spreadsheet may read as one.
    Value(String),
}

impl Plain {
    /// Without what a spreadsheet would run.
    pub(crate) fn safe(&self) -> String {
        match self {
            Plain::Text(it) => text(it),
            Plain::Value(it) => it.clone(),
        }
    }
}

/// Writes any table in the same way. The first row has the names of the columns.
pub fn write_table(out: &mut impl Write, rows: &[Vec<Plain>]) -> io::Result<()> {
    out.write_all("\u{feff}".as_bytes())?;
    for row in rows {
        write_line(out, row.iter().map(Plain::safe))?;
    }
    out.flush()
}

/// The same table to paste in a spreadsheet.
pub fn for_clipboard(rows: &[Vec<Plain>]) -> String {
    let rows = rows.iter().map(|row| {
        // These would start another cell. Before the rule, which looks at how a cell starts.
        let cells = row.iter().map(|cell| match cell {
            Plain::Text(it) => text(&it.replace(['\t', '\r', '\n'], " ")),
            Plain::Value(it) => it.clone(),
        });
        cells.collect::<Vec<_>>().join("\t")
    });
    rows.collect::<Vec<_>>().join("\n")
}

/// Work items to paste somewhere else, as text and as html: a line each, with the key, the summary
/// and the link. Each starts with its key, so no spreadsheet runs a summary. One that Jira doesn't
/// have yet has no link.
pub fn links<'a>(
    items: impl Iterator<Item = (&'a str, &'a str, Option<&'a str>)>,
) -> (String, String) {
    let (mut texts, mut html) = (Vec::new(), String::new());
    for (key, summary, link) in items {
        let link_text = link.map(|link| format!(" {link}")).unwrap_or_default();
        texts.push(format!("{key} {summary}{link_text}"));
        let (key, summary) = (escape(key), escape(summary));
        let key = match link {
            Some(link) => format!("<a href=\"{}\">{key}</a>", escape(link)),
            None => key,
        };
        html += &format!("<p>{key} {summary}</p>");
    }
    (texts.join("\n"), html)
}

fn write_line(out: &mut impl Write, cells: impl Iterator<Item = String>) -> io::Result<()> {
    for (at, cell) in cells.enumerate() {
        if at > 0 {
            out.write_all(b",")?;
        }
        if cell.contains(['"', ',', ';', '\r', '\n']) || cell.trim() != cell {
            write!(out, "\"{}\"", cell.replace('"', "\"\""))?;
        } else {
            out.write_all(cell.as_bytes())?;
        }
    }
    out.write_all(b"\r\n")
}

fn written(item: &WorkItem, column: &Reference, names: &Names) -> String {
    match cell(item, column) {
        Shown::Number(number) => number.to_string(),
        Shown::Date(date) => date.format("%Y-%m-%d").to_string(),
        Shown::Time(time) | Shown::Due(time) => {
            let time = time.with_timezone(&names.zone());
            time.format("%Y-%m-%d %H:%M:%S %:z").to_string()
        }
        Shown::Text(it) | Shown::Link(it) => text(&it),
        Shown::Person(person) => text(&person.name),
        Shown::People(people) => {
            let names: Vec<_> = people.into_iter().map(|person| person.name).collect();
            text(&names.join(", "))
        }
        Shown::Tags(tags) => text(&tags.join(", ")),
        Shown::WorkItem { key, summary } => text(&format!("{key} {summary}")),
        Shown::Rich(document) => {
            text(&adf::to_markdown(&document).unwrap_or_else(|| adf::plain(&document)))
        }
        // Better unreadable than gone.
        Shown::Unknown => text(&item.fields[&*column.id].to_string()),
    }
}

/// Puts a `'` in front of what Excel would run. Where it wants `;` between cells, it also starts
/// a new cell after one of those or a line break inside a text.
fn text(text: &str) -> String {
    let mut safe = String::with_capacity(text.len() + 1);
    let mut before = "";
    for (at, cell) in text.split_inclusive([';', '\r', '\n']).enumerate() {
        // Excel reads quotes there as none at all.
        let start = cell.trim_start_matches(|c: char| c.is_whitespace() || c == '"');
        // On a new line, a dash with a space is an item of a list.
        let new_line = at > 0 && before.ends_with(['\r', '\n']);
        let item = new_line && start.starts_with("- ");
        let odd = at == 0 && cell.starts_with(['\t', '\r', '\n']);
        let runs = start.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']);
        if odd || (runs && !item) {
            safe.push('\'');
        }
        safe += cell;
        before = cell;
    }
    safe
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{jql::tests::Site, model::RefKind};

    /// The cells of one column, as they are in the file.
    fn file(id: &str, kind: &str, values: &[Value]) -> String {
        let site = Site::new();
        let column = Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: "Één".into(),
            json: json!({"schema": {"type": kind}}),
        };
        let items = values.iter().map(|value| WorkItem {
            id: 1,
            key: "AB-1".into(),
            space_key: "AB".into(),
            updated: "2026-12-24T10:00:00Z".parse().unwrap(),
            fields: json!({ id: value }),
        });
        let mut out = Vec::new();
        write_csv(&mut out, items, &[column], &site.names).unwrap();
        let text = String::from_utf8(out).unwrap();
        text.strip_prefix("\u{feff}Één\r\n").unwrap().into()
    }

    #[test]
    fn any_table() {
        let text = |it: &str| Plain::Text(it.into());
        let value = |it: &str| Plain::Value(it.into());
        let rows = [
            vec![text("What"), text("Left")],
            vec![text("=1+1, \"x\""), value("-3")],
            vec![text("a\t=b\n-1"), text("-3")],
        ];
        let mut out = Vec::new();
        write_table(&mut out, &rows[..2]).unwrap();
        let file = "\u{feff}What,Left\r\n\"'=1+1, \"\"x\"\"\",-3\r\n";
        assert_eq!(String::from_utf8(out).unwrap(), file);
        let copied = "What\tLeft\n'=1+1, \"x\"\t-3\na =b -1\t'-3";
        assert_eq!(for_clipboard(&rows), copied);
    }

    #[test]
    fn copied_links() {
        let items = [
            ("AB-1", "a < b & \"c\"", Some("https://x/browse/AB-1")),
            ("New", "=1+1", None),
        ];
        let (text, html) = links(items.into_iter());
        assert_eq!(text, "AB-1 a < b & \"c\" https://x/browse/AB-1\nNew =1+1");
        assert_eq!(
            html,
            "<p><a href=\"https://x/browse/AB-1\">AB-1</a> a &lt; b &amp; &quot;c&quot;</p>\
             <p>New =1+1</p>"
        );
    }

    #[test]
    fn csv() {
        for (kind, value, written) in [
            ("string", json!("a, b"), "\"a, b\""),
            ("string", json!("say \"x\""), "\"say \"\"x\"\"\""),
            ("string", json!("one\ntwo"), "\"one\ntwo\""),
            ("string", json!("=HYPERLINK(1)"), "'=HYPERLINK(1)"),
            ("string", json!("+31 6"), "'+31 6"),
            ("string", json!("-5"), "'-5"),
            ("string", json!("@a"), "'@a"),
            ("string", json!(" =1+1"), "' =1+1"),
            ("string", json!("＝1+1"), "'＝1+1"),
            ("string", json!("x;=1+1;y"), "\"x;'=1+1;y\""),
            (
                "string",
                json!("one\n- two; three"),
                "\"one\n- two; three\"",
            ),
            ("string", json!("x;- 1+1"), "\"x;'- 1+1\""),
            ("string", json!("x;\"=1+1"), "\"x;'\"\"=1+1\""),
            ("string", json!("x; \t=1+1"), "\"x;' \t=1+1\""),
            ("string", json!("a = b - c "), "\"a = b - c \""),
            ("string", json!("\t=1"), "'\t=1"),
            ("number", json!(-5.0), "-5"),
            ("number", json!(0.5), "0.5"),
            ("date", json!("2026-12-24"), "2026-12-24"),
            (
                "datetime",
                json!("2026-12-24T19:59:18.731+0000"),
                "2026-12-24 20:59:18 +01:00",
            ),
            ("array", json!(["a", "b"]), "\"a, b\""),
            ("array", json!([{"id": "1", "name": "=1"}]), "'=1"),
            (
                "user",
                json!({"accountId": "70121:kim", "displayName": "Kim Sample"}),
                "Kim Sample",
            ),
            ("any", json!({"links": 1}), "\"{\"\"links\"\":1}\""),
            ("any", Value::Null, ""),
        ] {
            assert_eq!(
                file("customfield_1", kind, &[value]),
                format!("{written}\r\n")
            );
        }
        let rich = json!({"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "One"}]},
            {"type": "paragraph", "content": [{"type": "text", "text": "two"}]},
        ]});
        assert_eq!(file("description", "string", &[rich]), "\"One\n\ntwo\"\r\n");
        assert_eq!(file("x", "string", &[json!("a"), json!("b")]), "a\r\nb\r\n");
    }
}
