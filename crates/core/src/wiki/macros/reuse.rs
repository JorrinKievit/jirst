//! Macros that show a page or a part of it on another page. What is taken from there becomes
//! ordinary blocks, with its own macros worked out for the page that they are on.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    About, Around, CORE, File, Group, Out, Param, ParamKind as Is, Params,
    lists::On,
    out::{linked, paragraph},
    param, work_out as work_out_any,
};
use crate::{
    adf::{self, Block, Inline, Macro},
    store::StoreError,
    wiki::{Content, links::make_whole},
};

const HIDDEN: Param = param("hidden", "Hide it on this page", Is::Switch).or("false");

const fn about(key: &'static str, name: &'static str, params: &'static [Param]) -> About {
    About {
        key,
        name,
        group: Group::Content,
        params,
        can_insert: true,
    }
}

pub(super) const FILE: File = File {
    about: &[
        about(
            "include",
            "Include page",
            &[param("", "Page to include", Is::Page).required()],
        ),
        about(
            "excerpt-include",
            "Insert excerpt",
            &[
                param("", "Page with the excerpt", Is::Page).required(),
                param("name", "Name of the excerpt", Is::Text),
                param("nopanel", "Without title and frame", Is::Switch).or("false"),
            ],
        ),
        about(
            "excerpt",
            "Excerpt",
            &[param("name", "Name", Is::Text), HIDDEN],
        ),
        about(
            "details",
            "Content properties",
            &[
                param("id", "Name for the report", Is::Text).old(&["label"]),
                HIDDEN,
            ],
        ),
    ],
    work_out,
};

/// So many pages in each other. Deeper there is a link.
const DEEPEST: usize = 5;
/// So many blocks come from other pages for one macro.
pub(super) const MOST: usize = 2000;
/// So many blocks fit in all cells of a report together.
pub(super) const BLOCKS: usize = 20_000;

/// What a page shows of another one.
pub struct Reused {
    pub page: u64,
    pub title: String,
    /// Empty when it has none.
    pub address: String,
    pub is_excerpt: bool,
    /// With the title and a frame around it.
    pub framed: bool,
    pub blocks: Vec<Block>,
    /// There was too much of it.
    pub is_cut: bool,
    /// What to say when there are no blocks.
    pub empty: String,
}

impl Reused {
    /// For a screen reader.
    pub fn name(&self) -> String {
        match self.is_excerpt {
            true => format!("Excerpt from {}", self.title),
            false => format!("Included page {}", self.title),
        }
    }
}

/// One thing that is taken from a page. The same one in itself would never end.
#[derive(Clone, PartialEq)]
pub(super) enum Taken {
    Page(u64),
    /// With its name in small letters. Empty for the one without a name.
    Excerpt(u64, String),
    /// A cell for a report.
    Cell(u64),
    /// A synced block, with its id.
    Synced(u64, String),
}

impl Taken {
    pub fn page(&self) -> u64 {
        match self {
            Taken::Page(id) | Taken::Excerpt(id, _) | Taken::Cell(id) | Taken::Synced(id, _) => *id,
        }
    }
}

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    let is_excerpt = match &*it.key {
        "include" => false,
        "excerpt-include" => true,
        // The text in it is text of this page.
        _ if params.is_on("hidden") => return Ok(Out::Doc(Vec::new())),
        _ => return Ok(Out::Doc(it.bodies.concat())),
    };
    let Some(title) = params.chosen("") else {
        return Ok(Out::Problem("Choose a page for this macro.".into()));
    };
    let on = On::new(params, around)?;
    let Some(content) = on.page(title)? else {
        return Ok(on.no_page(title));
    };
    let name = params.chosen("name").unwrap_or_default().to_lowercase();
    let what = match is_excerpt {
        true => Taken::Excerpt(content.id, name.clone()),
        false => Taken::Page(content.id),
    };
    if around.taken.contains(&what) {
        let why = match is_excerpt {
            true => "This excerpt includes itself.",
            false => "This page includes itself.",
        };
        return Ok(Out::Problem(why.into()));
    }
    let address = on.address(&content);
    if around.taken.len() > DEEPEST {
        let link = linked(&content.title, &address);
        return Ok(Out::Doc(vec![Block::paragraph(vec![link])]));
    }
    let Some(text) = around.store.text(content.id)? else {
        return Ok(Out::Problem(format!(
            "Jirst doesn't have the text of “{}” yet.",
            content.title
        )));
    };
    let nodes = match is_excerpt {
        true => excerpt(&text.doc, &name).map(adf::content),
        false => Some(adf::content(&text.doc)),
    };
    let empty = match (&nodes, name.is_empty()) {
        (Some(_), _) if is_excerpt => "This excerpt is empty.".into(),
        (Some(_), _) => "This page is empty.".into(),
        (None, true) => "This page has no excerpt.".into(),
        (None, false) => format!("This page has no excerpt called “{}”.", params.get("name")),
    };
    if around.taken.len() == 1 {
        around.may_take(MOST);
    }
    let blocks = take(&content, &address, nodes.unwrap_or_default(), what, around)?;
    let reused = Reused {
        page: content.id,
        title: content.title,
        address,
        is_excerpt,
        framed: is_excerpt && !params.is_on("nopanel"),
        blocks,
        is_cut: around.is_cut.get(),
        empty,
    };
    let name = match is_excerpt {
        true => "Excerpt",
        false => "Included page",
    };
    let mut plain = Vec::new();
    if reused.framed {
        plain.push(Block::paragraph(vec![linked(
            &reused.title,
            &reused.address,
        )]));
    }
    match reused.blocks.is_empty() {
        true => plain.push(paragraph(&reused.empty)),
        false => plain.extend(reused.blocks.iter().cloned()),
    }
    // Only once, and not again for each page around it.
    if reused.is_cut && around.taken.len() == 1 {
        plain.push(paragraph(CUT));
    }
    Ok(Out::Own {
        name,
        plain,
        value: Arc::new(reused),
    })
}

/// So many blocks of a page show in an embed, which is a look at it.
const IN_EMBED: usize = 60;

/// A page in a frame, for a smart link that shows it. `None` in another page or in itself, and
/// without its text.
pub(super) fn embed(
    content: &Content,
    address: &str,
    around: &Around,
) -> Result<Option<Out>, StoreError> {
    let what = Taken::Page(content.id);
    if around.taken.len() > 1 || around.taken.contains(&what) {
        return Ok(None);
    }
    let Some(text) = around.store.text(content.id)? else {
        return Ok(None);
    };
    around.may_take(IN_EMBED);
    let blocks = take(content, address, adf::content(&text.doc), what, around)?;
    let reused = Reused {
        page: content.id,
        title: content.title.clone(),
        address: address.into(),
        is_excerpt: false,
        framed: true,
        blocks,
        is_cut: around.is_cut.get(),
        empty: "This page is empty.".into(),
    };
    // Whoever copies or exports the page gets the link that is in it.
    let plain = vec![Block::paragraph(vec![linked(&content.title, address)])];
    Ok(Some(Out::Own {
        name: "Page",
        plain,
        value: Arc::new(reused),
    }))
}

pub const CUT: &str = "This is only the first part. The rest is on the page itself.";

/// The excerpt with this name, in any capitals. Without a name the first that has none, or else
/// the first of all.
fn excerpt<'a>(doc: &'a Value, name: &str) -> Option<&'a Value> {
    let mut all = Vec::new();
    bodies("excerpt", doc, &mut all);
    let name_of = |node: &Value| {
        let it = Macro::of(&node["attrs"]);
        it.params
            .get("name")
            .unwrap_or_default()
            .trim()
            .to_lowercase()
    };
    let found = all.iter().find(|it| name_of(it) == name);
    found
        .or_else(|| all.first().filter(|_| name.is_empty()))
        .copied()
}

/// Every macro of Confluence with this key and a text, from top to bottom.
pub(super) fn bodies<'a>(key: &str, node: &'a Value, out: &mut Vec<&'a Value>) {
    if is_body(node, key) {
        out.push(node);
    }
    let below = adf::content(node).iter();
    below.for_each(|it| bodies(key, it, out));
}

fn is_body(node: &Value, key: &str) -> bool {
    adf::kind(node) == "bodiedExtension"
        && node["attrs"]["extensionKey"] == key
        && node["attrs"]["extensionType"] == CORE
}

/// These nodes of the text of `content` as blocks for another page. They count for [`Around::left`].
pub(super) fn take(
    content: &Content,
    address: &str,
    nodes: &[Value],
    what: Taken,
    around: &Around,
) -> Result<Vec<Block>, StoreError> {
    let mut doc = json!({"type": "doc", "version": 1, "content": opened(nodes)});
    // Its links are about that page, and this is another one.
    if let Ok(address) = address.parse() {
        make_whole(&mut doc, &address, around.site);
    }
    let there = around.on(what);
    let there = Page {
        around: &there,
        title: &content.title,
        address,
    };
    there.blocks(adf::read(&doc))
}

/// What is in an excerpt or in content properties takes their place, or nothing does when they are
/// hidden.
fn opened(nodes: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for node in nodes {
        if is_body(node, "excerpt") || is_body(node, "details") {
            let hidden = Macro::of(&node["attrs"]);
            if hidden.params.get("hidden") != Some("true") {
                out.extend(opened(adf::content(node)));
            }
            continue;
        }
        let mut node = node.clone();
        if let Some(Value::Array(inside)) = node.get_mut("content") {
            *inside = opened(inside);
        }
        out.push(node);
    }
    out
}

/// The page that the blocks come from.
struct Page<'a> {
    around: &'a Around<'a>,
    title: &'a str,
    address: &'a str,
}

impl Page<'_> {
    fn blocks(&self, all: Vec<Block>) -> Result<Vec<Block>, StoreError> {
        let mut out = Vec::new();
        for block in all {
            let left = self.around.left.get();
            if left == 0 {
                self.around.is_cut.set(true);
                break;
            }
            self.around.left.set(left - 1);
            let inside = |blocks| self.blocks(blocks);
            out.push(match block {
                Block::Macro(it) => {
                    out.extend(self.worked_out(&it)?);
                    continue;
                }
                // Its table is in the text too, but only that page can draw it.
                Block::Chart(_) => self.see("Chart"),
                Block::Paragraph { text, look } => match &text[..] {
                    // Confluence saves some macros in a line, also a list.
                    [Inline::Macro(it)] => {
                        out.extend(self.worked_out(it)?);
                        continue;
                    }
                    _ => Block::Paragraph {
                        text: self.line(text)?,
                        look,
                    },
                },
                Block::Heading { level, text, look } => Block::Heading {
                    level,
                    text: self.line(text)?,
                    look,
                },
                Block::List { first, items } => Block::List {
                    first,
                    items: items.into_iter().map(inside).collect::<Result<_, _>>()?,
                },
                Block::Quote(blocks) => Block::Quote(inside(blocks)?),
                Block::Panel { kind, blocks } => Block::Panel {
                    kind,
                    blocks: inside(blocks)?,
                },
                Block::Expand {
                    title,
                    blocks,
                    look,
                } => Block::Expand {
                    title,
                    blocks: inside(blocks)?,
                    look,
                },
                Block::Table {
                    mut rows,
                    numbered,
                    widths,
                    id,
                    look,
                } => {
                    for cell in rows.iter_mut().flatten() {
                        cell.blocks = inside(std::mem::take(&mut cell.blocks))?;
                    }
                    Block::Table {
                        rows,
                        numbered,
                        widths,
                        id,
                        look,
                    }
                }
                Block::Layout { mut columns, look } => {
                    for column in &mut columns {
                        column.blocks = inside(std::mem::take(&mut column.blocks))?;
                    }
                    Block::Layout { columns, look }
                }
                Block::Tasks(mut tasks) => {
                    for task in &mut tasks {
                        task.text = self.line(std::mem::take(&mut task.text))?;
                    }
                    Block::Tasks(tasks)
                }
                Block::Decisions(all) => {
                    let all = all.into_iter().map(|it| self.line(it));
                    Block::Decisions(all.collect::<Result<_, _>>()?)
                }
                Block::Synced { id, blocks } => Block::Synced {
                    id,
                    blocks: blocks.map(inside).transpose()?,
                },
                // A page in a page in a page would never end.
                Block::Card {
                    url, source, look, ..
                } => Block::Card {
                    url,
                    embed: false,
                    source,
                    look,
                },
                // Named, so that a new kind with something in it can't be forgotten.
                it @ (Block::Code { .. }
                | Block::Media(_)
                | Block::Rule
                | Block::Unknown { .. }) => it,
            });
        }
        Ok(out)
    }

    /// No macro may stay in it: on the screen it would be worked out for the wrong page, and one
    /// that includes itself would draw without an end.
    fn worked_out(&self, it: &Macro) -> Result<Vec<Block>, StoreError> {
        Ok(match work_out_any(it, self.around)? {
            Out::Ask | Out::Search(_) => {
                // Confluence wraps some in one of its own, whose key says nothing to a person.
                let is_word = !it.key.starts_with("__");
                let key = if is_word { &*it.key } else { "Macro" };
                let name = it.title.as_deref().unwrap_or(key);
                vec![self.see(name)]
            }
            // These have the text that is in the macro, with its own macros.
            out @ (Out::Doc(_) | Out::Contents(_)) => self.blocks(out.plain())?,
            out => out.plain(),
        })
    }

    /// Confluence works a macro out for the page that it is on, so it is there.
    fn see(&self, name: &str) -> Block {
        Block::paragraph(vec![linked(
            &format!("{name}, on {}", self.title),
            self.address,
        )])
    }

    /// In a line there is only room for a line.
    fn line(&self, text: Vec<Inline>) -> Result<Vec<Inline>, StoreError> {
        let mut out = Vec::new();
        for mut it in text {
            if let Inline::Text { marks, .. } = &mut it
                && let Some(link) = &mut marks.link
                && link.starts_with('#')
            {
                // Such as from a table of contents.
                *link = format!("{}{link}", self.address);
            }
            let Inline::Macro(one) = &it else {
                out.push(it);
                continue;
            };
            match self.worked_out(one)?.as_slice() {
                [] => {}
                [Block::Paragraph { text, .. }] => out.extend(text.iter().cloned()),
                _ => {
                    let name = one.title.as_deref().unwrap_or(&one.key);
                    out.push(linked(name, self.address));
                }
            }
        }
        Ok(out)
    }
}
