//! Lists of content.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, Context, Div, FocusHandle, FontWeight, Point, Role, SharedString, Stateful, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    canvas,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Block, Inline, Marks},
    wiki::macros::{self, Entry, Happened, Listing, Pages, Row},
};

use super::{MacroView, Ready};
use crate::{
    panel::{
        date_text,
        rich_text::{Open, TextKind, marker, text_style, with_other_ways},
        time_text,
    },
    theme::ActiveRoles,
    ui::{self, clamped, person},
    wiki::{
        links::{How, look_of},
        profile::{Tab, named},
        tree::letters,
    },
};

/// A block of the page is drawn whole, so a very long list shows this much at first.
const FIRST: usize = 100;
const STEP: usize = 200;

/// What someone did with a list.
#[derive(Default)]
pub struct ListPart {
    /// So many rows more than at first.
    more: usize,
    /// The letter that someone goes to.
    goal: Rc<Cell<Option<&'static str>>>,
    /// Of the dashboard: only the starred spaces.
    is_starred: bool,
    /// The first row that "Show more" brings gets the keyboard, because the button can go.
    pub(super) first_new: Option<(usize, FocusHandle)>,
    /// It didn't get it yet.
    moves: Cell<bool>,
}

/// A link to the content of a row.
pub(super) fn title(row: &Row) -> Block {
    let emoji = row.emoji.as_deref().and_then(letters);
    let emoji = emoji.map(|it| Inline::Emoji(format!("{it} ")));
    let marks = Marks {
        link: (!row.address.is_empty()).then(|| row.address.clone()),
        ..Marks::default()
    };
    let text = match row.title.trim() {
        "" => "Untitled".into(),
        title => title.into(),
    };
    let title = Inline::Text { text, marks };
    Block::paragraph(emoji.into_iter().chain([title]).collect())
}

/// What a list says next to the title: "Updated by Kim, 3 Dec 2026, People".
fn about(row: &Row) -> Option<String> {
    let by = match (row.happened, &row.by) {
        (Some(what), Some(by)) => Some(format!("{} by {}", what.words(), by.words())),
        (Some(what), None) => Some(what.words().into()),
        (None, by) => by.as_ref().map(|by| by.words().into()),
    };
    let parts = [by, row.at.map(date_text), row.space.clone()];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    let text = parts.join(", ");
    let mut letters = text.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// What a row is about, as a small icon with its name.
fn kind(row: &Row, cx: &Context<MacroView>) -> AnyElement {
    let (icon, name) = match (&row.entry, row.happened) {
        (Entry::File(_), _) => (IconName::Paperclip, "File"),
        (Entry::Comment, _) | (_, Some(Happened::Commented)) => {
            (IconName::MessageSquare, "Comment")
        }
        _ => look_of(row.kind, row.live),
    };
    let icon = Icon::new(icon).size_3p5();
    h_flex()
        .id("kind")
        .role(Role::Image)
        .aria_label(name)
        .w(px(24.))
        .h(px(22.))
        .flex_shrink_0()
        .text_color(cx.roles().text_muted)
        .child(icon)
        .into_any_element()
}

impl MacroView {
    /// The title of a row, what the list says about it, and a part of its text.
    fn row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> Div {
        let muted = cx.roles().text_muted;
        let about = about(row).map(|text| {
            let exact = row.at.map(|at| SharedString::from(time_text(at)));
            div()
                .id(("row-about", at))
                .text_xs()
                .text_color(muted)
                .child(text)
                .when_some(exact, |it, exact| {
                    it.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(exact.clone()).build(window, cx)
                    })
                })
        });
        let title = self.text(("row-title", at), [title(row)].into());
        v_flex()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x_2()
                    .child(div().min_w_0().max_w_full().child(title))
                    .children(about),
            )
            .children(self.labels(row, cx))
            .children(self.preview(at, row, cx))
    }

    fn labels(&self, row: &Row, cx: &Context<Self>) -> Option<AnyElement> {
        if row.labels.is_empty() {
            return None;
        }
        let text = row.labels.join(", ");
        let line = h_flex()
            .id("row-labels")
            .role(Role::Group)
            .aria_label(format!("Labels {text}"))
            .gap_1()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(Icon::new(IconName::Tag).size_3().flex_shrink_0())
            .child(div().min_w_0().child(text));
        Some(line.into_any_element())
    }

    pub(super) fn preview(&self, at: usize, row: &Row, cx: &Context<Self>) -> Option<AnyElement> {
        let blocks = match &row.preview {
            // The list says that it isn't here yet.
            None => return None,
            Some(blocks) if blocks.is_empty() => return None,
            Some(blocks) => blocks,
        };
        let text = self.text(("row-preview", at), blocks.clone().into());
        let text = div().pt_0p5().text_color(cx.roles().text_muted).child(text);
        Some(text.into_any_element())
    }

    /// After "Show more", of a list with so many rows.
    fn goes_on_at(&mut self, count: usize, window: &Window, cx: &mut Context<Self>) {
        let has_keyboard = window.last_input_was_keyboard();
        self.list.moves.set(has_keyboard);
        self.list.first_new = has_keyboard.then(|| (count, cx.focus_handle().tab_stop(true)));
        cx.notify();
    }

    /// Tab goes on from here to the link in it.
    fn first_new(&self, at: usize, row: Stateful<Div>) -> Stateful<Div> {
        match &self.list.first_new {
            Some((first, focus)) if *first == at => row.track_focus(focus),
            _ => row,
        }
    }

    pub(super) fn draw_list(
        &mut self,
        of: &Rc<Ready>,
        pages: &Pages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_there = |it: &&(usize, FocusHandle)| it.0 < pages.rows.len();
        if let Some((_, focus)) = self.list.first_new.as_ref().filter(is_there)
            && !focus.is_focused(window)
            && self.list.moves.replace(false)
        {
            let focus = focus.clone();
            cx.defer_in(window, move |_, window, cx| focus.focus(window, cx));
        }
        let is_tree = matches!(pages.listing, Listing::Tree { .. });
        let spoken = spoken(pages);
        let most = FIRST + self.list.more;
        let rows = &pages.rows[..pages.rows.len().min(most)];
        let body = match pages.listing {
            _ if rows.is_empty() => self.note("nothing", pages.empty, cx),
            Listing::Tree { open, search, all } => {
                self.draw_tree(of, pages, open, (search, all), window, cx)
            }
            Listing::Headings(level) => self.with_headings(rows, level, cx),
            Listing::Posts => self.posts(rows, cx),
            Listing::ByPerson => self.by_person(rows, cx),
            Listing::Grid {
                columns,
                width,
                height,
            } => self.grid(rows, columns, (width, height), cx),
            Listing::Letters => self.letters(pages, rows, cx),
            Listing::Bullets | Listing::Updates | Listing::Narrow => {
                self.bullets(rows, pages.listing == Listing::Bullets, 0, cx)
            }
        };
        let heading = pages.title.as_ref().map(|it| {
            text_style(div(), TextKind::Heading(3), cx)
                .id("list-title")
                .role(Role::Heading)
                .aria_level(3_usize)
                .child(it.clone())
        });
        let tabs = self.dashboard_tabs(cx);
        let hidden = pages.rows.len().saturating_sub(most);
        let longer = (!is_tree && hidden > 0).then(|| {
            let count = hidden.min(STEP);
            Button::new("list-longer")
                .ghost()
                .small()
                .label(format!("Show {count} more"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.list.more += STEP;
                    this.goes_on_at(most, window, cx);
                }))
        });
        let count = pages.rows.len();
        let more = (pages.more && hidden == 0).then(|| self.more(count, cx));
        v_flex()
            .id("macro-list")
            .role(Role::Group)
            .aria_label(spoken)
            .test_support()
            .w_full()
            .gap_1()
            .children(heading)
            .children(tabs)
            .child(body)
            .children(longer.map(|it| h_flex().ml(px(-8.)).child(it)))
            .children(more)
            .children(pages.gaps.map(|it| self.note("gaps", it, cx)))
            .into_any_element()
    }

    /// There is more than the macro may show. Some lists can get longer, as in Confluence.
    pub(super) fn more(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        if let Some(longer) = macros::with_more(self.effective()) {
            let button = Button::new("list-more")
                .ghost()
                .small()
                .label("Show more")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show(Some(longer.clone()), cx);
                    this.list.more += STEP;
                    this.goes_on_at(count, window, cx);
                }));
            return h_flex().ml(px(-8.)).child(button).into_any_element();
        }
        h_flex()
            .gap_2()
            .child(self.note("more", "There are more than this list shows.", cx))
            .child(self.in_browser("the whole list"))
            .into_any_element()
    }

    /// All updates, or only those in starred spaces. Confluence also has those of people that you
    /// follow, but doesn't tell who they are.
    fn dashboard_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let starred = macros::of_starred_spaces(&self.one)?;
        let tab = |name: &'static str, is_starred: bool, to: Option<_>, cx: &mut Context<Self>| {
            let button = Button::new(name).ghost().xsmall().label(name);
            let on = self.list.is_starred == is_starred;
            ui::chosen(button, on, cx)
                .toggled(on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.list.is_starred = is_starred;
                    this.show(to.clone(), cx);
                }))
        };
        let row = h_flex()
            .id("dashboard-tabs")
            .role(Role::Group)
            .aria_label("Which updates")
            .gap_1()
            .child(tab("All updates", false, None, cx))
            .child(tab("Starred spaces", true, Some(starred), cx));
        Some(row.into_any_element())
    }

    /// `from` is the number of the first row, to keep their ids apart.
    fn bullets(
        &self,
        rows: &[Row],
        has_marks: bool,
        from: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.roles().text_muted;
        let lines = rows.iter().enumerate().map(|(at, row)| {
            // Deeper than this there is no room left for the titles.
            let level = row.level.min(8);
            let mark = match has_marks {
                true => div()
                    .w(px(24.))
                    .pr_2()
                    .flex_shrink_0()
                    .text_right()
                    .text_color(muted)
                    .child(marker(None, 0, row.level))
                    .into_any_element(),
                false => kind(row, cx),
            };
            let line = h_flex().id(("row", from + at));
            self.first_new(from + at, line)
                .test_support()
                .items_start()
                .pl(px(level as f32 * 24.))
                .child(mark)
                .child(self.row(from + at, row, cx))
        });
        let lines: Vec<_> = lines.collect();
        v_flex().gap_1().children(lines).into_any_element()
    }

    /// The first level as headings, with what is below each as a list.
    fn with_headings(&self, rows: &[Row], level: u8, cx: &mut Context<Self>) -> AnyElement {
        let mut all = v_flex().gap_2();
        let mut at = 0;
        while let Some(row) = rows.get(at) {
            let below = rows[at + 1..].iter().take_while(|it| it.level > 0).count();
            let heading = text_style(div(), TextKind::Heading(level), cx).id(("row-heading", at));
            let heading = self
                .first_new(at, heading)
                .role(Role::Heading)
                .aria_level(usize::from(level))
                .aria_label(row.title.clone());
            // The text in it has a size of its own, so the title is a line of a heading.
            let title = Block::Heading {
                level,
                text: match title(row) {
                    Block::Paragraph { text, .. } => text,
                    _ => Vec::new(),
                },
                look: Default::default(),
            };
            all = all
                .child(heading.child(self.text(("row-title", at), [title].into())))
                .children(self.preview(at, row, cx));
            if below > 0 {
                let mut rows = rows[at + 1..=at + below].to_vec();
                rows.iter_mut().for_each(|it| it.level -= 1);
                all = all.child(self.bullets(&rows, true, at + 1, cx));
            }
            at += 1 + below;
        }
        all.into_any_element()
    }

    fn posts(&self, rows: &[Row], cx: &mut Context<Self>) -> AnyElement {
        let line = cx.roles().line;
        let posts = rows.iter().enumerate().map(|(at, row)| {
            let title = Block::Heading {
                level: 2,
                text: match title(row) {
                    Block::Paragraph { text, .. } => text,
                    _ => Vec::new(),
                },
                look: Default::default(),
            };
            let by = row.by.as_ref().map(|it| {
                let icon = person(it.name.clone().map(Into::into), cx).of(Some(it.id.clone()));
                named("by", Some(&it.id), it.words(), Tab::Not, icon.tiny(), cx)
            });
            let about = h_flex()
                .gap_1p5()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .children(by)
                .children(about(row));
            let text = row.preview.clone().filter(|it| !it.is_empty());
            self.first_new(at, v_flex().id(("post", at)))
                .gap_1()
                .when(at > 0, |it| it.pt_3().border_t_1().border_color(line))
                .child(self.text(("row-title", at), [title].into()))
                .child(about)
                .children(self.labels(row, cx))
                .children(text.map(|it| self.text(("row-preview", at), it.into())))
        });
        let posts: Vec<_> = posts.collect();
        v_flex().gap_3().children(posts).into_any_element()
    }

    /// Those of one person that come after each other stand together.
    fn by_person(&self, rows: &[Row], cx: &mut Context<Self>) -> AnyElement {
        let mut all = v_flex().gap_3();
        let mut at = 0;
        while let Some(row) = rows.get(at) {
            let same = rows[at..].iter().take_while(|it| it.by == row.by).count();
            let name = row.by.as_ref().and_then(|it| it.name.clone());
            let icon = person(name.clone().map(Into::into), cx);
            let icon = icon.of(row.by.as_ref().map(|it| it.id.clone()));
            let mut own = rows[at..at + same].to_vec();
            // It stands above them.
            own.iter_mut().for_each(|it| it.by = None);
            let name = name.unwrap_or_else(|| "Someone".into());
            all = all.child(
                h_flex().items_start().gap_2().child(icon).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex().child(named(
                                ("person", at),
                                row.by.as_ref().map(|it| &*it.id),
                                &name,
                                Tab::Not,
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name.clone()),
                                cx,
                            )),
                        )
                        .child(self.bullets(&own, false, at, cx)),
                ),
            );
            at += same;
        }
        all.into_any_element()
    }

    fn grid(
        &self,
        rows: &[Row],
        columns: usize,
        (width, height): (u32, u32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const GAP: f32 = 8.;
        let roles = cx.roles();
        let radius = cx.theme().radius;
        let boxes = rows.iter().enumerate().map(|(at, row)| {
            let (open, beside) = (self.around.open.clone(), self.around.beside.clone());
            let to = Open::Link(row.address.clone().into());
            let menu_to = to.clone();
            let place = Rc::new(Cell::new(Point::default()));
            let below = place.clone();
            self.first_new(at, div().id(("box", at)))
                .on_prepaint(move |bounds, _, _| place.set(bounds.bottom_left()))
                .when_some(beside.clone(), |it, beside| {
                    with_other_ways(it, move || below.get(), &menu_to, beside)
                })
                .role(Role::Link)
                .aria_label(row.title.clone())
                .test_support()
                .tab_index(0)
                .flex()
                .items_center()
                .justify_center()
                .w(px(width as f32))
                .h(px(height as f32))
                .p_1()
                .overflow_hidden()
                .rounded(radius)
                .border_1()
                .border_color(roles.line)
                .bg(roles.raised)
                .text_xs()
                .text_center()
                .text_color(roles.accent_text)
                .cursor_pointer()
                .hover(|it| it.bg(roles.raised_hover))
                .focus_visible(|it| it.border_2().border_color(roles.accent_text))
                .child(clamped("box-title", row.title.clone(), 3))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    match (How::of(event.modifiers(), cx).beside(), &beside) {
                        (Some(how), Some(beside)) => beside(&to, how, window, cx),
                        _ => open(&to, window, cx),
                    }
                })
                // Tab scrolls to it.
                .a11y_disabled(false)
        });
        let boxes: Vec<_> = boxes.collect();
        let columns = columns.clamp(1, 100) as f32;
        h_flex()
            .flex_wrap()
            .gap(px(GAP))
            // They go on in the next row, and earlier when there is no room.
            .max_w(px(columns * (width as f32 + GAP) - GAP + 1.))
            .children(boxes)
            .into_any_element()
    }

    /// The letters with how many pages each has, and the pages below that.
    fn letters(&self, pages: &Pages, rows: &[Row], cx: &mut Context<Self>) -> AnyElement {
        let mut groups: Vec<(&'static str, usize, usize)> = Vec::new();
        for (at, row) in pages.rows.iter().enumerate() {
            let name = row.group.unwrap_or_default();
            match groups.last_mut() {
                Some(last) if last.0 == name => last.2 += 1,
                _ => groups.push((name, at, 1)),
            }
        }
        let muted = cx.roles().text_muted;
        let top = groups.iter().map(|(name, at, count)| {
            let (name, at) = (*name, *at);
            let pages = if *count == 1 { "page" } else { "pages" };
            Button::new(name)
                .ghost()
                .xsmall()
                .label(format!("{name} {count}"))
                .accessibility_label(format!("{name}, {count} {pages}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // It can be in the part that doesn't show yet.
                    this.list.more = this.list.more.max((at + STEP).saturating_sub(FIRST));
                    this.list.goal.set(Some(name));
                    cx.notify();
                }))
        });
        let top: Vec<_> = top.collect();
        let mut all = v_flex()
            .gap_2()
            .child(h_flex().flex_wrap().gap_1().children(top));
        for (name, at, count) in groups.into_iter().filter(|it| it.1 < rows.len()) {
            let end = (at + count).min(rows.len());
            let goal = self.list.goal.clone();
            // The page scrolls to it.
            let finds = canvas(
                move |bounds, window, _| {
                    if goal.get() == Some(name) {
                        goal.set(None);
                        window.request_autoscroll(bounds);
                    }
                },
                |_, _, _, _| (),
            );
            all = all
                .child(
                    text_style(div(), TextKind::Heading(3), cx)
                        .id(("letter", at))
                        .role(Role::Heading)
                        .aria_level(3_usize)
                        .relative()
                        .text_color(muted)
                        .child(finds.absolute().size_full())
                        .child(name),
                )
                .child(self.bullets(&rows[at..end], true, at, cx));
        }
        all.into_any_element()
    }
}

/// "Content with the label vat, 12 items".
pub(super) fn spoken(pages: &Pages) -> String {
    let count = match pages.rows.len() {
        0 => "empty".into(),
        1 => "1 item".into(),
        count => format!("{count} items"),
    };
    let more = if pages.more {
        ", and there are more"
    } else {
        ""
    };
    format!("{}, {count}{more}", pages.name)
}
