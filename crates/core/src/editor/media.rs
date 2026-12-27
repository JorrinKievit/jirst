//! Pictures and files: where they stand, how large they are and what belongs to them.

use serde_json::{Value, json};

use super::{
    By, Editor, Refused, Selection, Spot,
    act::{link_mark, picture, web_address},
    line::{ATOM, Line},
    tree::{Node, TextKind},
};
use crate::adf::{self, Align, Border, Media};

/// A file that comes in a text. `id` is what the text calls it.
#[derive(Clone, PartialEq, Debug)]
pub struct NewMedia {
    pub id: String,
    /// The page that has it, for one that Confluence has.
    pub collection: String,
    pub name: String,
    /// Only of a picture.
    pub size: Option<(u32, u32)>,
}

/// How a picture or file stands in the text.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stands {
    /// A picture in a block of its own.
    Picture,
    /// A block with one or more files.
    Tile(usize),
    /// Between the words.
    InLine,
}

/// The picture or file at a place, for a menu.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct MediaAt {
    pub stands: Stands,
    /// The first one of a tile.
    pub media: Media,
    /// What is written below it, as in the document.
    pub caption: Vec<Value>,
}

pub enum OnMedia {
    /// Where a picture stands, with the text next to it or not.
    Align(Align),
    /// In pixels. The height follows.
    Width(f32),
    Border(Option<Border>),
    /// What a screen reader says of it.
    Alt(String),
    Link(Option<String>),
    /// The content of a line.
    Caption(Vec<Value>),
    /// Another file in its place.
    File(NewMedia),
    /// Between the words. `true` for a picture.
    InLine(bool),
    /// In a block of its own. `true` for a picture.
    Block(bool),
    /// Files in one block each get their own.
    Apart,
}

fn is_media(node: &Value) -> bool {
    adf::kind(node) == "media"
}

/// The attributes of a file in a block of its own.
fn block_attrs(file: &NewMedia) -> Value {
    let mut attrs = json!({"type": "file", "id": file.id, "collection": file.collection});
    if !file.name.is_empty() {
        attrs["alt"] = json!(file.name);
    }
    if let Some((width, height)) = file.size {
        attrs["width"] = json!(width);
        attrs["height"] = json!(height);
    }
    attrs
}

fn block(file: &NewMedia) -> Node {
    match file.size {
        Some(_) => picture(block_attrs(file)),
        None => tile(json!({"type": "media", "attrs": block_attrs(file)})),
    }
}

fn tile(media: Value) -> Node {
    Node::whole(json!({"type": "mediaGroup", "content": [media]}))
}

fn set_mark(node: &mut Value, name: &str, attrs: Option<Value>) {
    let mut marks = node["marks"].as_array().cloned().unwrap_or_default();
    marks.retain(|mark| adf::kind(mark) != name);
    marks.extend(attrs.map(|attrs| json!({"type": name, "attrs": attrs})));
    match (marks.is_empty(), node.as_object_mut()) {
        (true, Some(node)) => _ = node.remove("marks"),
        _ => node["marks"] = marks.into(),
    }
}

/// Another way to stand, with the same file, words and marks.
fn stands_as(media: &Value, name: &str, is_picture: bool) -> Value {
    let mut media = media.clone();
    media["type"] = name.into();
    media["attrs"]["type"] = match (name, is_picture) {
        ("mediaInline", true) => "image".into(),
        _ => "file".into(),
    };
    media
}

fn change_one(media: &mut Value, change: &OnMedia) -> Result<(), Refused> {
    match change {
        OnMedia::Border(border) => {
            let attrs = border.as_ref();
            let attrs = attrs.map(|it| json!({"size": it.size, "color": it.colour}));
            set_mark(media, "border", attrs);
        }
        OnMedia::Alt(words) => match words.trim() {
            "" => _ = media["attrs"].as_object_mut().map(|it| it.remove("alt")),
            words => media["attrs"]["alt"] = words.into(),
        },
        OnMedia::Link(url) => {
            let link = match url {
                Some(url) => Some(link_mark(&link_address(url).ok_or(Refused::NotAllowed)?)),
                None => None,
            };
            set_mark(media, "link", link.map(|it| it["attrs"].clone()));
        }
        OnMedia::File(file) => {
            let mut attrs = block_attrs(file);
            attrs["type"] = match media["attrs"]["type"].as_str() {
                Some("image") => "image".into(),
                _ => "file".into(),
            };
            // What someone wrote about the old one isn't true for the new one.
            media["attrs"] = attrs;
        }
        _ => return Err(Refused::NotAllowed),
    }
    Ok(())
}

/// The address of a link, which can also be a place on the page itself.
pub(super) fn link_address(url: &str) -> Option<String> {
    match url.strip_prefix('#') {
        // With a space in it, Confluence would keep only the `#`.
        Some(name) if !name.trim().is_empty() => Some(url.trim().replace(' ', "%20")),
        _ => web_address(url),
    }
}

impl Editor {
    /// Puts files in the text, as one step. Someone who went on typing elsewhere stays there.
    pub fn insert_media(&mut self, at: Spot, files: &[NewMedia]) -> Result<(), Refused> {
        self.once(|it| {
            let was = it.selection;
            let is_there = it.path(at.text).is_some();
            // Its block is gone: then where the caret is.
            let at = if is_there { at } else { it.selection.head };
            let went_on = was.head != at && is_there;
            it.put_caret(at.text, it.fix(at).at);
            if went_on {
                // Below the block, so that no word is cut in two.
                let path = it.path(at.text).ok_or(Refused::Nothing)?;
                it.put_caret_at(&path, true);
            }
            for file in files {
                let node = block(file);
                if !it.can_put(node.name()) {
                    return Err(Refused::NotAllowed);
                }
                it.put_block(node);
            }
            if went_on && it.path(was.head.text).is_some() && it.path(was.anchor.text).is_some() {
                it.selection = was;
            }
            Ok(())
        })
    }

    /// Puts a file between the words, over the selection.
    pub fn insert_media_in_line(&mut self, file: &NewMedia) -> Result<(), Refused> {
        self.once(|it| {
            let media = json!({"type": "media", "attrs": block_attrs(file)});
            let media = stands_as(&media, "mediaInline", file.size.is_some());
            it.put_line(Line::atom(media));
            Ok(())
        })
    }

    /// The picture or file at a place: its block, or its place in a text.
    pub fn media_at(&self, at: Spot) -> Option<MediaAt> {
        let read = |node: &Value| match adf::inline(node) {
            adf::Inline::Media(media) => Some(media),
            _ => None,
        };
        match self.node(&self.path(at.text)?)? {
            Node::Text(text) => {
                let raw = text.line.raw_atom(at.at)?;
                (adf::kind(raw) == "mediaInline").then_some(())?;
                Some(MediaAt {
                    stands: Stands::InLine,
                    media: read(raw)?,
                    caption: Vec::new(),
                })
            }
            Node::Whole(whole) => {
                let content = adf::content(&whole.raw);
                let count = content.iter().filter(|it| is_media(it)).count();
                let stands = match &*whole.name {
                    "mediaSingle" => Stands::Picture,
                    "mediaGroup" => Stands::Tile(count),
                    _ => return None,
                };
                let mut media = read(content.iter().find(|it| is_media(it))?)?;
                media.look = adf::look_of(&whole.raw["attrs"], &whole.raw["marks"]);
                let caption = content.iter().find(|it| adf::kind(it) == "caption");
                Some(MediaAt {
                    stands,
                    media,
                    caption: caption.map_or(Vec::new(), |it| adf::content(it).to_vec()),
                })
            }
            Node::Holder(_) => None,
        }
    }

    /// Changes the picture or file at a place, and gives where it is then.
    pub fn change_media(&mut self, at: Spot, change: OnMedia) -> Result<Spot, Refused> {
        self.change_media_at_once(at, vec![change])
    }

    /// The same for several changes, as one step.
    pub fn change_media_at_once(
        &mut self,
        mut at: Spot,
        changes: Vec<OnMedia>,
    ) -> Result<Spot, Refused> {
        self.once(|it| {
            for change in changes {
                at = it.on_media(at, change)?;
            }
            Ok(at)
        })
    }

    fn on_media(&mut self, at: Spot, change: OnMedia) -> Result<Spot, Refused> {
        let it = self;
        {
            let now = it.media_at(at).ok_or(Refused::Nothing)?;
            let path = it.path(at.text).ok_or(Refused::Nothing)?;
            match (now.stands, change) {
                (Stands::InLine, OnMedia::Block(is_picture)) => it.out_of_line(at, is_picture),
                (Stands::InLine, change) => {
                    let text = it.text_mut(&path).ok_or(Refused::Nothing)?;
                    let mut raw = text.line.raw_atom(at.at).ok_or(Refused::Nothing)?.clone();
                    change_one(&mut raw, &change)?;
                    let after = at.at + ATOM.len_utf8();
                    text.line.splice(at.at..after, Line::atom(raw));
                    Ok(at)
                }
                (_, OnMedia::InLine(is_picture)) => {
                    it.put_in_line(at.text, is_picture, now.caption)
                }
                (Stands::Tile(count), OnMedia::Apart) if count > 1 => it.apart(at.text),
                (Stands::Tile(1), OnMedia::Block(true)) => {
                    let (last, parent) = path.split_last().ok_or(Refused::Nothing)?;
                    let place = it.place(parent).ok_or(Refused::NotAllowed)?;
                    if !place.takes("mediaSingle") {
                        return Err(Refused::NotAllowed);
                    }
                    let Some(Node::Whole(whole)) = it.node(&path) else {
                        return Err(Refused::Nothing);
                    };
                    let media = adf::content(&whole.raw)[0].clone();
                    let node = Node::whole(json!({"type": "mediaSingle",
                        "attrs": {"layout": "center"}, "content": [media]}));
                    let key = node.key();
                    it.children_mut(parent).ok_or(Refused::Nothing)?[*last] = node;
                    it.select_block(key);
                    Ok(Spot { text: key, at: 0 })
                }
                (Stands::Picture, OnMedia::Align(align)) => {
                    let layout = match align {
                        Align::Start => "align-start",
                        Align::Center => "center",
                        Align::End => "align-end",
                        Align::WrapStart => "wrap-left",
                        Align::WrapEnd => "wrap-right",
                    };
                    it.change_whole(&path, |raw| raw["attrs"]["layout"] = layout.into());
                    Ok(at)
                }
                (Stands::Picture, OnMedia::Width(width)) => {
                    if !(width >= 1. && width.is_finite()) {
                        return Err(Refused::NotAllowed);
                    }
                    it.change_whole(&path, |raw| {
                        // Confluence cuts off what comes after the point.
                        raw["attrs"]["width"] = json!(width.round() as u32);
                        raw["attrs"]["widthType"] = "pixel".into();
                        if ["wide", "full-width"]
                            .iter()
                            .any(|it| raw["attrs"]["layout"] == *it)
                        {
                            raw["attrs"]["layout"] = "center".into();
                        }
                    });
                    Ok(at)
                }
                (Stands::Picture, OnMedia::Caption(words)) => {
                    it.change_whole(&path, |raw| {
                        let Some(content) = raw["content"].as_array_mut() else {
                            return;
                        };
                        content.retain(|it| adf::kind(it) != "caption");
                        if !words.is_empty() {
                            content.push(json!({"type": "caption", "content": words}));
                        }
                    });
                    Ok(at)
                }
                (Stands::Tile(count), _) if count > 1 => Err(Refused::NotAllowed),
                (_, change) => {
                    let mut done = Err(Refused::Nothing);
                    it.change_whole(&path, |raw| {
                        let content = raw["content"].as_array_mut();
                        let mut all = content.into_iter().flatten();
                        if let Some(media) = all.find(|it| is_media(it)) {
                            done = change_one(media, &change);
                        }
                    });
                    done.map(|()| at)
                }
            }
        }
    }

    fn select_block(&mut self, key: u64) {
        self.selection = Selection {
            anchor: Spot { text: key, at: 0 },
            head: Spot { text: key, at: 1 },
        };
    }

    /// A block with files as a line with the same files, and what was written below them.
    fn put_in_line(
        &mut self,
        key: u64,
        is_picture: bool,
        caption: Vec<Value>,
    ) -> Result<Spot, Refused> {
        let path = self.path(key).ok_or(Refused::Nothing)?;
        let Some(Node::Whole(whole)) = self.node(&path) else {
            return Err(Refused::Nothing);
        };
        let files = adf::content(&whole.raw).iter().filter(|it| is_media(it));
        if files.clone().any(|it| it["attrs"]["type"] == "external") {
            return Err(Refused::NotAllowed);
        }
        let mut line = Line::default();
        for file in files {
            if !line.is_empty() {
                line.push(Line::plain(" "));
            }
            line.push(Line::atom(stands_as(file, "mediaInline", is_picture)));
        }
        line.push(Line::plain(" "));
        line.push(Line::read(&caption));
        let node = Node::text(TextKind::Paragraph, line);
        let text = node.key();
        let (last, parent) = path.split_last().ok_or(Refused::Nothing)?;
        self.children_mut(parent).ok_or(Refused::Nothing)?[*last] = node;
        let place = |at| Spot { text, at };
        self.selection = Selection {
            anchor: place(0),
            head: place(ATOM.len_utf8()),
        };
        Ok(place(0))
    }

    /// The text around it is cut there, as for any other block.
    fn out_of_line(&mut self, at: Spot, is_picture: bool) -> Result<Spot, Refused> {
        let path = self.path(at.text).ok_or(Refused::Nothing)?;
        let text = self.text_at(&path).ok_or(Refused::Nothing)?;
        let raw = text.line.raw_atom(at.at).ok_or(Refused::Nothing)?;
        let mut media = stands_as(raw, "media", is_picture);
        if !is_picture {
            // A tile has neither.
            set_mark(&mut media, "border", None);
        }
        let node = match is_picture {
            true => Node::whole(json!({"type": "mediaSingle", "attrs": {"layout": "center"},
                "content": [media]})),
            false => tile(media),
        };
        if !self.can_put(node.name()) {
            return Err(Refused::NotAllowed);
        }
        let after = Spot {
            at: self.step(at, By::Letter, true).at,
            ..at
        };
        self.selection = Selection {
            anchor: at,
            head: after,
        };
        self.delete_selection();
        let key = node.key();
        self.put_block(node);
        self.select_block(key);
        Ok(Spot { text: key, at: 0 })
    }

    fn apart(&mut self, key: u64) -> Result<Spot, Refused> {
        let path = self.path(key).ok_or(Refused::Nothing)?;
        let Some(Node::Whole(whole)) = self.node(&path) else {
            return Err(Refused::Nothing);
        };
        let all: Vec<_> = adf::content(&whole.raw).iter().cloned().map(tile).collect();
        let first = all.first().ok_or(Refused::Nothing)?.key();
        let (last, parent) = path.split_last().ok_or(Refused::Nothing)?;
        let children = self.children_mut(parent).ok_or(Refused::Nothing)?;
        children.splice(*last..=*last, all);
        self.select_block(first);
        Ok(Spot { text: first, at: 0 })
    }
}
