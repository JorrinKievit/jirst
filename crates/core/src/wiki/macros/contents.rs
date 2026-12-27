//! Tables of contents, and the anchors that links go to.

use std::ops::Range;

use regex::Regex;
use serde_json::Value;

use super::{
    About, Around, File, Group, Out, Param, ParamKind as Is, Params,
    out::{nested, paragraph},
    param,
    preview::text,
};
use crate::{
    adf::{self, Block, Inline, Macro, Marks},
    store::StoreError,
};

const LEVEL: Is = Is::Number { most: Some(7) };

const TOC: &[Param] = &[
    param(
        "type",
        "Display as",
        Is::Choice(&[("list", "Vertical list"), ("flat", "Horizontal list")]),
    )
    .or("list"),
    param("style", "Bullet style", Is::Choice(BULLETS)).or("disc"),
    param("minLevel", "Include heading levels from", LEVEL).or("1"),
    param("maxLevel", "Include heading levels to", LEVEL).or("7"),
    param("outline", "Include section numbers", Is::Switch).or("false"),
    param("separator", "Separator", Is::Text).or("brackets"),
    param("indent", "Indent headings", Is::Text),
    param("include", "Include headings with", Is::Pattern),
    param("exclude", "Exclude headings with", Is::Pattern),
    param("class", "CSS class name", Is::Text),
    param("printable", "Show in an export", Is::Switch).or("true"),
];

const ZONE: &[Param] = &{
    let place = param(
        "location",
        "Location",
        Is::Choice(&[("both", "Both"), ("top", "Top"), ("bottom", "Bottom")]),
    );
    let mut all = [place.or("both"); 12];
    let mut at = 0;
    while at < TOC.len() {
        all[at + 1] = TOC[at];
        at += 1;
    }
    all
};

const BULLETS: &[(&str, &str)] = &[
    ("none", "None"),
    ("default", "Mixed"),
    ("disc", "Bullet"),
    ("circle", "Circle"),
    ("square", "Square"),
    ("decimal", "Numbered"),
    ("lower-alpha", "a, b, c"),
    ("lower-roman", "i, ii, iii"),
    ("upper-roman", "I, II, III"),
];

pub(super) const FILE: File = File {
    about: &[
        About {
            key: "toc",
            name: "Table of contents",
            group: Group::Navigation,
            params: TOC,
            can_insert: true,
        },
        About {
            key: "toc-zone",
            name: "Table of content zone",
            group: Group::Navigation,
            params: ZONE,
            can_insert: true,
        },
        About {
            key: "anchor",
            name: "Anchor",
            group: Group::Navigation,
            params: &[param("", "Anchor name", Is::Text).required()],
            can_insert: true,
        },
    ],
    work_out,
};

/// A table of contents.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Contents {
    pub headings: Vec<Heading>,
    pub bullet: Bullet,
    /// Next to each other, with these signs around them.
    pub flat: Option<Flat>,
    /// How far each level goes to the right, in pixels.
    pub indent: Option<f32>,
    /// Whether it goes along in an export.
    pub printable: bool,
    /// The text that it is about, with the contents above or below it. `None` for one that is
    /// about the whole page.
    pub zone: Option<(Place, Vec<Block>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    /// 1 for the outermost.
    pub depth: usize,
    /// Such as `1.2`.
    pub number: Option<String>,
    pub words: String,
    /// What stands behind the `#` in an address.
    pub name: String,
    /// In which block of the page it is.
    pub block: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bullet {
    None,
    /// Another one for each level.
    Mixed,
    Disc,
    Circle,
    Square,
    Numbers,
    Letters,
    SmallRoman,
    Roman,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flat {
    pub before: String,
    pub between: String,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Top,
    Bottom,
    Both,
}

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    if it.key == "anchor" {
        return Ok(Out::Doc(Vec::new()));
    }
    let Some(doc) = around.doc()? else {
        return Ok(Out::Problem("The text of this page isn't here yet.".into()));
    };
    let is_zone = it.key == "toc-zone";
    let mut zones: Vec<(&Value, Range<usize>)> = Vec::new();
    let anchors = adf::anchors_with(doc, &mut |node, inside| {
        if node["attrs"]["extensionKey"] == "toc-zone" {
            zones.push((node, inside));
        }
    });
    // Confluence gives each macro an id.
    // ponytail: two zones in a draft with the same choices and no ids show the first one's.
    let own = zones
        .iter()
        .find(|(node, _)| node["attrs"]["parameters"] == it.params.raw);
    let own = own.map_or(0..0, |(_, inside)| inside.clone());
    let is_here = |at: usize| match is_zone {
        true => own.contains(&at),
        // The other way around, a table of contents in a macro is about the whole page.
        false => !zones.iter().any(|(_, inside)| inside.contains(&at)),
    };

    let level = |name| params.number(name).unwrap_or(1).min(7) as u8;
    let levels = level("minLevel")..=level("maxLevel");
    let pattern = |name| {
        let pattern = params.chosen(name)?;
        Some(Regex::new(&format!("^(?:{pattern})$")))
    };
    let (include, exclude) = match (
        pattern("include").transpose(),
        pattern("exclude").transpose(),
    ) {
        (Ok(include), Ok(exclude)) => (include, exclude),
        // Confluence knows more signs in a pattern, and says so itself when it's wrong.
        _ => return Ok(Out::Ask),
    };
    let shown = anchors.into_iter().enumerate().filter_map(|(at, anchor)| {
        let level = anchor.level?;
        let fits = is_here(at)
            && levels.contains(&level)
            && include.as_ref().is_none_or(|it| it.is_match(&anchor.words))
            && !exclude
                .as_ref()
                .is_some_and(|it| it.is_match(&anchor.words));
        fits.then_some((level, anchor))
    });

    let outline = params.is_on("outline");
    let (mut above, mut counts): (Vec<u8>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut headings = Vec::new();
    for (level, anchor) in shown {
        while above.last().is_some_and(|last| *last >= level) {
            above.pop();
        }
        above.push(level);
        let depth = above.len();
        counts.truncate(depth);
        match counts.get_mut(depth - 1) {
            Some(count) => *count += 1,
            None => counts.push(1),
        }
        let number = || {
            let all: Vec<String> = counts.iter().map(usize::to_string).collect();
            all.join(".")
        };
        headings.push(Heading {
            depth,
            number: outline.then(number),
            words: anchor.words,
            name: anchor.name,
            block: anchor.block,
        });
    }
    let place = match params.get("location") {
        "top" => Place::Top,
        "bottom" => Place::Bottom,
        _ => Place::Both,
    };
    Ok(Out::Contents(Contents {
        headings,
        bullet: bullet(params.get("style")),
        flat: (params.get("type") == "flat").then(|| flat(params.get("separator"))),
        indent: params.chosen("indent").and_then(pixels),
        printable: params.is_on("printable"),
        zone: is_zone.then(|| (place, it.bodies.concat())),
    }))
}

fn bullet(style: &str) -> Bullet {
    match style {
        "none" => Bullet::None,
        "default" => Bullet::Mixed,
        "circle" => Bullet::Circle,
        "square" => Bullet::Square,
        "decimal" => Bullet::Numbers,
        "lower-alpha" | "lower-latin" => Bullet::Letters,
        "lower-roman" => Bullet::SmallRoman,
        "upper-roman" => Bullet::Roman,
        _ => Bullet::Disc,
    }
}

fn flat(separator: &str) -> Flat {
    let (before, between, after) = match separator {
        "brackets" => ("[ ", " ] [ ", " ]"),
        "braces" => ("{ ", " } { ", " }"),
        "parens" => ("( ", " ) ( ", " )"),
        "pipe" => ("", " | ", ""),
        other => ("", other, ""),
    };
    Flat {
        before: before.into(),
        between: between.into(),
        after: after.into(),
    }
}

/// A length as CSS writes it. `None` for a unit that needs more than the text.
fn pixels(length: &str) -> Option<f32> {
    let split = length.find(|c: char| c.is_ascii_alphabetic());
    let (number, unit) = length.split_at(split.unwrap_or(length.len()));
    let number: f32 = number.trim().parse().ok()?;
    let size = match unit.trim() {
        "" | "px" => 1.,
        "em" | "rem" => 16.,
        "pt" => 96. / 72.,
        _ => return None,
    };
    // More than this pushes the words out of view.
    Some((number * size).clamp(0., 200.))
}

impl Contents {
    pub(super) fn plain(&self) -> Vec<Block> {
        let link = |heading: &Heading| {
            let words = match &heading.number {
                Some(number) => format!("{number} {}", heading.words),
                None => heading.words.clone(),
            };
            Inline::Text {
                text: words,
                marks: Marks {
                    link: Some(format!("#{}", heading.name)),
                    ..Marks::default()
                },
            }
        };
        let contents = match &self.flat {
            _ if self.headings.is_empty() => vec![paragraph("There are no headings.")],
            Some(flat) => {
                let mut line = vec![text(&flat.before)];
                for (at, heading) in self.headings.iter().enumerate() {
                    if at > 0 {
                        line.push(text(&flat.between));
                    }
                    line.push(link(heading));
                }
                line.push(text(&flat.after));
                line.retain(|it| !matches!(it, Inline::Text { text, .. } if text.is_empty()));
                vec![Block::paragraph(line)]
            }
            None => {
                let line = |it| (it, vec![Block::paragraph(vec![link(it)])]);
                let all = self.headings.iter().map(line);
                nested(all.map(|(it, line)| (it.depth, line)))
            }
        };
        let Some((place, body)) = &self.zone else {
            return contents;
        };
        let mut all = Vec::new();
        if *place != Place::Bottom {
            all.extend(contents.clone());
        }
        all.extend(body.iter().cloned());
        if *place != Place::Top {
            all.extend(contents);
        }
        all
    }
}
