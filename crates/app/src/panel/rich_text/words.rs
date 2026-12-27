//! One piece of text on screen: words in their own style, links, and selecting with the mouse.

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, App, Bounds, CursorStyle, Element, ElementId, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    Pixels, Role, SharedString, StrikethroughStyle, StyledText, Subscription, TextLayout,
    UnderlineStyle, Window,
    base::{
        A11yDisabledExt, TestSupportExt, TextSelection, TextSelectionHandle,
        TextSelectionRegistration, TextSelectionRun,
    },
    component::{ActiveTheme, tooltip::Tooltip},
    div, fill,
    prelude::*,
    px, size,
};
use jirst_core::adf::{Inline, Marks, Media, is_safe_link};

use super::{Open, OpenFn, address, cut};
use crate::theme::{ActiveRoles, chosen_background, chosen_text, mono, selection};

/// How far the background of a mention, a label or code reaches past its letters. It takes no room.
pub const AROUND: Pixels = px(2.);

/// How words look.
#[derive(Clone, Default)]
pub struct Look {
    pub style: HighlightStyle,
    pub mono: bool,
    /// Behind the words, with round corners.
    pub background: Option<Hsla>,
}

/// How text with these marks looks.
pub fn marks(marks: &Marks, cx: &App) -> Look {
    let background = marks.background.as_deref();
    let background = background.and_then(|color| chosen_background(color, cx));
    let color = marks.colour.as_deref();
    let mut look = Look {
        style: HighlightStyle {
            color: color.and_then(|color| chosen_text(color, background, cx)),
            font_weight: marks.bold.then_some(FontWeight::SEMIBOLD),
            font_style: marks.italic.then_some(FontStyle::Italic),
            underline: marks.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                ..UnderlineStyle::default()
            }),
            strikethrough: marks.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                ..StrikethroughStyle::default()
            }),
            ..HighlightStyle::default()
        },
        mono: marks.code,
        background: background.or(marks.code.then_some(cx.roles().hover)),
    };
    if marks.link.as_deref().is_some_and(is_safe_link) {
        link(&mut look, cx);
    }
    look
}

/// Makes words look like a link.
fn link(look: &mut Look, cx: &App) {
    let roles = cx.roles();
    look.style.color = Some(roles.accent_text);
    look.style.underline = Some(UnderlineStyle {
        thickness: px(1.),
        color: Some(roles.line_input),
        wavy: false,
    });
}

/// The words of something in a text that isn't plain text, and how they look.
/// `None` for text and line breaks.
pub fn special(inline: &Inline, cx: &App) -> Option<(String, Look)> {
    let roles = cx.roles();
    let mut look = Look::default();
    let words = match inline {
        Inline::Text { .. } | Inline::Break => return None,
        Inline::Mention { name, .. } => {
            look.background = Some(roles.hover);
            match name.as_str() {
                "" => "@Unknown".into(),
                name => name.into(),
            }
        }
        Inline::Emoji(emoji) => emoji.clone(),
        Inline::Date(date) => {
            look.background = Some(roles.hover);
            date.format("%-d %b %Y").to_string()
        }
        Inline::Status { text, colour } => {
            let (color, tint) = match colour.as_str() {
                "blue" => (roles.info, roles.info_tint),
                "purple" => (roles.note, roles.note_tint),
                "green" => (roles.success, roles.success_tint),
                "yellow" => (roles.warning, roles.warning_tint),
                "red" => (roles.danger, roles.danger_tint),
                _ => (roles.todo, roles.todo_tint),
            };
            look.style.color = Some(color);
            look.style.font_weight = Some(FontWeight::SEMIBOLD);
            look.background = Some(tint);
            text.clone()
        }
        Inline::Link { url } => {
            if is_safe_link(url) {
                link(&mut look, cx);
            }
            // Some have a whole picture in them.
            cut(url, 2000)
        }
        // On another site, so the address says what it is.
        Inline::Media(Media {
            media_id: None,
            url: Some(url),
            ..
        }) => return special(&Inline::Link { url: url.clone() }, cx),
        Inline::Media(media) => {
            link(&mut look, cx);
            let name = media.name.clone();
            name.unwrap_or_else(|| "Attachment".into())
        }
        Inline::Placeholder(text) => text.clone(),
        Inline::Macro(_) | Inline::Unknown { .. } => {
            link(&mut look, cx);
            look.style.color = Some(roles.text_muted);
            super::cannot_show(match inline {
                Inline::Unknown { kind, .. } => kind,
                _ => "inlineExtension",
            })
        }
    };
    Some((words, look))
}

/// Small letters above or below the line, when every one of them exists as a character.
pub fn raised_or_lowered(text: &str, marks: &Marks) -> Option<String> {
    let small = match (marks.sup, marks.sub) {
        (true, _) => "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱ",
        (_, true) => "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎",
        _ => return None,
    };
    let small_one = |letter| {
        let at = "0123456789+-=()ni".chars().position(|it| it == letter)?;
        small.chars().nth(at)
    };
    text.chars().map(small_one).collect()
}

/// What a press on some words opens.
#[derive(Clone)]
struct LinkTo {
    words: Range<usize>,
    open: Open,
}

#[derive(Default)]
pub struct Words {
    text: String,
    looks: Vec<(Range<usize>, Look)>,
    links: Vec<LinkTo>,
    /// Where a tab is. It is drawn as [`TAB`], and copied as a tab.
    tabs: Vec<usize>,
}

const TAB: &str = "    ";

impl Words {
    pub fn new(inlines: &[Inline], cx: &App) -> Words {
        let mut words = Words::default();
        // A line break at the end only holds the last line open, as in a browser.
        let inlines = inlines.strip_suffix(&[Inline::Break]).unwrap_or(inlines);
        for inline in inlines {
            let (text, look, open) = match inline {
                Inline::Break => {
                    words.text.push('\n');
                    continue;
                }
                Inline::Text { text, marks: set } => {
                    let small = raised_or_lowered(text, set);
                    let link = set.link.as_deref().and_then(Open::link);
                    (small.unwrap_or_else(|| text.clone()), marks(set, cx), link)
                }
                _ => {
                    let Some((text, look)) = special(inline, cx) else {
                        continue;
                    };
                    let open = match inline {
                        Inline::Link { url }
                        | Inline::Media(Media {
                            media_id: None,
                            url: Some(url),
                            ..
                        }) => Open::link(url),
                        Inline::Media(media) => Some(Open::Media(media.clone())),
                        Inline::Macro(_) | Inline::Unknown { .. } => Some(Open::Browser(None)),
                        _ => None,
                    };
                    (text, look, open)
                }
            };
            // Two labels without anything in between would look and read as one.
            let last = words.looks.last();
            let touches = last.is_some_and(|(it, look)| {
                look.background.is_some() && !look.mono && it.end == words.text.len()
            });
            if touches && !matches!(inline, Inline::Text { .. }) && look.background.is_some() {
                words.text.push_str("  ");
            }
            words.push(&text, look, open);
        }
        words
    }

    /// Text without any style, such as code.
    pub fn plain(text: &str) -> Words {
        let mut words = Words::default();
        words.push(text, Look::default(), None);
        words
    }

    /// Words that open something.
    pub fn link(text: &str, open: Open, cx: &App) -> Words {
        let mut look = Look::default();
        link(&mut look, cx);
        let mut words = Words::default();
        words.push(text, look, Some(open));
        words
    }

    /// Links look the same, and do nothing.
    pub fn press_nothing(&mut self) {
        self.links.clear();
    }

    fn push(&mut self, text: &str, look: Look, open: Option<Open>) {
        let start = self.text.len();
        // Other line breaks and tabs have no letter in the font, and would show as a box.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for (index, part) in text.split('\t').enumerate() {
            if index > 0 {
                self.tabs.push(self.text.len());
                self.text += TAB;
            }
            self.text += part;
        }
        let words = start..self.text.len();
        if words.is_empty() {
            return;
        }
        self.looks.push((words.clone(), look));
        let Some(open) = open else {
            return;
        };
        match self.links.last_mut() {
            // A link that is partly bold is still one link.
            Some(last) if last.words.end == start && last.open == open => {
                last.words.end = words.end
            }
            _ => self.links.push(LinkTo { words, open }),
        }
    }
}

/// Draws words. They can be selected together with all other text in the window.
pub struct Line {
    id: ElementId,
    text: SharedString,
    styled: StyledText,
    backgrounds: Vec<(Range<usize>, Hsla)>,
    links: Vec<LinkTo>,
    tabs: Vec<usize>,
    open: Rc<OpenFn>,
}

/// Stays between frames.
struct Selected {
    handle: TextSelectionHandle,
    copied: Rc<RefCell<String>>,
    _refresh: Subscription,
}

impl Line {
    pub fn new(id: impl Into<ElementId>, words: Words, open: Rc<OpenFn>, cx: &App) -> Line {
        let text = SharedString::from(words.text);
        let looks = &words.looks;
        let mono_words = looks.iter().filter(|(_, look)| look.mono);
        let mono_words: Vec<_> = mono_words
            .map(|(words, _)| (words.clone(), mono(cx)))
            .collect();
        let backgrounds = looks
            .iter()
            .filter_map(|(words, look)| Some((words.clone(), look.background?)));
        let styles = looks
            .iter()
            .map(|(words, look)| (words.clone(), look.style));
        Line {
            id: id.into(),
            styled: StyledText::new(text.clone())
                .with_highlights(styles)
                .with_font_family_overrides(mono_words),
            backgrounds: backgrounds.collect(),
            links: words.links,
            tabs: words.tabs,
            text,
            open,
        }
    }

    /// These letters as they are in Jira.
    fn copied(&self, letters: &Range<usize>) -> String {
        let mut copied = String::new();
        let mut from = letters.start;
        for tab in &self.tabs {
            if (from..letters.end).contains(tab) {
                copied += &self.text[from..*tab];
                copied.push('\t');
                from = (tab + TAB.len()).min(letters.end);
            }
        }
        copied + &self.text[from..letters.end]
    }

    fn link_targets(&self, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let mut targets = Vec::new();
        for (index, link) in self.links.iter().enumerate() {
            let words = SharedString::from(&self.text[link.words.clone()]);
            for (row, bounds) in rows(self.styled.layout(), &self.text, &link.words)
                .into_iter()
                .enumerate()
            {
                let (open, to) = (self.open.clone(), link.open.clone());
                let id = ElementId::from((ElementId::from(("link", index)), row.to_string()));
                let mut target = div()
                    .id(id)
                    .size_full()
                    .cursor_pointer()
                    .on_click(move |event, window, cx| {
                        // The end of selecting text isn't a press.
                        cx.stop_propagation();
                        if event.is_keyboard() || !TextSelection::has_selection(window, cx) {
                            open(&to, window, cx);
                        }
                    })
                    // One stop for the keyboard, also when the link goes on in the next row.
                    .when(row == 0, |target| {
                        let ring = cx.roles().accent_text;
                        target
                            .role(Role::Link)
                            .aria_label(words.clone())
                            .tab_index(0)
                            .focus_visible(|style| style.border_1().border_color(ring))
                    })
                    .when_some(link.open.hint(&words), |target, hint| {
                        target
                            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                    })
                    .test_support()
                    // Tab scrolls to it.
                    .a11y_disabled(false)
                    .into_any_element();
                target.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                targets.push(target);
            }
        }
        targets
    }
}

impl Open {
    fn link(url: &str) -> Option<Open> {
        is_safe_link(url).then(|| Open::Link(url.to_string().into()))
    }

    /// Where it goes, when the words don't say so.
    pub(super) fn hint(&self, words: &str) -> Option<SharedString> {
        match self {
            Open::Link(url) => Some(address(url)).filter(|address| **address != *words),
            Open::Browser(_) => Some("Open in browser".into()),
            _ => None,
        }
    }
}

/// Where these letters are, one box for every row they are on. Without the spaces at the end of a row
/// that goes on in the next.
fn rows(layout: &TextLayout, all: &str, letters: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (bounds, height) = (layout.bounds(), layout.line_height());
    let mut boxes = Vec::new();
    let (mut top, mut line_start) = (bounds.top(), 0);
    for line in layout.line_layouts() {
        let text = &line.unwrapped_layout;
        let ends = line.wrap_boundaries.iter();
        let ends = ends.map(|end| text.runs[end.run_ix].glyphs[end.glyph_ix].index);
        let mut start = 0;
        for end in ends.chain([line.len()]) {
            // In text from right to left the rows go back, and there is nothing to trim.
            let row = all.get(line_start + start..line_start + end);
            let row_end = match row {
                Some(row) if end < line.len() => start + row.trim_end().len(),
                _ => end,
            };
            let first = letters.start.max(line_start + start);
            let last = letters.end.min(line_start + row_end);
            if first < last {
                let x = |letter: usize| text.x_for_index(letter - line_start);
                let left = bounds.left() + x(first) - text.x_for_index(start);
                boxes.push(Bounds {
                    origin: gpui_kit::point(left, top),
                    size: size(x(last) - x(first), height),
                });
            }
            start = end;
            top += height;
        }
        line_start += line.len() + 1;
    }
    boxes
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Vec<AnyElement>);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.styled.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        (hitbox, self.link_targets(window, cx))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        (hitbox, links): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        let corner = cx.theme().radius_tokens().sm;
        for (words, color) in &self.backgrounds {
            for mut row in rows(&layout, &self.text, words) {
                row.origin.x -= AROUND;
                row.size.width += AROUND * 2.;
                // Room between the backgrounds of two rows.
                row.origin.y += px(1.);
                row.size.height -= px(2.);
                window.paint_quad(fill(row, *color).corner_radii(corner));
            }
        }
        let text = &self.text;
        let id_of_state = id.expect("a line has an id");
        let (handle, copied) =
            window.with_element_state(id_of_state, |kept: Option<Selected>, window| {
                let kept = kept.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(text.clone(), cx);
                    let copied = Rc::new(RefCell::new(String::new()));
                    let copy = copied.clone();
                    handle.copy_with(move |_| copy.borrow().clone(), cx);
                    Selected {
                        copied,
                        _refresh: handle.refresh_window_on_change(window, cx),
                        handle,
                    }
                });
                ((kept.handle.clone(), kept.copied.clone()), kept)
            });
        // In the order of painting, because there can be several documents in the window.
        let place = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&handle, window, cx)
            .in_paint_order();
        handle.register(place, window, cx);
        let run = TextSelectionRun::new(text.clone(), layout.clone(), bounds);
        let selected = handle.update_runs(&[run], cx);
        let selected = selected.ranges().first().cloned().flatten();
        *copied.borrow_mut() = selected
            .as_ref()
            .map_or_else(String::new, |it| self.copied(it));
        if let Some(letters) = &selected {
            for row in rows(&layout, text, letters) {
                window.paint_quad(fill(row, selection(cx)));
            }
        }
        self.styled
            .paint(id, inspector, bounds, &mut (), &mut (), window, cx);
        for link in links {
            link.paint(window, cx);
        }
    }
}
