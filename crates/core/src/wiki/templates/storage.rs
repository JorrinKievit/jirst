//! Finds in the storage format what belongs to the template and not to the page. The rest is never written again, so
//! it can't change.

use std::ops::Range;

use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};

use super::{Kind, Variable};

/// The storage format is broken, so nothing can be made of it.
#[derive(Debug, thiserror::Error)]
#[error("this template can't be read")]
pub struct Unreadable;

impl From<quick_xml::Error> for Unreadable {
    fn from(_: quick_xml::Error) -> Self {
        Unreadable
    }
}

pub struct Parts {
    pub declared: Vec<Variable>,
    pub pieces: Vec<Piece>,
}

/// A piece of the text that something else comes in place of.
pub struct Piece {
    pub at: Range<usize>,
    /// Inside a setting of a macro or an instruction, where only plain text can be.
    pub plain: bool,
    pub what: What,
}

pub enum What {
    /// Nothing comes in its place: the declarations, or a comment, which Confluence would show as a broken block.
    Nothing,
    /// `raw` means that Confluence puts storage format here. A variable that someone made never has it.
    Variable {
        name: String,
        raw: bool,
    },
    Words {
        key: String,
        raw: bool,
    },
    /// An emoji that is written as `\uD83D\uDCCB`. This is what goes there.
    Emoji(String),
}

pub fn parts(storage: &str) -> Result<Parts, Unreadable> {
    let mut parts = Parts {
        declared: Vec::new(),
        pieces: Vec::new(),
    };
    let mut reader = Reader::from_str(storage);
    let mut around: Vec<Vec<u8>> = Vec::new();
    loop {
        let start = position(&reader);
        let event = reader.read_event()?;
        let (tag, open) = match &event {
            Event::Start(tag) => (tag, true),
            Event::Empty(tag) => (tag, false),
            Event::End(_) => {
                around.pop();
                continue;
            }
            Event::Comment(_) => {
                parts.pieces.push(Piece {
                    at: start..position(&reader),
                    plain: false,
                    what: What::Nothing,
                });
                continue;
            }
            Event::Eof if around.is_empty() => return Ok(parts),
            Event::Eof => return Err(Unreadable),
            _ => continue,
        };
        let raw = || attribute(tag, b"at:rawxhtml").as_deref() == Some("true");
        let what = match tag.name().as_ref() {
            b"at:declarations" => What::Nothing,
            b"at:var" => What::Variable {
                name: attribute(tag, b"at:name").ok_or(Unreadable)?,
                raw: raw(),
            },
            b"at:i18n" => What::Words {
                key: attribute(tag, b"at:key").ok_or(Unreadable)?,
                raw: raw(),
            },
            name => {
                if name == b"ac:emoticon" {
                    emoji(storage, start..position(&reader), &mut parts.pieces);
                }
                if open {
                    around.push(name.to_vec());
                }
                continue;
            }
        };
        if open && matches!(what, What::Nothing) {
            declarations(&mut reader, &mut parts.declared)?;
        } else if open {
            reader.read_to_end(tag.name())?;
        }
        parts.pieces.push(Piece {
            at: start..position(&reader),
            plain: around.last().is_some_and(|name| {
                matches!(
                    name.as_slice(),
                    b"ac:parameter" | b"ac:adf-parameter" | b"ac:placeholder"
                )
            }),
            what,
        });
    }
}

/// Whether words of Confluence can go in as storage format.
pub fn is_whole(words: &str) -> bool {
    parts(words).is_ok()
}

fn position(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX)
}

/// Reads up to and including the end of the declarations.
fn declarations(
    reader: &mut Reader<&[u8]>,
    declared: &mut Vec<Variable>,
) -> Result<(), Unreadable> {
    loop {
        match reader.read_event()? {
            Event::Start(tag) | Event::Empty(tag) => {
                let kind = match tag.name().as_ref() {
                    b"at:option" => {
                        if let Some(Variable {
                            kind: Kind::Choice(options),
                            ..
                        }) = declared.last_mut()
                        {
                            options.extend(attribute(&tag, b"at:value"));
                        }
                        continue;
                    }
                    b"at:list" => Kind::Choice(Vec::new()),
                    b"at:textarea" => Kind::Lines,
                    _ => Kind::Line,
                };
                // Also one without a name, so that its options don't go to the one before it.
                let name = attribute(&tag, b"at:name").unwrap_or_default();
                declared.push(Variable { name, kind });
            }
            Event::End(tag) if tag.name().as_ref() == b"at:declarations" => return Ok(()),
            Event::Eof => return Err(Unreadable),
            _ => {}
        }
    }
}

fn attribute(tag: &BytesStart, name: &[u8]) -> Option<String> {
    let found = tag
        .attributes()
        .flatten()
        .find(|one| one.key.as_ref() == name)?;
    Some(unescaped(&String::from_utf8_lossy(&found.value)))
}

/// Confluence writes accents, dashes and Greek letters as entities of HTML, such as `&eacute;`. What isn't one stays
/// as it is written. Not with the feature `escape-html` of `quick-xml`: many characters in its table are wrong.
fn unescaped(written: &str) -> String {
    let mut text = String::new();
    let mut rest = written;
    while let Some(at) = rest.find('&') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest.find(';').and_then(|end| {
            let named = markdown::decode_named(&rest[1..end], true);
            let read = named.or_else(|| {
                Some(
                    quick_xml::escape::unescape(&rest[..=end])
                        .ok()?
                        .into_owned(),
                )
            });
            Some((read?, end + 1))
        });
        let (read, length) = entity.unwrap_or(("&".into(), 1));
        text.push_str(&read);
        rest = &rest[length..];
    }
    text + rest
}

/// Some templates of Confluence have their emoji written as in a program, and it would show them like that.
fn emoji(storage: &str, tag: Range<usize>, pieces: &mut Vec<Piece>) {
    // With spaces around the `=` in some, and either kind of quote.
    let Some(name) = storage[tag.clone()].find("ac:emoji-fallback") else {
        return;
    };
    let name = tag.start + name;
    let Some(quote) = storage[name..tag.end].find(['"', '\'']) else {
        return;
    };
    let start = name + quote + 1;
    let Some(length) = storage[start..tag.end].find(&storage[start - 1..start]) else {
        return;
    };
    let written = &storage[start..start + length];
    if !written.contains("\\u") {
        return;
    }
    if let Some(text) = decoded(&unescaped(written)) {
        pieces.push(Piece {
            at: start..start + length,
            plain: true,
            what: What::Emoji(text),
        });
    }
}

/// The same text with each `\uD83D` as what it stands for. Some have other characters in between.
fn decoded(written: &str) -> Option<String> {
    let mut units: Vec<u16> = Vec::new();
    let mut rest = written;
    while let Some(next) = rest.chars().next() {
        if let Some(code) = rest.strip_prefix("\\u").and_then(|after| after.get(..4)) {
            units.push(u16::from_str_radix(code, 16).ok()?);
            rest = &rest[6..];
        } else {
            units.extend(next.encode_utf16(&mut [0; 2]).iter());
            rest = &rest[next.len_utf8()..];
        }
    }
    String::from_utf16(&units).ok()
}

/// The text of words with markup, for a place where markup can't be, or when it is broken. In Dutch, Confluence has
/// some where the end of a tag is missing.
pub fn without_tags(words: &str) -> String {
    let mut text = String::new();
    let mut rest = words;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let is_tag = rest[1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic());
        match rest.find('>').filter(|_| is_tag) {
            Some(end) => rest = &rest[end + 1..],
            None => {
                text.push('<');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    unescaped(&text)
}
