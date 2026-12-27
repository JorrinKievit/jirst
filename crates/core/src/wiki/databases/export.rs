//! What someone sees of a database, for a spreadsheet or a web page. For everything there is, use a
//! view without filters.

use std::io::{self, Write};

use chrono_tz::Tz;

use super::{Database, Link, Shown, Value};
use crate::{
    adf,
    editor::html::escape,
    query::{Plain, write_table},
};

pub fn csv(out: &mut impl Write, database: &Database, shown: &Shown, zone: Tz) -> io::Result<()> {
    let names = shown.fields.iter().map(|it| Plain::Text(it.name.clone()));
    let mut rows = vec![names.collect::<Vec<_>>()];
    rows.extend(shown.entries.iter().map(|entry| {
        let cells = shown.fields.iter().map(|field| {
            let value = entry.value(&field.id);
            match value {
                // Without its sign or suffix, so a spreadsheet can count with it.
                Value::Number { text, .. } => Plain::Value(text.clone()),
                Value::Day(_) | Value::Time(_) => {
                    Plain::Value(database.text(field, value, zone).into())
                }
                // The address is what someone needs elsewhere.
                Value::Links(links) => {
                    let links: Vec<_> = links.iter().map(with_address).collect();
                    Plain::Text(links.join(", "))
                }
                _ => Plain::Text(database.text(field, value, zone).into()),
            }
        });
        cells.collect()
    }));
    write_table(out, &rows)
}

fn with_address(link: &Link) -> String {
    match &link.label {
        Some(label) if *label != link.url => format!("{label} {}", link.url),
        _ => link.url.clone(),
    }
}

/// A table, for a file and for the clipboard.
pub fn html(database: &Database, shown: &Shown, zone: Tz) -> String {
    // Otherwise a browser reads accents in the wrong way.
    let mut html = String::from("<meta charset=\"utf-8\"><table><thead><tr>");
    for field in &shown.fields {
        html += &format!("<th>{}</th>", safe(&field.name));
    }
    html += "</tr></thead><tbody>";
    for entry in &shown.entries {
        html += "<tr>";
        for field in &shown.fields {
            let value = entry.value(&field.id);
            let cell = match value {
                Value::Links(links) => links.iter().map(anchor).collect::<Vec<_>>().join(", "),
                // The minus of a number is no formula.
                Value::Number { .. } if field.format.is_plain() => {
                    escape(&database.text(field, value, zone))
                }
                _ => safe(&database.text(field, value, zone))
                    .replace("\r\n", "<br>")
                    .replace('\n', "<br>"),
            };
            html += &format!("<td>{cell}</td>");
        }
        html += "</tr>";
    }
    html + "</tbody></table>"
}

/// Someone can paste the table in a spreadsheet, or open the file with one.
fn safe(text: &str) -> String {
    escape(&Plain::Text(text.into()).safe())
}

fn anchor(link: &Link) -> String {
    let text = safe(link.text());
    match adf::is_safe_link(&link.url) {
        true => format!("<a href=\"{}\">{text}</a>", escape(&link.url)),
        false => text,
    }
}
