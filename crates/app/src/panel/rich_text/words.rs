//! One piece of text on screen: words in their own style, links, and selecting with the mouse.

use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Bounds, CursorStyle, Div, Element, ElementId, Entity, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    MouseButton, Pixels, Point, Role, SharedString, Stateful, StrikethroughStyle, StyledText,
    Subscription, TextAlign, TextLayout, UnderlineStyle, Window, WrappedLineLayout,
    base::{
        A11yDisabledExt, TestSupportExt, TextSelection, TextSelectionHandle,
        TextSelectionRegistration, TextSelectionRun,
    },
    component::{ActiveTheme, WindowExt, tooltip::Tooltip},
    div, fill,
    prelude::*,
    px, size,
};
use jirst_core::{
    adf::{Align, Changed, Inline, Marks, Media, is_safe_link},
    wiki::links::is_honest,
};

use super::{
    Beside, BesideFn, Open, OpenFn, address,
    caret::caret_bounds,
    cut,
    reader::{Drawn, Reader},
};
use crate::{
    theme::{ActiveRoles, chosen_background, chosen_text, mono, selection},
    wiki::{
        links::{LinkMenu, OpenAtSide, OpenBehind},
        profile::card,
    },
};

/// How far the background of a mention, a label or code reaches past its letters. It takes no room.
pub const AROUND: Pixels = px(2.);

/// Between the number of a line of code and the line.
pub(super) const NUMBER_GAP: Pixels = px(12.);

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
    if let Some(change) = marks.change {
        changed(&mut look, change, cx);
    }
    look
}

/// How words with a comment look.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Commented {
    /// As the others: it is solved, or someone doesn't want to see them.
    #[default]
    Not,
    Shown,
    /// Someone reads this one.
    Open,
}

fn tint(how: Commented, cx: &App) -> Hsla {
    match how {
        Commented::Open => cx.roles().comment_open,
        _ => cx.roles().comment_tint,
    }
}

/// Words that came or went between two versions. Besides their colour they have a line below or
/// through them, whatever else they look like.
fn changed(look: &mut Look, change: Changed, cx: &App) {
    let roles = cx.roles();
    match change {
        Changed::Added => {
            look.background = Some(roles.success_tint);
            look.style.underline = Some(UnderlineStyle {
                thickness: px(2.),
                color: Some(roles.success),
                wavy: false,
            });
        }
        Changed::Removed => {
            look.background = Some(roles.danger_tint);
            look.style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(roles.danger),
            });
        }
    }
}

/// Marks words that have a comment. The line says so too, because the colour is pale.
fn commented(look: &mut Look, how: Commented, cx: &App) {
    let roles = cx.roles();
    look.background = Some(tint(how, cx));
    look.style.underline = Some(UnderlineStyle {
        thickness: match how {
            // The two backgrounds are close in dark.
            Commented::Open => px(3.),
            _ => px(2.),
        },
        color: Some(roles.comment),
        wavy: false,
    });
}

/// Makes words look like a link.
pub fn link(look: &mut Look, cx: &App) {
    let roles = cx.roles();
    look.style.color = Some(roles.accent_text);
    look.style.underline = Some(UnderlineStyle {
        thickness: px(1.),
        color: Some(roles.line_input),
        wavy: false,
    });
}

/// A link to a page that doesn't exist yet. The wave says so too, for who doesn't see red.
pub fn missing(look: &mut Look, cx: &App) {
    let roles = cx.roles();
    look.style.color = Some(roles.danger);
    look.style.underline = Some(UnderlineStyle {
        thickness: px(1.),
        color: Some(roles.danger),
        wavy: true,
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
            // The name of the file says more than what someone wrote for who can't see it.
            let file = media.file.as_ref().and_then(|it| it.name.clone());
            let name = file.or_else(|| media.name.clone());
            name.unwrap_or_else(|| "Attachment".into())
        }
        Inline::Placeholder(text) => text.clone(),
        Inline::Macro(_) | Inline::Unknown { .. } => {
            link(&mut look, cx);
            look.style.color = Some(roles.text_muted);
            match inline {
                Inline::Macro(it) => {
                    let name = super::macro_name(it);
                    match it.anchor() {
                        Some(anchor) => name.map(|name| format!("{name}: {anchor}")),
                        None => name,
                    }
                }
                Inline::Unknown { kind, .. } => Some(super::cannot_show(kind)),
                _ => None,
            }
            .unwrap_or_else(|| super::cannot_show("inlineExtension"))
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
    /// The page isn't there yet.
    is_missing: bool,
}

#[derive(Default)]
pub struct Words {
    text: String,
    looks: Vec<(Range<usize>, Look)>,
    links: Vec<LinkTo>,
    /// Where a tab is. It is drawn as [`TAB`], and copied as a tab.
    tabs: Vec<usize>,
    /// The first letter of each part of the line that it was made from.
    starts: Vec<usize>,
    /// Which of them have a comment that shows, with the ids of those.
    commented: Vec<(Range<usize>, Vec<String>)>,
    about: Option<String>,
}

pub(super) const TAB: &str = "    ";

/// These letters as they are in Jira.
fn with_tabs(text: &str, tabs: &[usize], letters: &Range<usize>) -> String {
    let mut copied = String::new();
    let mut from = letters.start;
    for tab in tabs {
        if (from..letters.end).contains(tab) {
            copied += &text[from..*tab];
            copied.push('\t');
            from = (tab + TAB.len()).min(letters.end);
        }
    }
    copied + &text[from..letters.end]
}

fn escaped(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}

/// What only a page shows about its words.
pub struct Extra<'a> {
    /// How words with this comment look, by its id.
    pub comments: &'a dyn Fn(&str) -> Commented,
    /// Whether this address is that of a page that doesn't exist yet.
    pub is_missing: &'a dyn Fn(&str) -> bool,
    /// Dates before this day are red.
    pub late_before: Option<NaiveDate>,
    /// Whether a mention goes to the profile of that person.
    pub has_profiles: bool,
}

impl Words {
    pub fn new(inlines: &[Inline], extra: &Extra, cx: &App) -> Words {
        let mut words = Words::default();
        // A line break at the end only holds the last line open, as in a browser.
        let inlines = inlines.strip_suffix(&[Inline::Break]).unwrap_or(inlines);
        for inline in inlines {
            words.starts.push(words.text.len());
            let mut marked = Vec::new();
            let (text, look, open) = match inline {
                Inline::Break => {
                    words.text.push('\n');
                    continue;
                }
                Inline::Text { text, marks: set } => {
                    let small = raised_or_lowered(text, set);
                    let link = set.link.as_deref().and_then(Open::link);
                    let mut look = marks(set, cx);
                    if set.link.as_deref().is_some_and(extra.is_missing) {
                        missing(&mut look, cx);
                    }
                    let looks = set.comments.iter().map(|id| (id, (extra.comments)(id)));
                    let shown: Vec<_> = looks.filter(|it| it.1 != Commented::Not).collect();
                    let how = shown.iter().map(|it| it.1).max();
                    let comments = how.map(|how| {
                        let ids: Vec<_> = shown.iter().map(|it| it.0.clone()).collect();
                        commented(&mut look, how, cx);
                        marked = ids.clone();
                        // It has to be read on this background, whatever was chosen.
                        let tint = Some(tint(how, cx));
                        let colour = set.colour.as_deref().filter(|_| link.is_none());
                        if let Some(colour) = colour.and_then(|it| chosen_text(it, tint, cx)) {
                            look.style.color = Some(colour);
                        }
                        Open::Comments(ids)
                    });
                    let text = small.unwrap_or_else(|| text.clone());
                    // The comments of a link are in the list of comments too.
                    (text, look, link.or(comments))
                }
                // Only a place to go to.
                Inline::Macro(it) if it.anchor().is_some() => continue,
                _ => {
                    let Some((text, mut look)) = special(inline, cx) else {
                        continue;
                    };
                    let late = extra.late_before;
                    if matches!(inline, Inline::Date(date) if late.is_some_and(|it| *date < it)) {
                        look.style.color = Some(cx.roles().danger);
                        look.background = Some(cx.roles().danger_tint);
                    }
                    if matches!(inline, Inline::Link { url } if (extra.is_missing)(url)) {
                        missing(&mut look, cx);
                    }
                    let open = match inline {
                        Inline::Link { url }
                        | Inline::Media(Media {
                            media_id: None,
                            url: Some(url),
                            ..
                        }) => Open::link(url),
                        Inline::Media(media) => Some(Open::Media(Box::new(media.clone()))),
                        Inline::Macro(_) | Inline::Unknown { .. } => Some(Open::Browser(None)),
                        // Such as "all" and "here", which are nobody.
                        Inline::Mention { id, .. } if matches!(&**id, "" | "all" | "here") => None,
                        Inline::Mention { id, .. } if extra.has_profiles => {
                            Some(Open::Person(id.clone().into()))
                        }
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
            let start = words.text.len();
            let link = match inline {
                Inline::Text { marks, .. } => marks.link.as_ref(),
                Inline::Link { url } => Some(url),
                _ => None,
            };
            let leads = open.is_some();
            words.push(&text, look, open);
            if let Some(last) = words.links.last_mut().filter(|_| leads) {
                last.is_missing |= link.is_some_and(|it| (extra.is_missing)(it));
            }
            if !marked.is_empty() {
                words.commented.push((start..words.text.len(), marked));
            }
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

    /// What a link belongs to, for a screen reader.
    pub fn about(mut self, name: &str) -> Words {
        self.about = Some(name.into());
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    #[cfg(test)]
    pub fn colour_of_first(&self) -> Option<Hsla> {
        self.looks.first()?.1.style.color
    }

    /// The first letter of this part of the line.
    pub fn start_of(&self, part: usize) -> usize {
        self.starts.get(part).copied().unwrap_or(self.text.len())
    }

    /// These letters to copy, as text and as HTML.
    pub fn part(&self, letters: &Range<usize>) -> (String, String) {
        let mut html = String::new();
        let mut end = letters.start;
        let within = |it: &Range<usize>| it.start.max(letters.start)..it.end.min(letters.end);
        for (words, look) in &self.looks {
            let words = within(words);
            if words.is_empty() {
                continue;
            }
            // Line breaks have no look.
            html += &escaped(&with_tabs(&self.text, &self.tabs, &(end..words.start)));
            end = words.end;
            let link = self.links.iter().find_map(|link| match &link.open {
                Open::Link(url) if link.words.contains(&words.start) => Some(url),
                _ => None,
            });
            let style = &look.style;
            let tags = [
                ("b", style.font_weight.is_some()),
                ("i", style.font_style.is_some()),
                (
                    "u",
                    style.underline.is_some() && !self.is_pressed(words.start),
                ),
                ("s", style.strikethrough.is_some()),
                ("code", look.mono),
            ];
            let tags: Vec<_> = tags.into_iter().filter(|it| it.1).map(|it| it.0).collect();
            let open: String = tags.iter().map(|tag| format!("<{tag}>")).collect();
            let close: String = tags.iter().rev().map(|it| format!("</{it}>")).collect();
            let text = escaped(&with_tabs(&self.text, &self.tabs, &words));
            let text = format!("{open}{text}{close}");
            html += &match link {
                Some(url) => format!("<a href=\"{}\">{text}</a>", escaped(url)),
                None => text,
            };
        }
        html += &escaped(&with_tabs(&self.text, &self.tabs, &(end..letters.end)));
        (with_tabs(&self.text, &self.tabs, letters), html)
    }

    fn is_pressed(&self, letter: usize) -> bool {
        self.links.iter().any(|link| link.words.contains(&letter))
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
            _ => self.links.push(LinkTo {
                words,
                open,
                is_missing: false,
            }),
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
    commented: Vec<(Range<usize>, Vec<String>)>,
    about: Option<String>,
    tabs: Vec<usize>,
    open: Rc<OpenFn>,
    beside: Option<Rc<BesideFn>>,
    align: Align,
    page: Option<OnPage>,
    /// Text in a macro, that nothing around it says to a screen reader.
    is_spoken: bool,
}

/// What a line on a page has to do more.
pub(super) struct OnPage {
    pub reader: Entity<Reader>,
    /// The id of the block, and which line of it.
    pub at: (u64, usize),
    /// The page scrolls to this letter.
    pub goal: Option<usize>,
    /// With a number in front of each line.
    pub numbered: bool,
    /// A screen reader doesn't get it from what is around it.
    pub is_spoken: bool,
    /// The day in it is red, and that is said too.
    pub is_late: bool,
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
            commented: words.commented,
            about: words.about,
            tabs: words.tabs,
            text,
            open,
            beside: None,
            align: Align::Start,
            page: None,
            is_spoken: false,
        }
    }

    pub(super) fn spoken(mut self, is_spoken: bool) -> Line {
        self.is_spoken = is_spoken;
        self
    }

    pub(super) fn beside(mut self, open: Option<Rc<BesideFn>>) -> Line {
        self.beside = open;
        self
    }

    /// The box around it has to align its text in the same way.
    pub fn align(mut self, align: Align) -> Line {
        self.align = align;
        self
    }

    pub(super) fn on_page(mut self, page: OnPage) -> Line {
        self.page = Some(page);
        self
    }

    /// With a number in front of each line. The box around it keeps room for them.
    pub(super) fn numbered(mut self) -> Line {
        if let Some(page) = &mut self.page {
            page.numbered = true;
        }
        self
    }

    pub(super) fn late(mut self, is_late: bool) -> Line {
        if let Some(page) = &mut self.page {
            page.is_late = is_late;
        }
        self
    }

    fn rows(&self, letters: &Range<usize>) -> Vec<Bounds<Pixels>> {
        rows(self.styled.layout(), &self.text, letters, self.align)
    }

    /// The numbers of the lines, in the room before them.
    fn paint_numbers(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let layout = self.styled.layout();
        let height = layout.line_height();
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let mut top = bounds.top();
        for (index, line) in layout.line_layouts().iter().enumerate() {
            let next = top + height * (line.wrap_boundaries.len() + 1) as f32;
            let seen = window.content_mask().bounds;
            if next >= seen.top() && top <= seen.bottom() {
                let number = SharedString::from((index + 1).to_string());
                let mut run = style.to_run(number.len());
                run.color = cx.roles().text_muted;
                let number = window.text_system().shape_line(number, size, &[run], None);
                let at = gpui_kit::point(bounds.left() - NUMBER_GAP - number.width, top);
                let _ = number.paint(at, height, TextAlign::Left, None, window, cx);
            }
            top = next;
        }
    }

    /// Selecting on a page: all of it is one text for the window.
    fn paint_on_page(
        &self,
        page: &OnPage,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let reader = page.reader.read(cx);
        let selected = reader.selected_in(page.at, &self.text);
        let run = TextSelectionRun::new(self.text.clone(), layout.clone(), bounds);
        let seen = bounds.intersect(&window.content_mask().bounds);
        let caret = reader.caret_in(page.at, window);
        let caret = caret.and_then(|letter| self.caret(letter));
        reader.draws(Drawn {
            at: page.at,
            run,
            layout,
            align: self.align,
            seen,
        });
        for row in selected.iter().flat_map(|letters| self.rows(letters)) {
            window.paint_quad(fill(row, selection(cx)));
        }
        if let Some(caret) = caret {
            window.paint_quad(fill(caret, cx.roles().text));
        }
    }

    fn caret(&self, letter: usize) -> Option<Bounds<Pixels>> {
        let layout = self.styled.layout();
        caret_bounds(&text_rows(layout, self.align), letter, layout.line_height())
    }

    fn link_targets(&self, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let mut targets = Vec::new();
        for (index, link) in self.links.iter().enumerate() {
            let words = SharedString::from(&self.text[link.words.clone()]);
            let (role, label) = match &link.open {
                Open::Comments(_) => (Role::Button, format!("Comment on: {words}").into()),
                Open::Person(_) => (Role::Link, format!("{words}, profile").into()),
                _ if link.is_missing => {
                    let label = format!("{words}: this page doesn't exist yet");
                    (Role::Link, label.into())
                }
                _ => match &self.about {
                    Some(about) => (Role::Link, format!("{words}: {about}").into()),
                    None => (Role::Link, words.clone()),
                },
            };
            for (row, bounds) in self.rows(&link.words).into_iter().enumerate() {
                let (open, to) = (self.open.clone(), link.open.clone().checked(&words));
                let beside = self.beside.clone().filter(|_| to.is_link());
                let pressed = (beside.clone(), to.clone());
                let id = ElementId::from((ElementId::from(("link", index)), row.to_string()));
                let card = match &link.open {
                    Open::Person(id) => card(id, words.trim_start_matches('@'), cx),
                    _ => None,
                };
                let hint = link.open.hint(&words);
                let hint = hint.filter(|_| !window.has_active_dialog(cx));
                let mut target = div()
                    .id(id)
                    .size_full()
                    .cursor_pointer()
                    .on_click(move |event, window, cx| {
                        // The end of selecting text isn't a press.
                        cx.stop_propagation();
                        if !event.is_keyboard() && TextSelection::has_selection(window, cx) {
                            return;
                        }
                        let keys = event.modifiers();
                        let how = match (keys.alt, keys.secondary(cx)) {
                            (true, _) => Some(Beside::Side),
                            (_, true) => Some(Beside::Behind),
                            _ => None,
                        };
                        match how.zip(pressed.0.as_ref()) {
                            Some((how, beside)) => beside(&pressed.1, how, window, cx),
                            None => open(&pressed.1, window, cx),
                        }
                    })
                    .when_some(beside, |target, beside| {
                        with_other_ways(target, move || bounds.bottom_left(), &to, beside)
                    })
                    // One stop for the keyboard, also when the link goes on in the next row.
                    .when(row == 0, |target| {
                        let ring = cx.roles().accent_text;
                        target
                            .role(role)
                            .aria_label(label.clone())
                            .tab_index(0)
                            .focus_visible(|style| style.border_1().border_color(ring))
                    })
                    // It would be above the question that a press opens.
                    .when_some(hint, |target, hint| {
                        target
                            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                    })
                    .when_some(card, |target, card| target.hoverable_tooltip(card))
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

/// The menu of a link and the keys that open it elsewhere. `place` is where the menu comes.
pub fn with_other_ways(
    target: Stateful<Div>,
    place: impl Fn() -> gpui_kit::Point<Pixels> + 'static,
    to: &Open,
    beside: Rc<BesideFn>,
) -> Stateful<Div> {
    let target = with_menu_at_pointer(target, to, beside.clone());
    with_keys_elsewhere(target, place, to, beside)
}

/// Only the menu that comes with the right mouse button.
pub fn with_menu_at_pointer<E: InteractiveElement>(
    target: E,
    to: &Open,
    beside: Rc<BesideFn>,
) -> E {
    let to = to.clone();
    target.on_mouse_down(MouseButton::Right, move |event, window, cx| {
        cx.stop_propagation();
        beside(&to, Beside::Menu(event.position), window, cx);
    })
}

/// Only the keys, for a list that has the keyboard in the place of its rows.
pub fn with_keys_elsewhere(
    target: Stateful<Div>,
    place: impl Fn() -> gpui_kit::Point<Pixels> + 'static,
    to: &Open,
    beside: Rc<BesideFn>,
) -> Stateful<Div> {
    let open = |how: Beside| {
        let (beside, to) = (beside.clone(), to.clone());
        move |window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            beside(&to, how, window, cx);
        }
    };
    let (side, behind) = (open(Beside::Side), open(Beside::Behind));
    let (menu, menu_to) = (beside.clone(), to.clone());
    target
        .on_action(move |_: &OpenAtSide, window, cx| side(window, cx))
        .on_action(move |_: &OpenBehind, window, cx| behind(window, cx))
        .on_action(move |_: &LinkMenu, window, cx| {
            cx.stop_propagation();
            menu(&menu_to, Beside::Menu(place()), window, cx);
        })
}

impl Open {
    fn is_link(&self) -> bool {
        matches!(self, Open::Link(_) | Open::FalseLink(_))
    }

    /// Whether these words tell the truth about a link.
    fn checked(self, words: &str) -> Open {
        match self {
            Open::Link(url) if !is_honest(words, &url) => Open::FalseLink(url),
            open => open,
        }
    }

    fn link(url: &str) -> Option<Open> {
        is_safe_link(url).then(|| Open::Link(url.to_string().into()))
    }

    /// Where it goes, when the words don't say so.
    pub(super) fn hint(&self, words: &str) -> Option<SharedString> {
        match self {
            Open::Link(url) | Open::FalseLink(url) => {
                Some(address(url)).filter(|address| **address != *words)
            }
            Open::Browser(_) => Some("Open in browser".into()),
            Open::Comments(_) => Some("Show comment".into()),
            _ => None,
        }
    }
}

/// Where these letters are, one box for every row they are on. Without the spaces at the end of a row
/// that goes on in the next.
fn rows(
    layout: &TextLayout,
    all: &str,
    letters: &Range<usize>,
    align: Align,
) -> Vec<Bounds<Pixels>> {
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
                let width = text.x_for_index(end) - text.x_for_index(start);
                let left = bounds.left() + shift(align, bounds.size.width, width);
                let left = left + x(first) - text.x_for_index(start);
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

/// One row of a text as it was drawn.
pub(super) struct Row {
    pub letters: Range<usize>,
    pub top: Pixels,
    /// Whether the line ends here. Otherwise it goes on in the next row.
    pub is_last: bool,
    left: Pixels,
    line: Arc<WrappedLineLayout>,
    line_start: usize,
}

impl Row {
    /// How far its first letter is from the start of the line.
    fn before(&self) -> Pixels {
        let start = self.letters.start - self.line_start;
        self.line.unwrapped_layout.x_for_index(start)
    }

    pub fn x_of(&self, letter: usize) -> Pixels {
        let letter = letter.saturating_sub(self.line_start);
        self.left + self.line.unwrapped_layout.x_for_index(letter) - self.before()
    }

    pub fn letter_at(&self, x: Pixels) -> usize {
        let text = &self.line.unwrapped_layout;
        self.line_start + text.closest_index_for_x(x - self.left + self.before())
    }
}

/// All rows of a text, from the top.
pub(super) fn text_rows(layout: &TextLayout, align: Align) -> Vec<Row> {
    let bounds = layout.bounds();
    let mut all = Vec::new();
    let (mut top, mut line_start) = (bounds.top(), 0);
    for line in layout.line_layouts() {
        let text = &line.unwrapped_layout;
        let ends = line.wrap_boundaries.iter();
        let ends = ends.map(|end| text.runs[end.run_ix].glyphs[end.glyph_ix].index);
        let mut start = 0;
        for end in ends.chain([line.len()]) {
            let width = text.x_for_index(end) - text.x_for_index(start);
            all.push(Row {
                letters: line_start + start..line_start + end,
                top,
                is_last: end == line.len(),
                left: bounds.left() + shift(align, bounds.size.width, width),
                line: line.clone(),
                line_start,
            });
            start = end;
            top += layout.line_height();
        }
        line_start += line.len() + 1;
    }
    all
}

/// How far a row is from the left edge.
fn shift(align: Align, room: Pixels, row: Pixels) -> Pixels {
    match align {
        Align::Center => (room - row) / 2.,
        Align::End => room - row,
        _ => px(0.),
    }
}

/// The letter that is nearest to this point.
pub(super) fn letter_at(layout: &TextLayout, align: Align, at: Point<Pixels>) -> usize {
    let bounds = layout.bounds();
    let mut top = bounds.top();
    let mut moved = px(0.);
    for line in layout.line_layouts() {
        let text = &line.unwrapped_layout;
        let ends = line.wrap_boundaries.iter();
        let ends = ends.map(|end| text.runs[end.run_ix].glyphs[end.glyph_ix].index);
        let mut start = 0;
        for end in ends.chain([line.len()]) {
            // Below the last row that one counts.
            if at.y >= top {
                let width = text.x_for_index(end) - text.x_for_index(start);
                moved = shift(align, bounds.size.width, width);
            }
            start = end;
            top += layout.line_height();
        }
    }
    let at = gpui_kit::point(at.x - moved, at.y);
    layout
        .index_for_position(at)
        .unwrap_or_else(|nearest| nearest)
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

    fn a11y_role(&self) -> Option<Role> {
        let is_spoken = self.page.as_ref().map_or(self.is_spoken, |it| it.is_spoken);
        is_spoken.then_some(Role::Label)
    }

    fn write_a11y_info(&self, node: &mut gpui_kit::accesskit::Node) {
        let is_late = self.page.as_ref().is_some_and(|page| page.is_late);
        let more = if is_late { " (overdue)" } else { "" };
        node.set_value(format!("{}{more}", self.text));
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
        if let Some((page, letter)) = self
            .page
            .as_ref()
            .zip(self.page.as_ref().and_then(|it| it.goal))
        {
            let row = self.rows(&(letter..self.text.len()));
            let top = row.first().map_or(bounds.top(), |row| row.top());
            page.reader.read(cx).found(top);
        }
        for (words, ids) in self.page.iter().flat_map(|_| &self.commented) {
            if let (Some(page), Some(row)) = (&self.page, self.rows(words).first()) {
                page.reader.read(cx).comments_are_at(ids, row.top());
            }
        }
        if let Some(page) = &self.page {
            let reader = page.reader.read(cx);
            let view = window.content_mask().bounds;
            let selected = reader.selected_in(page.at, &self.text);
            for row in selected.iter().flat_map(|letters| self.rows(letters)) {
                reader.selection_is_at(row, view);
            }
            if let Some(caret) = reader.caret_to_show(page.at)
                && let Some(bounds) = self.caret(caret)
            {
                window.request_autoscroll(reader.caret_came(bounds));
            }
        }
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
            for mut row in self.rows(words) {
                row.origin.x -= AROUND;
                row.size.width += AROUND * 2.;
                // Room between the backgrounds of two rows.
                row.origin.y += px(1.);
                row.size.height -= px(2.);
                window.paint_quad(fill(row, *color).corner_radii(corner));
            }
        }
        if let Some(page) = &self.page {
            self.paint_on_page(page, bounds, window, cx);
            if page.numbered {
                self.paint_numbers(bounds, window, cx);
            }
            self.styled
                .paint(id, inspector, bounds, &mut (), &mut (), window, cx);
            for link in links {
                link.paint(window, cx);
            }
            return;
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
            .map_or_else(String::new, |it| with_tabs(&self.text, &self.tabs, it));
        if let Some(letters) = &selected {
            for row in self.rows(letters) {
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
