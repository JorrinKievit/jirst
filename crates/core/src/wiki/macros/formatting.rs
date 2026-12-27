//! Macros that only make text look different. The editor of today has its own blocks for nearly
//! all of these, so they are in older pages.

use super::{
    About, Around, File, Group, Out, Param, ParamKind as Is, Params,
    out::{bold, paragraph},
    param,
};
use crate::{
    adf::{Block, Column, Inline, Look, Macro, PanelKind},
    store::StoreError,
};

const BOX: &[Param] = &[
    param("title", "Title", Is::Text),
    param("icon", "Show icon", Is::Switch).or("true"),
];

const fn about(key: &'static str, name: &'static str, params: &'static [Param]) -> About {
    About {
        key,
        name,
        group: Group::Formatting,
        params,
        can_insert: false,
    }
}

pub(super) const FILE: File = File {
    about: &[
        about("info", "Info", BOX),
        about("tip", "Tip", BOX),
        about("note", "Note", BOX),
        about("warning", "Warning", BOX),
        about(
            "panel",
            "Panel",
            &[
                param("title", "Panel title", Is::Text),
                param("borderStyle", "Border style", Is::Text).or("solid"),
                param("borderColor", "Border colour", Is::Colour),
                param(
                    "borderWidth",
                    "Border width in pixels",
                    Is::Number { most: None },
                ),
                param("bgColor", "Background colour", Is::Colour),
                param("titleBGColor", "Background colour of the title", Is::Colour),
                param("titleColor", "Text colour of the title", Is::Colour),
            ],
        ),
        about(
            "code",
            "Code block",
            &[
                param("language", "Syntax highlighting", Is::Text),
                param("title", "Title", Is::Text),
                param("collapse", "Collapsible", Is::Switch).or("false"),
                param("linenumbers", "Show line numbers", Is::Switch).or("false"),
                param("firstline", "First line number", Is::Number { most: None }).or("1"),
                param("theme", "Theme", Is::Text).or("Default"),
            ],
        ),
        about(
            "noformat",
            "No format",
            &[param("nopanel", "No panel", Is::Switch).or("false")],
        ),
        about(
            "section",
            "Section",
            &[param("border", "Show border", Is::Switch).or("false")],
        ),
        about("column", "Column", &[param("width", "Width", Is::Text)]),
        about(
            "status",
            "Status",
            &[
                param("title", "Title", Is::Text),
                param(
                    "colour",
                    "Colour",
                    Is::Choice(&[
                        ("Grey", "Grey"),
                        ("Red", "Red"),
                        ("Yellow", "Yellow"),
                        ("Green", "Green"),
                        ("Blue", "Blue"),
                        ("Purple", "Purple"),
                    ]),
                )
                .old(&["color"])
                .or("Grey"),
                param("subtle", "Use outline style", Is::Switch).or("false"),
                param("mixedCase", "Keep small letters", Is::Switch).or("false"),
            ],
        ),
        about(
            "expand",
            "Expand",
            &[param("title", "Title", Is::Text).or("Click here to expand...")],
        ),
        about(
            "loremipsum",
            "Lorem ipsum",
            &[param("", "Number of paragraphs", Is::Number { most: Some(30) }).or("3")],
        ),
        about("cheese", "Cheese", &[]),
    ],
    work_out,
};

fn work_out(it: &Macro, params: &Params, _: &Around) -> Result<Out, StoreError> {
    let body = || it.bodies.concat();
    let plain = || it.plain.clone().unwrap_or_default();
    // Next to the body, because a panel has no title of its own.
    let titled = |mut blocks: Vec<Block>| {
        if let Some(title) = params.chosen("title") {
            blocks.insert(0, Block::paragraph(vec![bold(title)]));
        }
        blocks
    };
    let code = |language: Option<&str>| Block::Code {
        language: language.map(String::from),
        text: plain(),
        wrap: false,
        numbered: params.is_on("linenumbers"),
        look: Look::default(),
    };
    Ok(Out::Doc(match &*it.key {
        key @ ("info" | "tip" | "note" | "warning") => {
            let (kind, colour) = match key {
                "info" => (PanelKind::Info, "#DEEBFF"),
                "tip" => (PanelKind::Tip, "#E3FCEF"),
                "note" => (PanelKind::Note, "#FFFAE6"),
                _ => (PanelKind::Warning, "#FFEBE6"),
            };
            let kind = match params.is_on("icon") {
                true => kind,
                false => PanelKind::Custom {
                    icon: None,
                    colour: Some(colour.into()),
                },
            };
            let blocks = titled(body());
            vec![Block::Panel { kind, blocks }]
        }
        "panel" => vec![Block::Panel {
            kind: PanelKind::Custom {
                icon: None,
                colour: params.chosen("bgColor").map(String::from),
            },
            blocks: titled(body()),
        }],
        "code" => {
            let code = code(params.chosen("language"));
            match params.is_on("collapse") {
                true => vec![Block::Expand {
                    title: params.chosen("title").unwrap_or("Show source").into(),
                    blocks: vec![code],
                    look: Look::default(),
                }],
                false => titled(vec![code]),
            }
        }
        "noformat" => vec![code(None)],
        "section" => section(it),
        "column" => body(),
        "status" => {
            let colour = params.get("colour");
            let title = params.chosen("title").unwrap_or(colour);
            let text = match params.is_on("mixedCase") {
                true => title.into(),
                false => title.to_uppercase(),
            };
            let colour = colour.to_lowercase();
            let colour = match &*colour {
                "red" | "yellow" | "green" | "blue" | "purple" => colour,
                _ => "neutral".into(),
            };
            vec![Block::paragraph(vec![Inline::Status { text, colour }])]
        }
        "expand" => vec![Block::Expand {
            title: params.get("title").into(),
            blocks: body(),
            look: Look::default(),
        }],
        "loremipsum" => {
            let count = params.number("").unwrap_or(3).min(30);
            let all = LOREM.iter().cycle().take(count);
            all.map(|it| paragraph(it)).collect()
        }
        _ => vec![paragraph("I like cheese!")],
    }))
}

/// How wide the text of a page is, for a column with a width in pixels.
const PAGE: f32 = 760.;

/// The columns in a section next to each other. Those without a width share what is left.
fn section(it: &Macro) -> Vec<Block> {
    let body = it.bodies.concat();
    let is_column = |block: &Block| matches!(block, Block::Macro(it) if it.key == "column");
    if !body.iter().any(is_column) {
        return body;
    }
    let mut columns: Vec<(Option<f32>, Vec<Block>)> = Vec::new();
    for block in body {
        match block {
            Block::Macro(column) if column.key == "column" => {
                let width = column.params.get("width").and_then(percent);
                columns.push((width, column.bodies.concat()));
            }
            // Someone typed between two columns, often nothing.
            other => match columns.last_mut() {
                _ if is_empty(&other) => {}
                Some((_, blocks)) => blocks.push(other),
                None => columns.push((None, vec![other])),
            },
        }
    }
    let used: f32 = columns.iter().filter_map(|it| it.0).sum();
    let open = columns.iter().filter(|it| it.0.is_none()).count().max(1);
    let share = ((100. - used) / open as f32).max(10.);
    let columns = columns.into_iter().map(|(width, blocks)| Column {
        width: width.unwrap_or(share),
        blocks,
    });
    vec![Block::Layout {
        columns: columns.collect(),
        look: Look::default(),
    }]
}

fn is_empty(block: &Block) -> bool {
    matches!(block, Block::Paragraph { text, .. } if text.is_empty())
}

/// `30%` or `100px`.
fn percent(width: &str) -> Option<f32> {
    let width = width.trim();
    let number = |text: &str| text.trim().parse::<f32>().ok();
    let percent = match width.strip_suffix('%') {
        Some(percent) => number(percent)?,
        None => number(width.strip_suffix("px").unwrap_or(width))? / PAGE * 100.,
    };
    (percent > 0. && percent <= 100.).then_some(percent)
}

/// What Confluence has for the first three. After that it goes on with others.
// ponytail: these three again and again, because nobody reads them.
const LOREM: [&str; 3] = [
    "Lorem ipsum dolor sit amet, consectetur adipiscing elit. Aliquam fermentum vestibulum \
     est. Cras rhoncus. Pellentesque habitant morbi tristique senectus et netus et malesuada \
     fames ac turpis egestas. Sed quis tortor. Donec non ipsum. Mauris condimentum, odio nec \
     porta tristique, ante neque malesuada massa, in dignissim eros velit at tellus. Donec et \
     risus in ligula eleifend consectetur. Donec volutpat eleifend augue. Integer gravida \
     sodales leo. Nunc vehicula neque ac erat. Vivamus non nisl. Fusce ac magna. Suspendisse \
     euismod libero eget mauris.",
    "Ut ligula. Maecenas consequat. Aliquam placerat. Cum sociis natoque penatibus et magnis \
     dis parturient montes, nascetur ridiculus mus. Nulla convallis. Ut quis tortor. \
     Vestibulum a lectus at diam fermentum vehicula. Mauris sed turpis a nisl ultricies \
     facilisis. Fusce ornare, mi vitae hendrerit eleifend, augue erat cursus nunc, a aliquam \
     elit leo sed est. Donec eget sapien sit amet eros vehicula mollis. In sollicitudin \
     libero in felis. Phasellus metus sem, pulvinar in, porta nec, faucibus in, ipsum. Nam a \
     tellus. Aliquam erat volutpat.",
    "Sed id velit ut orci feugiat tempus. Pellentesque accumsan augue at libero elementum \
     vestibulum. Maecenas sit amet metus. Etiam molestie massa sed erat. Aenean tincidunt. \
     Mauris id eros. Quisque eu ante. Fusce eu dolor. Aenean ultricies ante ut diam. Donec \
     iaculis, pede eu aliquet lobortis, wisi est dignissim diam, ut fringilla eros magna a \
     mi. Nulla vel lorem. Donec placerat, lectus quis molestie hendrerit, ante tortor \
     pharetra risus, ac rutrum arcu odio eu tortor. In dapibus lacus nec ligula. Aenean vel \
     metus. Nunc mattis lorem posuere felis. In vehicula tempus lacus. Phasellus arcu. Nam ut \
     arcu. Duis eget elit id eros adipiscing dignissim.",
];
