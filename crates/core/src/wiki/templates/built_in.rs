//! What the templates that come with Confluence need besides answers.

use quick_xml::escape::escape;

use super::{
    Filling,
    storage::{Parts, What},
};

/// Confluence makes these itself for the page above the pages of a blueprint, and for "Share a link" from what is
/// behind the link. No request gives them.
const ONLY_FOR_BLUEPRINT: [&str; 5] = [
    "createFromTemplateMacro",
    "contentReportTableMacro",
    "reportContentXHTML",
    "htmlLink",
    "linkMetaDataHtml",
];

pub fn only_for_blueprint(parts: &Parts) -> bool {
    let only = |what: &What| matches!(what, What::Variable { name, raw: true } if ONLY_FOR_BLUEPRINT.contains(&name.as_str()));
    parts.pieces.iter().any(|piece| only(&piece.what))
}

/// Whether `value` has something for it, so nobody has to be asked.
pub fn is_known(name: &str) -> bool {
    matches!(
        name,
        "currentDateLozenge" | "documentOwner" | "contentbylabelMacro"
    )
}

/// In storage format.
pub fn value(name: &str, filling: &Filling) -> Option<String> {
    match name {
        "currentDateLozenge" => Some(format!(
            r#"<time datetime="{}" />"#,
            filling.today.format("%Y-%m-%d")
        )),
        "documentOwner" => Some(format!(
            r#"<ac:link><ri:user ri:account-id="{}" /></ac:link>"#,
            escape(filling.me)
        )),
        // A list of articles with the same labels. Which labels isn't in the template.
        "contentbylabelMacro" => Some(String::new()),
        _ => None,
    }
}

/// Such as `retrospectives.blueprint.heading.main`. A few keys are just the text.
pub fn is_key(text: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    };
    text.contains('.') && text.split('.').all(part)
}

/// Words for a key that Confluence has none for: the last part that says something.
pub fn words(key: &str) -> String {
    if !is_key(key) {
        return key.to_string();
    }
    let says_something = |part: &&str| {
        let part = part.trim_end_matches(|c: char| c.is_ascii_digit());
        !matches!(
            part,
            "" | "blueprint"
                | "content"
                | "description"
                | "heading"
                | "label"
                | "name"
                | "placeholder"
                | "template"
                | "text"
                | "title"
        )
    };
    let last = key.rsplit('.').next().unwrap_or(key);
    let words = key
        .rsplit('.')
        .find(says_something)
        .unwrap_or(last)
        .replace(['-', '_'], " ");
    let mut letters = words.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}
