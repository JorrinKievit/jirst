//! Markdown that turns into formatting while you type it.

use serde_json::json;

use super::{
    Editor, Mark,
    act::{emoji_json, link_mark, picture, web_address, with_mark},
    line::{ATOM, Line},
    tree::{Holder, Node, Path, TextKind},
};
use crate::adf;

impl Editor {
    /// Looks at what is right before the caret. Says whether that turned into something.
    pub(super) fn convert(&mut self) -> bool {
        let head = self.selection.head;
        let Some(path) = self.path(head.text) else {
            return false;
        };
        let Some(text) = self.text_at(&path).filter(|text| !text.is_code()) else {
            return false;
        };
        let before = &text.line.text[..head.at];
        let Some(typed) = before.chars().next_back() else {
            return false;
        };
        if adf::marks_of(&text.line.marks_of_letter(head.at - typed.len_utf8())).code {
            return false;
        }
        let end = head.at - typed.len_utf8();
        if typed != '(' && before[..end].ends_with(']') && self.convert_page(&path, end) {
            return true;
        }
        match typed {
            ' ' => self.convert_start(&path, head.at) || self.convert_address(&path, head.at - 1),
            '-' | '*' | '`' | '_' | '~' => {
                self.convert_line(&path, head.at) || self.convert_marks(&path, head.at)
            }
            ')' => self.convert_link(&path, head.at),
            ':' => self.convert_emoji(&path, head.at),
            _ => false,
        }
    }

    /// `# `, `- `, `1. `, `> ` and `[] ` at the start of a block.
    fn convert_start(&mut self, path: &[usize], at: usize) -> bool {
        let Some(text) = self.text_at(path) else {
            return false;
        };
        let sign = &text.line.text[..at - 1];
        let kind = text.kind.clone();
        if sign.is_empty() || !matches!(kind, TextKind::Paragraph | TextKind::Heading(_)) {
            return false;
        }
        let parent = &path[..path.len() - 1];
        let Some(place) = self.place(parent) else {
            return false;
        };
        let level = sign.len();
        if sign.bytes().all(|c| c == b'#') && level <= 6 {
            if !place.takes("heading") {
                return false;
            }
            self.drop_start(path, at);
            self.change_kind(path, &TextKind::Heading(level as u8));
            return true;
        }
        // In a list there already is one, and a heading can't be in any of these.
        let in_item = self.node(parent).and_then(Node::kind) == Some(&Holder::Item);
        if kind != TextKind::Paragraph || in_item {
            return false;
        }
        let number = sign.strip_suffix(['.', ')']).filter(|it| it.len() <= 9);
        let number = number.filter(|it| it.bytes().all(|c| c.is_ascii_digit()));
        let (holder, name) = match sign {
            "-" | "*" => (Holder::Bullets, "bulletList"),
            ">" => (Holder::Quote, "blockquote"),
            "[]" | "[ ]" | "[x]" => (Holder::Tasks, "taskList"),
            "<>" => (Holder::Decisions, "decisionList"),
            _ => match number.and_then(|it| it.parse().ok()) {
                Some(first) => (Holder::Numbers { first }, "orderedList"),
                None => return false,
            },
        };
        if !place.takes(name) {
            return false;
        }
        let done = sign == "[x]";
        self.drop_start(path, at);
        self.apply(super::Act::Wrap(Some(holder)));
        if done {
            self.apply(super::Act::Check(self.selection.head.text));
        }
        true
    }

    fn drop_start(&mut self, path: &[usize], at: usize) {
        if let Some(text) = self.text_mut(path) {
            text.line.splice(0..at, Line::default());
            let key = text.key;
            self.put_caret(key, 0);
        }
    }

    /// `---`, `***` and three backticks: a whole block at once.
    fn convert_line(&mut self, path: &Path, at: usize) -> bool {
        let Some(text) = self.text_at(path) else {
            return false;
        };
        let sign = text.line.text[..at].to_owned();
        if text.kind != TextKind::Paragraph {
            return false;
        }
        let place = self.place(&path[..path.len() - 1]);
        let Some(place) = place else {
            return false;
        };
        match &*sign {
            "---" | "***" if place.takes("rule") => {
                self.drop_start(path, at);
                self.put_block(Node::whole(json!({"type": "rule"})));
            }
            "```" if text.line.to_code().is_some() => {
                self.drop_start(path, at);
                self.change_kind(path, &TextKind::Code { language: None });
            }
            _ => return false,
        }
        true
    }

    /// `**bold**`, `*italic*`, `~~strike~~` and code between backticks.
    fn convert_marks(&mut self, path: &Path, at: usize) -> bool {
        let Some(text) = self.text_at(path) else {
            return false;
        };
        let line = &text.line;
        // Not over a line break.
        let start = line.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let before = &line.text[start..at];
        let signs = [
            ("**", Mark::Bold),
            ("__", Mark::Bold),
            ("~~", Mark::Strike),
            ("*", Mark::Italic),
            ("_", Mark::Italic),
            ("`", Mark::Code),
        ];
        for (sign, mark) in signs {
            let Some(body) = before.strip_suffix(sign) else {
                continue;
            };
            let Some(open) = body.rfind(sign) else {
                continue;
            };
            let inside = &body[open + sign.len()..];
            let letter = sign.chars().next().unwrap_or_default();
            let starts = body[..open].chars().next_back().is_none_or(|c| {
                c != letter && (c.is_whitespace() || c == ATOM || "([{\"'*_~".contains(c))
            });
            let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
            let inside_fits = !space(inside.chars().next())
                && !space(inside.chars().next_back())
                && !inside.starts_with(letter)
                && !inside.ends_with(letter);
            let open = start + open;
            let marks = line.marks_of_letter(open);
            let content = open + sign.len()..at - sign.len();
            let has_atom = line.atoms.iter().any(|atom| content.contains(&atom.at));
            if !starts
                || !inside_fits
                || adf::marks_of(&marks).code
                || mark == Mark::Code && has_atom
            {
                continue;
            }
            let mut new = line.slice(content);
            let all = 0..new.text.len();
            new.change_marks(all, |marks| with_mark(marks, &mark, true));
            let end = open + new.text.len();
            let key = text.key;
            if let Some(text) = self.text_mut(path) {
                text.line.splice(open..at, new);
            }
            self.put_caret(key, end);
            // What comes next is normal text again.
            self.next_marks = Some(marks);
            return true;
        }
        false
    }

    /// `[text](address)`, and with a `!` in front a picture.
    fn convert_link(&mut self, path: &Path, at: usize) -> bool {
        let Some(text) = self.text_at(path) else {
            return false;
        };
        let line = &text.line;
        let start = line.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let before = &line.text[start..at - 1];
        let Some((label, url)) = before.rsplit_once("](") else {
            return false;
        };
        if url.is_empty() {
            // As Confluence writes a page that doesn't exist: `[Title]()`.
            let (key, end) = (text.key, start + label.len() + 1);
            if !self.convert_page(path, end) {
                return false;
            }
            // Without the brackets around the title.
            let end = end - 2;
            if let Some(text) = self.text_mut(path) {
                text.line.splice(end..end + 2, Line::default());
            }
            self.put_caret(key, end);
            return true;
        }
        let Some(open) = label.rfind('[') else {
            return false;
        };
        let words = &label[open + 1..];
        // An address can have brackets itself. Then the last one ends it.
        let whole = |url: &String| {
            !url.contains(ATOM) && url.matches('(').count() == url.matches(')').count()
        };
        let Some(url) = web_address(url).filter(whole) else {
            return false;
        };
        let open = start + open;
        let marks = line.marks_of_letter(open);
        if adf::marks_of(&marks).code {
            return false;
        }
        let key = text.key;
        if line.text[..open].ends_with('!') {
            if url.starts_with("mailto:") {
                return false;
            }
            let mut attrs = json!({"type": "external", "url": url});
            if !words.is_empty() && !words.contains(ATOM) {
                attrs["alt"] = words.into();
            }
            if let Some(text) = self.text_mut(path) {
                text.line.splice(open - 1..at, Line::default());
            }
            self.put_caret(key, open - 1);
            self.put_block(picture(attrs));
            return true;
        }
        if words.trim().is_empty() {
            return false;
        }
        let mut new = line.slice(open + 1..open + 1 + words.len());
        let all = 0..new.text.len();
        new.change_marks(all, |marks| {
            let mut marks = marks.to_vec();
            marks.retain(|mark| adf::kind(mark) != "link");
            marks.push(link_mark(&url));
            marks
        });
        let end = open + new.text.len();
        if let Some(text) = self.text_mut(path) {
            text.line.splice(open..at, new);
        }
        self.put_caret(key, end);
        self.next_marks = Some(marks);
        true
    }

    fn convert_emoji(&mut self, path: &Path, at: usize) -> bool {
        let Some(text) = self.text_at(path) else {
            return false;
        };
        let before = &text.line.text[..at - 1];
        let Some(open) = before.rfind(':') else {
            return false;
        };
        let starts = before[..open].chars().next_back();
        let Some(emoji) = emojis::get_by_shortcode(&before[open + 1..])
            .filter(|_| starts.is_none_or(|c| !c.is_alphanumeric() && c != ':'))
        else {
            return false;
        };
        let line = Line::atom(emoji_json(emoji));
        let end = open + line.text.len();
        let key = text.key;
        if let Some(text) = self.text_mut(path) {
            text.line.splice(open..at, line);
        }
        self.put_caret(key, end);
        true
    }

    /// The address that ends here becomes a link, when a space or a new line comes after it.
    pub(super) fn convert_address(&mut self, path: &Path, end: usize) -> bool {
        let Some(text) = self.text_at(path) else {
            return false;
        };
        let line = &text.line;
        let before = &line.text[..end];
        let start = before.rfind([' ', '\n', '\t', ATOM]);
        let start = start.map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
        let word = before[start..].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"', '\'']);
        let is_web = ["https://", "http://", "www."].iter().any(|scheme| {
            let begin = word.get(..scheme.len());
            begin.is_some_and(|begin| begin.eq_ignore_ascii_case(scheme))
                && word.len() > scheme.len()
        });
        let Some(url) = is_web.then(|| web_address(word)).flatten() else {
            return false;
        };
        let range = start..start + word.len();
        let plain = |part: &super::line::MarkList| {
            let marks = adf::marks_of(part);
            marks.link.is_none() && !marks.code
        };
        if !line
            .segments(range.clone())
            .iter()
            .all(|(_, marks)| plain(marks))
        {
            return false;
        }
        if let Some(text) = self.text_mut(path) {
            text.line.change_marks(range, |marks| {
                let mut marks = marks.to_vec();
                marks.push(link_mark(&url));
                marks
            });
        }
        true
    }
}
