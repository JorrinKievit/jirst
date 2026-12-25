//! What the buttons above a comment do to its Markdown, and the mentions in it.

use std::ops::Range;

use jirst_core::{adf, edits::Person};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Bold,
    Italic,
    Strike,
    Code,
    Heading,
    Bullets,
    Numbers,
    Quote,
    Link,
}

/// One change of a text.
#[derive(Debug, PartialEq, Eq)]
pub struct Edited {
    /// What `text` takes the place of.
    pub range: Range<usize>,
    pub text: String,
    /// What is selected after it.
    pub select: Range<usize>,
}

/// The change that this button makes. A second press takes it back.
pub fn apply(tool: Tool, text: &str, selected: Range<usize>) -> Edited {
    match tool {
        Tool::Bold => wrap(text, selected, "**"),
        Tool::Italic => wrap(text, selected, "*"),
        Tool::Strike => wrap(text, selected, "~~"),
        Tool::Code if text[selected.clone()].trim().contains('\n') => code_block(text, selected),
        Tool::Code => code(text, selected),
        Tool::Heading | Tool::Bullets | Tool::Numbers | Tool::Quote => lines(tool, text, selected),
        Tool::Link => link(text, selected),
    }
}

/// How many of this character are at the end of `before` and at the start of `after`.
fn around(before: &str, after: &str, sign: char) -> usize {
    let left = before.len() - before.trim_end_matches(sign).len();
    let right = after.len() - after.trim_start_matches(sign).len();
    left.min(right)
}

/// Without the spaces at both ends, because Markdown wants its signs right at the words.
fn trimmed(text: &str, range: Range<usize>) -> Range<usize> {
    let picked = &text[range.clone()];
    if picked.trim().is_empty() {
        return range;
    }
    let start = range.start + picked.len() - picked.trim_start().len();
    start..start + picked.trim().len()
}

fn wrap(text: &str, selected: Range<usize>, mark: &str) -> Edited {
    let range = trimmed(text, selected);
    let picked = &text[range.clone()];
    let sign = if mark == "~~" { '~' } else { '*' };
    // Three stars are bold and italic.
    let is_on = |count: usize| match mark {
        "*" => count % 2 == 1,
        _ => count >= 2,
    };
    if is_on(around(&text[..range.start], &text[range.end..], sign)) {
        let start = range.start - mark.len();
        return Edited {
            range: start..range.end + mark.len(),
            text: picked.into(),
            select: start..start + picked.len(),
        };
    }
    let signs = picked.len() - picked.trim_start_matches(sign).len();
    let signs = signs.min(picked.len() - picked.trim_end_matches(sign).len());
    if is_on(signs) && picked.len() > 2 * signs {
        let words = &picked[mark.len()..picked.len() - mark.len()];
        return Edited {
            select: range.start..range.start + words.len(),
            range,
            text: words.into(),
        };
    }
    if !picked.contains('\n') {
        let start = range.start + mark.len();
        return Edited {
            select: start..start + picked.len(),
            text: format!("{mark}{picked}{mark}"),
            range,
        };
    }
    // Every line on its own, because these signs don't reach over a blank one.
    let is_whole = text[..range.start].is_empty() || text[..range.start].ends_with('\n');
    let all = picked.split('\n').enumerate().map(|(at, line)| {
        let head = if at > 0 || is_whole { prefix(line) } else { 0 };
        let words = trimmed(line, head..line.len());
        if line[words.clone()].trim().is_empty() {
            return line.to_string();
        }
        let (before, after) = (&line[..words.start], &line[words.end..]);
        format!("{before}{mark}{}{mark}{after}", &line[words])
    });
    let all = all.collect::<Vec<_>>().join("\n");
    Edited {
        select: range.start..range.start + all.len(),
        range,
        text: all,
    }
}

fn longest_ticks(text: &str) -> usize {
    let rows = text.split(|c| c != '`').map(str::len);
    rows.max().unwrap_or_default()
}

fn code(text: &str, selected: Range<usize>) -> Edited {
    let range = trimmed(text, selected);
    let picked = &text[range.clone()];
    if around(&text[..range.start], &text[range.end..], '`') == 1 {
        let start = range.start - 1;
        return Edited {
            range: start..range.end + 1,
            text: picked.into(),
            select: start..start + picked.len(),
        };
    }
    let ticks = "`".repeat(longest_ticks(picked) + 1);
    let has_edge = picked.starts_with('`') || picked.ends_with('`');
    let space = if has_edge { " " } else { "" };
    let start = range.start + ticks.len() + space.len();
    Edited {
        select: start..start + picked.len(),
        text: format!("{ticks}{space}{picked}{space}{ticks}"),
        range,
    }
}

/// From the start of the first line to the end of the last.
fn whole_lines(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[range.end..].find('\n');
    start..end.map_or(text.len(), |at| range.end + at)
}

fn code_block(text: &str, selected: Range<usize>) -> Edited {
    let range = whole_lines(text, trimmed(text, selected));
    let picked = &text[range.clone()];
    let fence = "`".repeat((longest_ticks(picked) + 1).max(3));
    let start = range.start + fence.len() + 1;
    Edited {
        select: start..start + picked.len(),
        text: format!("{fence}\n{picked}\n{fence}"),
        range,
    }
}

/// How much of a line makes it part of a list, a heading or a quote.
fn prefix(line: &str) -> usize {
    let mut at = line.len() - line.trim_start().len();
    while line[at..].starts_with("> ") {
        at += 2;
    }
    at + own_prefix(&line[at..])
}

/// The same for a line without spaces in front, and without quotes.
fn own_prefix(line: &str) -> usize {
    if ["- ", "* ", "+ "].iter().any(|it| line.starts_with(it)) {
        return 2;
    }
    let signs = line.len() - line.trim_start_matches('#').len();
    if (1..=6).contains(&signs) && line[signs..].starts_with(' ') {
        return signs + 1;
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let is_number = (1..=9).contains(&digits)
        && (line[digits..].starts_with(". ") || line[digits..].starts_with(") "));
    if is_number { digits + 2 } else { 0 }
}

fn lines(tool: Tool, text: &str, selected: Range<usize>) -> Edited {
    let range = whole_lines(text, selected.clone());
    let all: Vec<&str> = text[range.clone()].split('\n').collect();
    let split = |line: &str| {
        let words = line.trim_start();
        let words = &words[own_prefix(words)..];
        (line.len() - line.trim_start().len(), words.to_string())
    };
    let is_on = |line: &&str| {
        let line = line.trim_start();
        match tool {
            Tool::Quote => line.starts_with("> "),
            Tool::Heading => line.starts_with('#') && own_prefix(line) > 0,
            Tool::Numbers => line.starts_with(|c: char| c.is_ascii_digit()) && own_prefix(line) > 0,
            _ => !line.starts_with(['#', '>']) && own_prefix(line) == 2,
        }
    };
    let is_alone = all.len() == 1;
    let has_words = |line: &&&str| is_alone || !line.trim().is_empty();
    let goes_off = all.iter().filter(has_words).all(is_on);
    let mut number = 0;
    let new = all.iter().map(|line| {
        if !has_words(&line) {
            return line.to_string();
        }
        if tool == Tool::Quote {
            return match goes_off {
                true => line.trim_start()[2..].to_string(),
                false => format!("> {line}"),
            };
        }
        let (room, words) = split(line);
        let room = &line[..room];
        number += 1;
        match tool {
            _ if goes_off => format!("{room}{words}"),
            Tool::Numbers => format!("{room}{number}. {words}"),
            Tool::Heading => format!("### {words}"),
            _ => format!("{room}- {words}"),
        }
    });
    let mut new = new.collect::<Vec<_>>().join("\n");
    let end = range.start + new.len();
    let select = match selected.is_empty() {
        true => {
            let caret = end
                .saturating_sub(range.end - selected.end)
                .max(range.start);
            caret..caret
        }
        false => range.start..end,
    };
    // Otherwise the next line becomes part of the last item.
    let next = text[range.end..].strip_prefix('\n');
    let next = next.and_then(|rest| rest.split('\n').next());
    let is_swallowed = next.is_some_and(|line| !line.trim().is_empty() && prefix(line) == 0);
    if is_swallowed && !goes_off && tool != Tool::Heading {
        new.push('\n');
    }
    Edited {
        range,
        text: new,
        select,
    }
}

fn link(text: &str, selected: Range<usize>) -> Edited {
    let range = trimmed(text, selected);
    let picked = &text[range.clone()];
    let is_address = ["https://", "http://"]
        .iter()
        .any(|it| picked.starts_with(it))
        && !picked.contains(char::is_whitespace);
    let (text, caret) = match is_address {
        true => (format!("[]({picked})"), 1),
        // In the address, or first in the words when there are none.
        false if picked.trim().is_empty() => ("[]()".to_string(), 1),
        false => (format!("[{picked}]()"), picked.len() + 3),
    };
    let caret = range.start + caret;
    Edited {
        range,
        text,
        select: caret..caret,
    }
}

/// How a mention looks in Markdown.
pub fn mention(person: &Person) -> String {
    let name = format!("@{}", person.name.trim());
    let mention = json!({"type": "mention", "attrs": {"id": person.id, "text": name}});
    let line = json!({"type": "paragraph", "content": [mention]});
    let document = json!({"type": "doc", "version": 1, "content": [line]});
    // The other one never happens with a name that Jira gives.
    let text = adf::to_markdown(&document).unwrap_or(name);
    text.trim_end().into()
}

pub struct Mention {
    pub range: Range<usize>,
    pub id: String,
    /// Such as "@Kim".
    pub name: String,
}

/// The mentions in a Markdown text.
pub fn mentions(text: &str) -> Vec<Mention> {
    const MIDDLE: &str = "](mention:";
    let found = text.match_indices(MIDDLE).filter_map(|(middle, _)| {
        let is_plain = |at: usize| {
            let before = &text[..at];
            (before.len() - before.trim_end_matches('\\').len()).is_multiple_of(2)
        };
        let line = text[..middle].rfind('\n').map_or(0, |at| at + 1);
        let mut opens = text[line..middle].rmatch_indices('[');
        let start = opens.find(|(at, _)| is_plain(line + at))?.0 + line;
        let id = middle + MIDDLE.len();
        let end = id + text[id..].find([')', '\n', ' '])?;
        let name = &text[start + 1..middle];
        if !name.starts_with('@') || !is_plain(middle) || end == id || !text[end..].starts_with(')')
        {
            return None;
        }
        let mut shown = String::new();
        let mut letters = name.chars().peekable();
        while let Some(letter) = letters.next() {
            let is_escape = letters.peek().is_some_and(char::is_ascii_punctuation);
            match letter {
                '\\' if is_escape => shown.extend(letters.next()),
                _ => shown.push(letter),
            }
        }
        Some(Mention {
            range: start..end + 1,
            id: text[id..end].into(),
            name: shown,
        })
    });
    found.collect()
}

/// Where the `@` of the name is that someone is typing at the caret.
pub fn mention_before(text: &str, caret: usize) -> Option<usize> {
    /// Nobody has a longer name.
    const LONGEST: usize = 80;
    let at = text[..caret].rfind('@')?;
    let typed = &text[at + 1..caret];
    let starts = text[..at].chars().next_back();
    // Not in an address, such as sam@example.com.
    let starts = starts.is_none_or(|it| it.is_whitespace() || it == '(');
    let is_name = !typed.starts_with(char::is_whitespace) && !typed.contains('\n');
    (starts && is_name && typed.len() <= LONGEST).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is the caret, and `<` and `>` are around what is selected.
    fn after(tool: Tool, marked: &str) -> String {
        let text = marked.replace(['|', '«', '»'], "");
        let start = marked.find(['|', '«']).unwrap();
        let end = marked.find('»').map_or(start, |at| at - '«'.len_utf8());
        let edited = apply(tool, &text, start..end);
        let mut new = text.clone();
        new.replace_range(edited.range, &edited.text);
        match edited.select.is_empty() {
            true => new.insert(edited.select.start, '|'),
            false => {
                new.insert(edited.select.end, '»');
                new.insert(edited.select.start, '«');
            }
        }
        new
    }

    #[test]
    fn signs_around_words() {
        for (tool, before, expected) in [
            (Tool::Bold, "a «b» c", "a **«b»** c"),
            (Tool::Bold, "a« b »c", "a **«b»** c"),
            (Tool::Bold, "|", "**|**"),
            (Tool::Bold, "**|**", "|"),
            (Tool::Italic, "**«b»**", "***«b»***"),
            (Tool::Italic, "***«b»***", "**«b»**"),
            (Tool::Bold, "«**b**»", "«b»"),
            (Tool::Strike, "«b»", "~~«b»~~"),
            (Tool::Bold, "«a\n\n- b »", "«**a**\n\n- **b**» "),
            (Tool::Code, "«b»", "`«b»`"),
            (Tool::Code, "`«b»`", "«b»"),
            (Tool::Code, "«a`b`»", "`` «a`b`» ``"),
            (Tool::Code, "x\na«a\nb»b", "x\n```\n«aa\nbb»\n```"),
            (Tool::Link, "«here»", "[here](|)"),
            (Tool::Link, "«https://a.example»", "[|](https://a.example)"),
            (Tool::Link, "|", "[|]()"),
        ] {
            assert_eq!(after(tool, before), expected, "{tool:?} {before}");
        }
    }

    #[test]
    fn signs_before_lines() {
        for (tool, before, expected) in [
            (Tool::Bullets, "|", "- |"),
            (Tool::Bullets, "- |", "|"),
            (Tool::Bullets, "on|e", "- on|e"),
            (Tool::Bullets, "«one\n\ntwo»", "«- one\n\n- two»"),
            (Tool::Numbers, "«- one\n- two»", "«1. one\n2. two»"),
            (Tool::Numbers, "«1. one\n2. two»", "«one\ntwo»"),
            (Tool::Heading, "# o|ne", "o|ne"),
            (Tool::Heading, "o|ne\ntwo", "### o|ne\ntwo"),
            // The next line stays outside the list.
            (Tool::Bullets, "o|ne\ntwo", "- o|ne\n\ntwo"),
            (Tool::Quote, "«- one\n- two»", "«> - one\n> - two»"),
            (Tool::Quote, "> o|ne", "o|ne"),
        ] {
            assert_eq!(after(tool, before), expected, "{tool:?} {before}");
        }
    }

    #[test]
    fn mentions_in_a_text() {
        let person = Person {
            id: "70121:abc".into(),
            name: "Kim [ops]".into(),
            email: None,
        };
        let one = mention(&person);
        assert_eq!(one, r"[@Kim \[ops\]](mention:70121:abc)");
        let text = format!("é [x](mention:) {one}, {one}\n[a](mention:b)");
        let found = mentions(&text);
        assert_eq!(found.len(), 2);
        assert_eq!(&text[found[1].range.clone()], one);
        assert_eq!(
            (&*found[0].id, &*found[0].name),
            ("70121:abc", "@Kim [ops]")
        );
    }

    #[test]
    fn a_name_that_is_typed() {
        let at = |text: &str| mention_before(text, text.len());
        assert_eq!(at("@"), Some(0));
        assert_eq!(at("Hi @kim de"), Some(3));
        assert_eq!(at("(@k"), Some(1));
        for text in [
            "sam@example.com",
            "@ kim",
            "@kim\nx",
            "[@Kim](mention:a) ",
            "",
        ] {
            assert_eq!(at(text), None, "{text}");
        }
    }
}
