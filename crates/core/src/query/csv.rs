//! A list of work items as a file for a spreadsheet.

use std::io::{self, Write};

use crate::{
    adf,
    details::Shown,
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
        Shown::Time(time) => {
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
