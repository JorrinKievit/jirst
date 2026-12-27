//! Links: as words, as the title of what they go to, and as a card. And places to link to.

use serde_json::json;

use super::{
    Editor, Refused, Selection, Spot,
    act::linked,
    line::{ATOM, Line, MarkList},
    media::link_address,
    tree::{Node, Path, TextKind},
};
use crate::adf;

/// How a link shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkAs {
    /// Words that someone chose.
    Words,
    /// The title of what it goes to, between the words.
    Title,
    /// A block with the title and more.
    Card,
    /// A block with what it goes to in it.
    Embed,
}

/// Gives the address of a page by its title, for `[Title]`.
pub type PageAddress = std::sync::Arc<dyn Fn(&str) -> String + Send + Sync>;

impl Editor {
    /// `[Title]` becomes a link from now on, also to a page that doesn't exist.
    pub fn link_pages(&mut self, address: PageAddress) {
        self.page_address = Some(address);
    }

    /// The link that is a block of its own: its address, and how it shows.
    pub fn card_at(&self, key: u64) -> Option<(String, LinkAs)> {
        let Node::Whole(whole) = self.node(&self.path(key)?)? else {
            return None;
        };
        let how = match &*whole.name {
            "blockCard" if whole.raw["attrs"]["datasource"].is_null() => LinkAs::Card,
            "embedCard" => LinkAs::Embed,
            _ => return None,
        };
        let url = whole.raw["attrs"]["url"].as_str()?;
        Some((url.into(), how))
    }

    /// Whether a link can show like this where the selection is.
    pub fn can_link_as(&self, how: LinkAs) -> bool {
        match how {
            LinkAs::Words | LinkAs::Title => true,
            LinkAs::Card => self.can_put("blockCard"),
            LinkAs::Embed => self.can_put("embedCard"),
        }
    }

    /// Puts a link in the place of `over`, which can be a link that is there, words, or only the
    /// caret. `words` are what it says when it shows as those, and without them the ones that are
    /// there stay. The caret comes after it.
    pub fn put_link(
        &mut self,
        over: Selection,
        url: &str,
        how: LinkAs,
        words: &str,
    ) -> Result<(), Refused> {
        let url = link_address(url).ok_or(Refused::NotAllowed)?;
        self.once(|it| {
            it.selection = Selection {
                anchor: it.fix(over.anchor),
                head: it.fix(over.head),
            };
            let [from, to] = it.ends().ok_or(Refused::Nothing)?;
            if it.text_at(&from.0).is_some_and(|it| it.is_code()) {
                return Err(Refused::NotAllowed);
            }
            if from.0 != to.0 {
                // Over several blocks they stay as they are, with a link.
                return match how {
                    LinkAs::Words => {
                        it.link_selection(&url);
                        it.put_caret_at(&to.0, true);
                        Ok(())
                    }
                    _ => Err(Refused::NotAllowed),
                };
            }
            let is_block = from.1 != to.1 && it.text_at(&from.0).is_none();
            if is_block && it.card_at(over.head.text).is_none() {
                // It would take the place of a picture or something else.
                return Err(Refused::NotAllowed);
            }
            let was = it.text_at(&from.0).map(|it| it.line.slice(from.1..to.1));
            let name = match how {
                LinkAs::Card => Some("blockCard"),
                LinkAs::Embed => Some("embedCard"),
                _ => None,
            };
            if let Some(name) = name {
                if !it.can_put(name) {
                    return Err(Refused::NotAllowed);
                }
                it.delete_selection();
                let mut attrs = json!({"url": url});
                if how == LinkAs::Embed {
                    attrs["layout"] = "center".into();
                }
                it.put_block(Node::whole(json!({"type": name, "attrs": attrs})));
                return Ok(());
            }
            if how == LinkAs::Title {
                if !adf::is_safe_link(&url) || url.starts_with('#') {
                    return Err(Refused::NotAllowed);
                }
                it.put_line(Line::atom(
                    json!({"type": "inlineCard", "attrs": {"url": url}}),
                ));
                return Ok(());
            }
            // Without words, those that are there.
            let keeps = words.trim().is_empty();
            let words = if keeps { &url } else { words.trim() };
            let is_same = |line: &&Line| {
                // Then bold words and comments in it stay.
                let is_it = line.atoms.is_empty() && line.text.trim() == words;
                (is_it && !line.text.is_empty()) || keeps && line.text.contains(|it| it != ATOM)
            };
            let mut line = match was.as_ref().filter(is_same) {
                Some(was) => was.clone(),
                None => Line::plain(super::act::clean(words).replace('\n', " ")),
            };
            line.change_marks(0..line.text.len(), |marks| linked(marks, Some(&url)));
            it.put_line(line);
            Ok(())
        })
    }

    /// `[Title]` that ends here, once it is clear that no `(address)` comes behind it.
    pub(super) fn convert_page(&mut self, path: &Path, end: usize) -> bool {
        let Some(address) = self.page_address.clone() else {
            return false;
        };
        let Some(text) = self.text_at(path).filter(|it| !it.is_code()) else {
            return false;
        };
        let line = &text.line;
        let Some(before) = line.text[..end].strip_suffix(']') else {
            return false;
        };
        let start = before.rfind('\n').map_or(0, |at| at + 1);
        let Some(open) = before[start..].rfind('[').map(|at| start + at) else {
            return false;
        };
        let title = &before[open + 1..];
        // `[x]` is a task, `[1]` a note, and `[]` nothing.
        let is_title = title.trim() == title
            && title.chars().count() > 1
            && title.chars().count() <= 255
            && title.chars().any(char::is_alphabetic)
            && !title.contains([ATOM, ']']);
        let is_plain = |marks: &MarkList| {
            let marks = adf::marks_of(marks);
            !marks.code && marks.link.is_none()
        };
        let marked = line.segments(open..end);
        if !is_title || !marked.iter().all(|(_, marks)| is_plain(marks)) {
            return false;
        }
        let Some(url) = super::act::web_address(&address(title)) else {
            return false;
        };
        let (key, mut new) = (text.key, line.slice(open + 1..end - 1));
        new.change_marks(0..new.text.len(), |marks| linked(marks, Some(&url)));
        let head = self.selection.head;
        if let Some(text) = self.text_mut(path) {
            text.line.splice(open..end, new);
        }
        // The two brackets are gone.
        let at = |at: usize| if at >= end { at - 2 } else { at };
        if head.text == key {
            self.put_caret(key, at(head.at));
        }
        true
    }

    /// What is selected, when that is only words in one line.
    pub fn words_in(&self, over: Selection) -> Option<String> {
        let (from, to) = (
            over.anchor.at.min(over.head.at),
            over.anchor.at.max(over.head.at),
        );
        let line = &self.text_with(over.anchor.text)?.line;
        let words = line
            .text
            .get(from..to)
            .filter(|_| over.anchor.text == over.head.text)?;
        (!words.is_empty() && !words.contains([ATOM, '\n'])).then(|| words.into())
    }

    /// Whether this is everything in a paragraph.
    pub fn is_alone(&self, over: Selection) -> bool {
        let text = self.text_with(over.anchor.text);
        text.is_some_and(|it| {
            it.kind == TextKind::Paragraph
                && over.anchor.text == over.head.text
                && over.anchor.at.abs_diff(over.head.at) == it.line.text.trim_end().len()
        })
    }

    /// The address that was just pasted before the caret, as one link.
    pub fn pasted_link(&self, url: &str) -> Option<Selection> {
        let head = self.selection.head;
        let text = self.text_with(head.text)?;
        if text.is_code() || matches!(text.kind, TextKind::Code { .. }) {
            return None;
        }
        let from = head.at.checked_sub(url.len())?;
        (text.line.text.get(from..head.at)? == url).then_some(())?;
        let marks = adf::marks_of(&text.line.marks_of_letter(from));
        marks.link.is_some().then_some(Selection {
            anchor: Spot { at: from, ..head },
            head,
        })
    }
}
