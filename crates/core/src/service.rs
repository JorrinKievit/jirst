//! Service spaces: who reads a comment there, and internal notes.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::{
    edits::is_new,
    model::WorkItem,
    store::{Store, StoreError},
};

/// What Jira calls the kind of space in which customers ask for things.
pub(crate) const SERVICE_SPACE: &str = "service_desk";
/// Has no width. It keeps two characters apart that together mean something to Jira.
const APART: char = '\u{200b}';
/// Instead of a picture in a note.
const PICTURE: &str = "(picture)";

impl Store {
    /// Whether a customer asked for this and reads the comments on it. `None` when Jirst doesn't
    /// know what kind of space it is in.
    pub fn is_request(&self, item: &WorkItem) -> Result<Option<bool>, StoreError> {
        is_request(&self.db, item)
    }

    pub(crate) fn is_known_request(&self, id: u64) -> Result<bool, StoreError> {
        let item = self.work_item_in_jira(id)?;
        let is_request = item.map(|item| self.is_request(&item)).transpose()?;
        Ok(is_request.flatten() == Some(true))
    }

    pub(crate) fn request_field(&self) -> Result<Option<String>, StoreError> {
        request_field(&self.db)
    }
}

/// The field with the request type. Only what a customer can see has one.
fn request_field(db: &Connection) -> Result<Option<String>, StoreError> {
    let sql = "SELECT id FROM reference WHERE kind = 'field'
               AND json_extract(json, '$.schema.custom') LIKE '%:vp-origin' LIMIT 1";
    let mut query = db.prepare_cached(sql)?;
    Ok(query.query_row([], |row| row.get(0)).optional()?)
}

pub(crate) fn is_request(db: &Connection, item: &WorkItem) -> Result<Option<bool>, StoreError> {
    let space = &item.fields["project"];
    let own = space["projectTypeKey"].as_str().map(String::from);
    let sql = "SELECT json_extract(json, '$.projectTypeKey') FROM reference
               WHERE kind = 'space' AND (id = ?1 OR json_extract(json, '$.key') = ?2)";
    let place = (space["id"].as_str().unwrap_or_default(), &item.space_key);
    let mut query = db.prepare_cached(sql)?;
    let listed = query.query_row(place, |row| row.get::<_, Option<String>>(0));
    let listed = listed.optional()?.flatten();
    // One of the two can be old. A service space is the careful answer.
    let kind = match listed {
        Some(kind) if own.is_none() || kind == SERVICE_SPACE => Some(kind),
        _ => own,
    };
    Ok(match kind.as_deref() {
        None => None,
        Some(SERVICE_SPACE) => Some(match request_field(db)? {
            // Jira gives a new one no request type.
            _ if is_new(item.id) => false,
            // The local copy leaves empty fields out.
            Some(field) => item.fields.get(field).is_some_and(|it| !it.is_null()),
            None => true,
        }),
        Some(_) => Some(false),
    })
}

/// The same for a work item as Jira just gave it, with the space and the field of
/// [`request_field`]. Whatever isn't clear counts as a request, so nothing goes to a customer by
/// mistake. `None` when even the kind of space isn't there.
pub(crate) fn is_request_in_jira(item: &Value, field: Option<&str>) -> Option<bool> {
    let fields = &item["fields"];
    let kind = fields["project"]["projectTypeKey"].as_str()?;
    let has_none = field.is_some_and(|field| fields.get(field) == Some(&Value::Null));
    Some(kind == SERVICE_SPACE && !has_none)
}

/// The text of a note as Jira takes it. Jira reads it as its old markup, so everything that means
/// something there gets a `\` in front.
pub(crate) fn as_markup(text: &str) -> String {
    let lines: Vec<String> = text.lines().map(line_as_markup).collect();
    lines.join("\n")
}

fn line_as_markup(line: &str) -> String {
    let inside = line.trim_start_matches([' ', '\t']);
    let mut out = String::new();
    // Jira drops normal spaces at the start.
    for space in line[..line.len() - inside.len()].chars() {
        out.push_str(if space == '\t' {
            "\u{a0}\u{a0}\u{a0}\u{a0}"
        } else {
            "\u{a0}"
        });
    }
    let start = inside.split('.').next().unwrap_or_default();
    if inside.contains('.') && matches!(start, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "bq") {
        out.push(APART);
    }
    let mut rest = inside;
    let mut before = None;
    while let Some(letter) = rest.chars().next() {
        let is_start = !before.is_some_and(char::is_alphanumeric);
        if is_start && (rest.starts_with("https://") || rest.starts_with("http://")) {
            // Jira leaves an address alone, and a `\` would end up in it.
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            before = rest[..end].chars().next_back();
            rest = &rest[end..];
            continue;
        }
        rest = &rest[letter.len_utf8()..];
        let mut next = rest.chars();
        let next = (next.next(), next.next());
        match letter {
            '\\' => {
                let more = rest.len() - rest.trim_start_matches('\\').len();
                let after = rest[more..].chars().next();
                let is_word = after.is_some_and(char::is_alphanumeric);
                let is_plain = match more {
                    0 => is_word || matches!(after, None | Some(' ')),
                    // Such as `\\server`.
                    1 => is_word,
                    _ => false,
                };
                for _ in 0..=more {
                    out.push('\\');
                    if !is_plain {
                        out.push(APART);
                    }
                }
                rest = &rest[more..];
            }
            '*' | '_' | '-' | '+' | '^' | '~' | '?' | '{' | '}' | '[' | ']' | '!' | '|' | '#'
            | '(' | ')' => out.extend(['\\', letter]),
            // `:D` and `:P` would become pictures.
            ':' if matches!(next.0, Some('D' | 'P' | 'p'))
                && !next.1.is_some_and(char::is_alphanumeric) =>
            {
                out.extend([letter, APART]);
            }
            _ => out.push(letter),
        }
        before = Some(letter);
    }
    out
}

/// What is left of a text to compare it with what Jira made of it.
fn letters(text: &str) -> String {
    let keeps = |letter: &char| !letter.is_whitespace() && *letter != APART;
    text.chars().filter(keeps).collect()
}

/// Whether the body of a comment, as Jira gives it, is what Jira made of a note with this text.
pub fn is_the_note(body: &Value, text: &str) -> bool {
    letters(&crate::adf::plain(body)) == letters(text)
}

/// A plain text as a document.
pub fn as_document(text: &str) -> Value {
    let lines = text.lines().map(|line| match line.is_empty() {
        true => json!({"type": "paragraph", "content": []}),
        false => json!({"type": "paragraph", "content": [{"type": "text", "text": line}]}),
    });
    json!({"type": "doc", "version": 1, "content": lines.collect::<Vec<_>>()})
}

/// A document as a plain text, with its lines. The address of a link comes after its words, and a
/// picture leaves a word in its place.
pub fn as_text(document: &Value) -> String {
    fn address(part: &Value) -> Option<&str> {
        let mut marks = part["marks"].as_array()?.iter();
        marks.find(|it| it["type"] == "link")?["attrs"]["href"].as_str()
    }
    fn lines(node: &Value, out: &mut Vec<String>) {
        match node["type"].as_str() {
            Some("media") => return out.push(PICTURE.into()),
            // Links with a line of their own.
            Some("blockCard" | "embedCard") => {
                let url = node["attrs"]["url"].as_str().unwrap_or_default();
                return out.push(url.into());
            }
            _ => {}
        }
        let content = node["content"].as_array().map_or(&[][..], Vec::as_slice);
        let is_text = |it: &Value| {
            matches!(
                it["type"].as_str(),
                Some(
                    "text"
                        | "hardBreak"
                        | "emoji"
                        | "mention"
                        | "date"
                        | "status"
                        | "inlineCard"
                        | "mediaInline"
                )
            )
        };
        if content.is_empty() || content.iter().any(is_text) {
            let mut line = String::new();
            for (at, part) in content.iter().enumerate() {
                match part["type"].as_str() {
                    Some("text") => line += part["text"].as_str().unwrap_or_default(),
                    Some("hardBreak") => line.push('\n'),
                    Some("mediaInline") => line += PICTURE,
                    _ => line += &crate::adf::plain(part),
                }
                // Part of a link can be bold, and it is still one link.
                let next = content.get(at + 1).and_then(address);
                if let Some(url) = address(part).filter(|url| next != Some(*url))
                    && !line.ends_with(url)
                {
                    line += &format!(" {url}");
                    let next = content.get(at + 1).and_then(|it| it["text"].as_str());
                    if next.is_some_and(|it| !it.starts_with(char::is_whitespace)) {
                        line.push(' ');
                    }
                }
            }
            out.push(line);
            return;
        }
        for part in content {
            lines(part, out);
        }
    }
    let mut all = Vec::new();
    lines(document, &mut all);
    all.join("\n").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jira showed each of these as it was typed, on 2026-12-25.
    #[test]
    fn markup() {
        for (text, sent) in [
            (
                "*x* _u_ {code} [a|b] !c.png!",
                r"\*x\* \_u\_ \{code\} \[a\|b\] \!c.png\!",
            ),
            ("- a\n# b\n----", "\\- a\n\\# b\n\\-\\-\\-\\-"),
            ("h1. Head\nbq. Quote", "\u{200b}h1. Head\n\u{200b}bq. Quote"),
            ("h1 and h1. here", "h1 and h1. here"),
            (r"C:\new \\server\share end\", r"C:\new \\server\share end\"),
            (r"\*x", "\\\u{200b}\\*x"),
            (r"a \\ b", "a \\\u{200b}\\\u{200b} b"),
            (":) :D Note:Details", ":\\) :\u{200b}D Note:Details"),
            ("  in", "\u{a0}\u{a0}in"),
            (
                "see https://x.test/a_b?c=*d* _e_",
                r"see https://x.test/a_b?c=*d* \_e\_",
            ),
        ] {
            assert_eq!(as_markup(text), sent, "{text}");
        }
    }

    #[test]
    fn note_is_found_back() {
        let text = "One  two\n\n:D \\*x";
        assert!(is_the_note(
            &as_document("One two\n:\u{200b}D \\\u{200b}*x"),
            text
        ));
        assert!(!is_the_note(&as_document("One"), text));
        assert_eq!(as_text(&as_document("One\n\nTwo")), "One\n\nTwo");
        let rich = crate::adf::from_markdown("**One** two\n\n- three\n- four");
        assert_eq!(as_text(&rich), "One two\nthree\nfour");
        let link =
            crate::adf::from_markdown("See [our docs](https://x.test/a) now https://x.test/b");
        assert_eq!(
            as_text(&link),
            "See our docs https://x.test/a now https://x.test/b"
        );
        let picture = json!({"type": "doc", "content": [{"type": "mediaSingle",
            "content": [{"type": "media", "attrs": {"id": "1"}}]},
            {"type": "blockCard", "attrs": {"url": "https://x.test"}}]});
        assert_eq!(as_text(&picture), "(picture)\nhttps://x.test");
    }
}
