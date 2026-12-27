//! How long reading a text takes.

use serde_json::Value;

use crate::adf;

/// What Confluence counts with.
const PER_MINUTE: usize = 265;

/// How many words a text has. Signs alone, such as a dash, aren't words.
// ponytail: a line in a script without spaces, such as Japanese, is one word. Split it by the rules
// of Unicode when someone writes in one.
pub fn words(doc: &Value) -> usize {
    let text = adf::plain(doc);
    let words = text.split_whitespace();
    words
        .filter(|it| it.chars().any(char::is_alphanumeric))
        .count()
}

/// In whole minutes. `None` without words, and never 0.
pub fn minutes(words: usize) -> Option<usize> {
    (words > 0).then(|| ((words + PER_MINUTE / 2) / PER_MINUTE).max(1))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn counts() {
        let text = |words: &str| {
            json!({"type": "doc", "content": [{"type": "paragraph",
                "content": [{"type": "text", "text": words}]}]})
        };
        assert_eq!(words(&text("One – two, 3 & four")), 4);
        assert_eq!(words(&json!({"type": "doc", "content": []})), 0);
        let wanted = [
            (0, None),
            (1, Some(1)),
            (397, Some(1)),
            (398, Some(2)),
            (795, Some(3)),
        ];
        for (words, wanted) in wanted {
            assert_eq!(minutes(words), wanted, "{words}");
        }
    }
}
