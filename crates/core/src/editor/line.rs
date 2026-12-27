//! The text of one block, with its marks and the things in between that aren't text.

use std::{ops::Range, sync::Arc};

use serde_json::{Value, json};

use super::comments;
use crate::adf::{self, Inline, Marks};

/// What stands in the text for a mention, date and so on.
pub const ATOM: char = '\u{FFFC}';

/// Marks as Jira wrote them, so those we don't know stay.
pub(super) type MarkList = Arc<Vec<Value>>;

/// A line break is a `\n`, and every other thing that isn't text is one [`ATOM`]. A line break is
/// only in `atoms` too when Jira gave it attributes, to keep those.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Line {
    pub text: String,
    /// Only the parts that have marks, in order.
    pub spans: Vec<Span>,
    pub atoms: Vec<Atom>,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Span {
    pub range: Range<usize>,
    pub marks: Marks,
    raw: MarkList,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Atom {
    pub at: usize,
    pub inline: Inline,
    raw: Arc<Value>,
}

impl Line {
    pub(super) fn plain(text: impl Into<String>) -> Line {
        Line {
            text: text.into(),
            ..Line::default()
        }
    }

    pub(super) fn marked(text: &str, marks: &MarkList) -> Line {
        let mut line = Line::plain(text);
        line.add_span(0..text.len(), marks.clone());
        line
    }

    /// One thing that isn't text, from its JSON.
    pub(super) fn atom(raw: Value) -> Line {
        Line {
            text: ATOM.into(),
            spans: Vec::new(),
            atoms: vec![Atom {
                at: 0,
                inline: adf::inline(&raw),
                raw: Arc::new(raw),
            }],
        }
    }

    pub(super) fn read(content: &[Value]) -> Line {
        let mut line = Line::default();
        for node in content {
            match (adf::kind(node), node["text"].as_str()) {
                ("hardBreak", _) => {
                    if node.as_object().is_some_and(|fields| fields.len() > 1) {
                        line.atoms.push(Atom {
                            at: line.text.len(),
                            inline: Inline::Break,
                            raw: Arc::new(node.clone()),
                        });
                    }
                    line.text.push('\n');
                }
                ("text", Some(text)) if !text.contains(ATOM) => {
                    let marks = node["marks"].as_array().cloned().unwrap_or_default();
                    line.push(Line::marked(text, &Arc::new(marks)));
                }
                _ => line.push(Line::atom(node.clone())),
            }
        }
        line
    }

    pub(super) fn write(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for (range, marks) in self.segments(0..self.text.len()) {
            if let Some(atom) = self.atom_at(range.start) {
                out.push(Value::clone(&atom.raw));
                continue;
            }
            for (i, text) in self.text[range].split('\n').enumerate() {
                if i > 0 {
                    out.push(json!({"type": "hardBreak"}));
                }
                if text.is_empty() {
                    continue;
                }
                out.push(if marks.is_empty() {
                    json!({"type": "text", "text": text})
                } else {
                    json!({"type": "text", "text": text, "marks": *marks})
                });
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The place after an atom.
    fn after(&self, atom: &Atom) -> usize {
        let is_break = self.text[atom.at..].starts_with('\n');
        atom.at + if is_break { 1 } else { ATOM.len_utf8() }
    }

    pub(super) fn atom_at(&self, at: usize) -> Option<&Atom> {
        let i = self.atoms.binary_search_by_key(&at, |atom| atom.at).ok()?;
        Some(&self.atoms[i])
    }

    pub(super) fn raw_atom(&self, at: usize) -> Option<&Value> {
        Some(&*self.atom_at(at)?.raw)
    }

    /// Gives an atom other attributes. The ones that `new` doesn't have stay.
    pub(super) fn change_atom(&mut self, at: usize, new: &Value) {
        let Ok(i) = self.atoms.binary_search_by_key(&at, |atom| atom.at) else {
            return;
        };
        let atom = &mut self.atoms[i];
        if adf::kind(&atom.raw) != adf::kind(new) {
            return;
        }
        let mut raw = Value::clone(&atom.raw);
        for (name, value) in new["attrs"].as_object().into_iter().flatten() {
            raw["attrs"][name] = value.clone();
        }
        // A card has its address, or data with the address in it. Jira doesn't take both.
        if !new["attrs"]["url"].is_null()
            && let Some(attrs) = raw["attrs"].as_object_mut()
        {
            attrs.remove("data");
        }
        atom.inline = adf::inline(&raw);
        atom.raw = Arc::new(raw);
    }

    /// Takes away the ids that a macro has only once in a document. Gives whether there were any.
    pub(super) fn forget_ids(&mut self) -> bool {
        let mut found = false;
        for atom in &mut self.atoms {
            if matches!(atom.inline, Inline::Macro(_)) && !atom.raw["attrs"]["localId"].is_null() {
                let attrs = Arc::make_mut(&mut atom.raw)["attrs"].as_object_mut();
                attrs.map(|attrs| attrs.remove("localId"));
                found = true;
            }
        }
        found
    }

    /// The parts of a range that have the same marks. An atom is a part of its own.
    pub(super) fn segments(&self, within: Range<usize>) -> Vec<(Range<usize>, MarkList)> {
        let none = MarkList::default();
        let mut out = Vec::new();
        let mut add = |range: Range<usize>, marks: &MarkList| {
            let mut start = range.start;
            for atom in &self.atoms {
                if range.contains(&atom.at) {
                    out.push((start..atom.at, marks.clone()));
                    start = self.after(atom);
                    out.push((atom.at..start, none.clone()));
                }
            }
            out.push((start..range.end, marks.clone()));
        };
        let mut at = within.start;
        for span in &self.spans {
            let start = span.range.start.clamp(at, within.end);
            let end = span.range.end.clamp(start, within.end);
            add(at..start, &none);
            add(start..end, &span.raw);
            at = end;
        }
        add(at..within.end, &none);
        out.retain(|(range, _)| !range.is_empty());
        out
    }

    fn add_span(&mut self, range: Range<usize>, raw: MarkList) {
        if range.is_empty() || raw.is_empty() {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.range.end == range.start && last.raw == raw => {
                last.range.end = range.end;
            }
            _ => self.spans.push(Span {
                range,
                marks: adf::marks_of(&raw),
                raw,
            }),
        }
    }

    pub(super) fn slice(&self, range: Range<usize>) -> Line {
        let mut line = Line::plain(&self.text[range.clone()]);
        for span in &self.spans {
            let start = span.range.start.clamp(range.start, range.end);
            let end = span.range.end.clamp(range.start, range.end);
            line.add_span(start - range.start..end - range.start, span.raw.clone());
        }
        let atoms = self.atoms.iter().filter(|atom| range.contains(&atom.at));
        line.atoms = atoms
            .map(|atom| Atom {
                at: atom.at - range.start,
                ..atom.clone()
            })
            .collect();
        line
    }

    pub(super) fn push(&mut self, other: Line) {
        let base = self.text.len();
        self.text.push_str(&other.text);
        for span in other.spans {
            self.add_span(span.range.start + base..span.range.end + base, span.raw);
        }
        self.atoms.extend(other.atoms.into_iter().map(|atom| Atom {
            at: atom.at + base,
            ..atom
        }));
    }

    pub(super) fn splice(&mut self, range: Range<usize>, with: Line) {
        let after = self.slice(range.end..self.text.len());
        let mut line = self.slice(0..range.start);
        line.push(with);
        line.push(after);
        *self = line;
    }

    /// Changes the marks of the text in a range. Atoms have none.
    pub(super) fn change_marks(
        &mut self,
        range: Range<usize>,
        change: impl Fn(&[Value]) -> Vec<Value>,
    ) {
        let mut line = self.slice(0..range.start);
        for (part, marks) in self.segments(range.clone()) {
            let mut part = self.slice(part);
            if part.atoms.is_empty() {
                part = Line::marked(&part.text, &Arc::new(change(&marks)));
            }
            line.push(part);
        }
        line.push(self.slice(range.end..self.text.len()));
        *self = line;
    }

    /// Without the marks of some comments, or `None` when it has none of those.
    pub(super) fn without_comments(&self, gone: &dyn Fn(&str) -> bool) -> Option<Line> {
        let is_gone = |mark: &Value| comments::is_gone(mark, gone);
        let mut found = self.spans.iter().any(|span| span.raw.iter().any(is_gone));
        let mut line = self.clone();
        line.change_marks(0..self.text.len(), |marks| {
            marks.iter().filter(|it| !is_gone(it)).cloned().collect()
        });
        for atom in &mut line.atoms {
            let mut raw = Value::clone(&atom.raw);
            if comments::clean(&mut raw, gone) {
                found = true;
                atom.inline = adf::inline(&raw);
                atom.raw = Arc::new(raw);
            }
        }
        found.then_some(line)
    }

    /// The marks of the letter that starts here.
    pub(super) fn marks_of_letter(&self, at: usize) -> MarkList {
        let span = self.spans.iter().find(|span| span.range.contains(&at));
        span.map(|span| span.raw.clone()).unwrap_or_default()
    }

    /// The marks that new text gets at a place: those of the letter before it.
    /// A link and a comment on the text only go on in the middle of them.
    pub(super) fn marks_at(&self, at: usize) -> MarkList {
        let after = self.marks_of_letter(at);
        let marks = match self.text[..at].chars().next_back() {
            Some(before) => self.marks_of_letter(at - before.len_utf8()),
            None => after.clone(),
        };
        let ends = |mark: &Value| {
            matches!(adf::kind(mark), "link" | "annotation") && (at == 0 || !after.contains(mark))
        };
        if !marks.iter().any(ends) {
            return marks;
        }
        Arc::new(marks.iter().filter(|mark| !ends(mark)).cloned().collect())
    }

    /// As text without formatting, such as for code. `None` when something would get lost.
    pub(super) fn to_code(&self) -> Option<Line> {
        let lost = |atom: &Atom| {
            matches!(
                atom.inline,
                Inline::Unknown { .. } | Inline::Macro(_) | Inline::Media(_)
            )
        };
        (!self.atoms.iter().any(lost)).then(|| Line::plain(self.words()))
    }

    /// What it says, with atoms as words.
    pub(super) fn words(&self) -> String {
        let mut out = String::new();
        let mut from = 0;
        for atom in &self.atoms {
            out.push_str(&self.text[from..atom.at]);
            from = self.after(atom);
            match &atom.inline {
                Inline::Text { text, .. }
                | Inline::Emoji(text)
                | Inline::Status { text, .. }
                | Inline::Placeholder(text) => out.push_str(text),
                Inline::Mention { name, .. } => out.push_str(name),
                Inline::Date(date) => out.push_str(&date.to_string()),
                Inline::Link { url } => out.push_str(url),
                Inline::Media(media) => out.push_str(media.name.as_deref().unwrap_or_default()),
                Inline::Break => out.push('\n'),
                Inline::Macro(_) | Inline::Unknown { .. } => {}
            }
        }
        out.push_str(&self.text[from..]);
        out
    }
}
