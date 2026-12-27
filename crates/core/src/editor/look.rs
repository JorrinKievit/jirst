//! Where a block stands, how wide it is, and how large its letters are.

use serde_json::{Value, json};

use super::{
    Editor, Refused,
    history::equal_ends,
    tree::{Holder, Node, Path, Place, TextNode, short},
};
use crate::adf::{Align, Width};

/// As far as Confluence goes.
const MOST_INDENT: u8 = 6;

impl Editor {
    /// Aligns the selected paragraphs and headings.
    pub fn set_align(&mut self, align: Align) -> Result<(), Refused> {
        let name = match align {
            Align::Start => None,
            Align::Center => Some("center"),
            Align::End => Some("end"),
            Align::WrapStart | Align::WrapEnd => return Err(Refused::NotAllowed),
        };
        self.once(|it| {
            it.change_looks("alignment", |text| {
                text.set_mark("alignment", name.map(|name| json!({"align": name})));
                // Confluence refuses a page with both on one text.
                if name.is_some() {
                    text.set_mark("indentation", None);
                }
            })
        })
    }

    /// Small letters for the selected paragraphs, or normal ones again.
    pub fn set_small(&mut self, small: bool) -> Result<(), Refused> {
        self.once(|it| {
            it.change_looks("fontSize", |text| {
                text.set_mark("fontSize", small.then(|| json!({"fontSize": "small"})));
            })
        })
    }

    /// Moves the selected items of lists a level deeper, code two spaces, and other text a step
    /// from the edge. Or all of it back.
    pub fn indent(&mut self, more: bool) -> Result<(), Refused> {
        self.once(|it| {
            let before = it.nodes.clone();
            let mut loose = it.with_look("indentation");
            loose.retain(|path| it.lists_around(path) == 0);
            for path in loose {
                let now = it.text_at(&path).map_or(0, |text| text.look().indent);
                let level = match more {
                    true => now.saturating_add(1).min(MOST_INDENT.max(now)),
                    false => now.saturating_sub(1),
                };
                if level != now
                    && let Some(text) = it.text_mut(&path)
                {
                    let mark = (level > 0).then(|| json!({"level": level}));
                    text.set_mark("indentation", mark);
                    if level > 0 {
                        text.set_mark("alignment", None);
                    }
                }
            }
            match more {
                true => it.indent_items(),
                false => it.outdent(),
            }
            let (start, _) = equal_ends(&before, &it.nodes);
            match start == before.len() && start == it.nodes.len() {
                true => Err(Refused::NotAllowed),
                false => Ok(()),
            }
        })
    }

    /// How wide a block may be, and its own width when it has one: in pixels, and for an embedded
    /// page in percent.
    pub fn set_width(&mut self, key: u64, to: Width, size: Option<f32>) -> Result<(), Refused> {
        if size.is_some_and(|size| !(size > 0. && size.is_finite())) {
            return Err(Refused::NotAllowed);
        }
        let size = size.map_or(Value::Null, short);
        let mode = match to {
            Width::Text => None,
            Width::Wide => Some("wide"),
            Width::Full => Some("full-width"),
        };
        // An alignment is a layout too, and stays when the block isn't wide.
        let layout = |now: &Value, normal: &str| match (mode, now.as_str()) {
            (Some(mode), _) => json!(mode),
            (None, Some(now)) if !["wide", "full-width"].contains(&now) => json!(now),
            _ => json!(normal),
        };
        let breakout = || {
            mode.map(|mode| {
                let mut attrs = json!({"mode": mode});
                if !size.is_null() {
                    attrs["width"] = size.clone();
                }
                attrs
            })
        };
        self.once(|it| {
            let path = it.path(key).ok_or(Refused::Nothing)?;
            let is_outside = it.place(&path[..path.len() - 1]) == Some(Place::Document);
            match it.node(&path).ok_or(Refused::Nothing)? {
                Node::Text(text) if text.is_code() && is_outside => {
                    if let Some(text) = it.text_mut(&path) {
                        text.set_mark("breakout", breakout());
                    }
                }
                Node::Holder(holder) => {
                    let kind = holder.kind.clone();
                    let holder = it.holder_mut(&path).ok_or(Refused::Nothing)?;
                    let layout = layout(holder.attr("layout"), "default");
                    match kind {
                        Holder::Layout | Holder::Expand { .. } if is_outside => {
                            holder.set_mark("breakout", breakout());
                        }
                        Holder::Table => {
                            holder.set_attr("layout", layout);
                            holder.set_attr("width", size.clone());
                        }
                        Holder::Macro(_) if size.is_null() => holder.set_attr("layout", layout),
                        _ => return Err(Refused::NotAllowed),
                    }
                }
                Node::Whole(whole) => {
                    let attrs = &whole.raw["attrs"];
                    let is_macro = whole.is_macro();
                    let is_picture = whole.name == "mediaSingle";
                    let is_card = whole.name == "embedCard"
                        || whole.name == "blockCard" && attrs["datasource"].is_object();
                    if !is_picture && !is_card && !(is_macro && size.is_null()) {
                        return Err(Refused::NotAllowed);
                    }
                    let normal = if is_macro { "default" } else { "center" };
                    let layout = layout(&attrs["layout"], normal);
                    it.change_whole(&path, |raw| {
                        raw["attrs"]["layout"] = layout;
                        let Some(attrs) = raw["attrs"].as_object_mut() else {
                            return;
                        };
                        attrs.remove("width");
                        attrs.remove("widthType");
                        if !size.is_null() {
                            attrs.insert("width".into(), size.clone());
                            if is_picture {
                                attrs.insert("widthType".into(), json!("pixel"));
                            }
                        }
                    });
                }
                _ => return Err(Refused::NotAllowed),
            }
            Ok(())
        })
    }

    /// The selected texts that can have a mark like this.
    fn with_look(&self, mark: &str) -> Vec<Path> {
        let paths = self.covered().into_iter().map(|(path, _)| path);
        let can = |path: &Path| {
            let place = self.place(&path[..path.len() - 1]);
            let text = self.text_at(path);
            place
                .zip(text)
                .is_some_and(|(place, text)| place.marks(&text.kind).contains(&mark))
        };
        paths.filter(can).collect()
    }

    fn change_looks(&mut self, mark: &str, change: impl Fn(&mut TextNode)) -> Result<(), Refused> {
        let paths = self.with_look(mark);
        for path in &paths {
            if let Some(text) = self.text_mut(path) {
                change(text);
            }
        }
        match paths.is_empty() {
            true => Err(Refused::NotAllowed),
            false => Ok(()),
        }
    }
}
