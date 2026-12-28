//! The rows of the start screens of Confluence: content and spaces, under headings.

use std::rc::Rc;

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, IntoElement, MouseButton, MouseDownEvent, Role,
    SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    wiki::{
        Kind, Life, Space,
        home::{Did, Drafted, Item, Mine, News, Popular},
    },
};

use super::{
    home::{DRAFTS, HomePage},
    links::{How, look_of},
    profile::{Tab, named},
    tree::letters,
};
use crate::{
    for_you::{WIDEST, when},
    shell::{ago, thousands},
    theme::{ActiveRoles, ring},
    ui::{name, person, section, star},
    window_tabs::opens::*,
};

/// Someone, by their account id and name.
type Someone = (Option<String>, Option<String>);

#[derive(Clone, PartialEq)]
pub enum Line {
    Heading(&'static str),
    /// Why there is nothing below a heading.
    Said(&'static str, SharedString),
    Content {
        /// The heading that it is under, because a page can be under several.
        part: &'static str,
        item: Rc<Item>,
        /// Such as "You changed this".
        what: SharedString,
        by: Option<Someone>,
        at: Option<DateTime<Utc>>,
    },
    Space(Rc<Space>),
    /// "Show all" of the part with this name, and how many those are.
    All(&'static str, usize),
}

impl Line {
    /// The same for the same thing, so a row can be found back after news.
    pub fn id(&self) -> SharedString {
        match self {
            Line::Heading(name) => format!("part-{name}"),
            Line::Said(name, _) => format!("said-{name}"),
            Line::Content { part, item, .. } => format!("{part}-{}", item.id),
            Line::Space(space) => format!("space-{}", space.id),
            Line::All(name, _) => format!("all-{name}"),
        }
        .into()
    }

    pub fn set_star(&mut self, on: bool) {
        match self {
            Line::Content { item, .. } => Rc::make_mut(item).starred = on,
            Line::Space(space) => Rc::make_mut(space).starred = Some(on),
            _ => {}
        }
    }

    pub fn can_open(&self) -> bool {
        !matches!(self, Line::Heading(_) | Line::Said(..))
    }

    pub fn mine(part: &'static str, it: &Mine) -> Line {
        let what = match it.did {
            Did::Opened => "You opened this",
            Did::Made => "You made this",
            Did::Changed => "You changed this",
            Did::Commented => "You commented on this",
            Did::Wrote if it.item.status == Life::Draft => "Not published yet",
            Did::Wrote => "Has changes that you didn't publish",
        };
        Line::Content {
            part,
            item: Rc::new(it.item.clone()),
            what: what.into(),
            by: None,
            at: Some(it.at),
        }
    }

    /// One in the list of drafts, with where it goes and how much there is.
    pub fn draft(part: &'static str, it: &Mine, about: Option<&Drafted>) -> Line {
        let is_new = is_new(it.item.id);
        let mut what = vec![match it.item.status {
            Life::Draft => "Not published yet".to_string(),
            _ => "Has changes that you didn't publish".into(),
        }];
        if let Some(about) = about {
            what.extend(match (&about.above, is_new) {
                _ if about.is_lost => {
                    Some("goes below the overview, because its place is gone".into())
                }
                (Some(above), _) => Some(format!("below {above}")),
                _ => None,
            });
            what.extend(about.words.map(|count| match count {
                1 => "1 word".into(),
                count => format!("{} words", thousands(count as u64)),
            }));
        }
        Line::Content {
            part,
            item: Rc::new(it.item.clone()),
            what: what.join(" · ").into(),
            by: None,
            at: Some(it.at),
        }
    }

    pub fn news(part: &'static str, it: &News) -> Line {
        let who = it.name.as_deref().unwrap_or("Someone");
        let did = match it.did {
            Did::Commented => "commented on this",
            Did::Made if it.item.kind == Kind::Blog => "posted this",
            Did::Made => "made this",
            Did::Opened | Did::Changed | Did::Wrote => "changed this",
        };
        Line::Content {
            part,
            item: Rc::new(it.item.clone()),
            what: format!("{who} {did}").into(),
            by: Some((it.by.clone(), it.name.clone())),
            at: Some(it.at),
        }
    }

    pub fn popular(part: &'static str, it: &Popular) -> Line {
        let count = |count: u64, one: &str| match count {
            0 => None,
            1 => Some(format!("1 {one}")),
            count => Some(format!("{} {one}s", thousands(count))),
        };
        let counts = [count(it.comments, "comment"), count(it.likes, "like")];
        let counts: Vec<String> = counts.into_iter().flatten().collect();
        Line::Content {
            part,
            item: Rc::new(it.item.clone()),
            what: counts.join(", ").into(),
            by: None,
            at: None,
        }
    }

    pub fn plain(part: &'static str, item: &Item, at: Option<DateTime<Utc>>) -> Line {
        let kind = look_of(item.kind, item.live).1;
        Line::Content {
            part,
            item: Rc::new(item.clone()),
            what: match at {
                Some(_) => "Updated".into(),
                None => kind.into(),
            },
            by: None,
            at,
        }
    }
}

pub fn title_of(item: &Item) -> SharedString {
    match item.title.trim() {
        "" => "Untitled".into(),
        title => title.to_string().into(),
    }
}

impl HomePage {
    /// The part of a row that opens it.
    fn pressed(
        &self,
        line: &Line,
        label: String,
        cx: &mut Context<Self>,
    ) -> impl ParentElement + Styled + IntoElement + use<> {
        let id = line.id();
        let is_here = self.here.as_ref() == Some(&id);
        let has_ring = self.has_ring && is_here;
        let roles = cx.roles();
        let (hover, down) = (roles.hover, roles.pressed);
        let (opened, pointed) = (line.clone(), line.clone());
        let below = self.below.clone();
        h_flex()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .flex_1()
            .min_w_0()
            .min_h_8()
            .px_2()
            .gap_3()
            .rounded(cx.theme().radius)
            .text_sm()
            .cursor_pointer()
            .hover(move |it| it.bg(hover))
            .active(move |it| it.bg(down))
            .when(has_ring, |it| {
                // The shadow fills what is see-through, so it needs a background.
                it.aria_active_descendant()
                    .bg(roles.page)
                    .shadow(vec![ring(roles.accent_text, 2.)])
            })
            .when(is_here, |it| {
                it.on_prepaint(move |bounds, _, _| {
                    below.set(bounds.bottom_left() + point(px(24.), px(0.)));
                })
            })
            .on_open(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.open(&opened, How::of(click.modifiers(), cx), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &MouseDownEvent, window, cx| {
                    this.open_menu(&pointed, press.position, window, cx);
                }),
            )
            .test_support()
    }

    pub(super) fn draw_line(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(line) = self.lines.get(at).cloned() else {
            return div().into_any_element();
        };
        let muted = cx.roles().text_muted;
        // Room for the ring around a row.
        let row = h_flex().w_full().max_w(WIDEST).px_2().py_px().gap_1();
        match &line {
            Line::Heading(name) => {
                let heading = section(*name, cx).id(line.id()).role(Role::Heading);
                row.px_4()
                    .pb_1()
                    .pt(if at == 0 { px(4.) } else { px(20.) })
                    .child(heading.aria_label(*name).test_support())
            }
            Line::Said(_, text) => row.px_4().pb_1().text_sm().text_color(muted).child(
                div()
                    .id(line.id())
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .test_support()
                    .child(text.clone()),
            ),
            Line::All(part, count) => {
                let label = match self.unfolded.contains(part) {
                    true => "Show fewer".to_string(),
                    false => format!("Show all {}", thousands(*count as u64)),
                };
                let text = div()
                    .text_color(cx.roles().accent_text)
                    .child(label.clone());
                let pressed = self.pressed(&line, format!("{label}: {part}"), cx);
                row.child(pressed.child(text))
            }
            Line::Space(space) => {
                let title = SharedString::from(space.name.clone());
                let icon = Icon::new(IconName::BookOpen).small().text_color(muted);
                let pressed = self.pressed(&line, format!("{title}, space"), cx);
                let pressed = pressed
                    .child(h_flex().w_5().flex_shrink_0().justify_center().child(icon))
                    .child(div().flex_1().min_w_0().child(name("name", title.clone())));
                let is_starred = space.starred == Some(true);
                let star = star(
                    format!("star-space-{}", space.id).into(),
                    "space",
                    &title,
                    is_starred,
                    cx,
                );
                let id = space.id;
                let star = star
                    .tab_stop(self.here == Some(line.id()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.star_space(id, !is_starred, cx);
                    }));
                row.child(pressed).child(star)
            }
            Line::Content {
                part,
                item,
                what,
                by,
                at,
            } => self.content(row, &line, (*part, item, what, by.as_ref(), *at), cx),
        }
        .into_any_element()
    }

    fn content(
        &self,
        row: Div,
        line: &Line,
        (part, item, what, by, at): (
            &'static str,
            &Rc<Item>,
            &SharedString,
            Option<&Someone>,
            Option<DateTime<Utc>>,
        ),
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.roles().text_muted;
        let title = title_of(item);
        let (icon, kind) = look_of(item.kind, item.live);
        let state = match item.status {
            _ if item.is_gone => Some("Page is gone"),
            Life::Draft => Some("Draft"),
            Life::Archived => Some("Archived"),
            Life::Trashed => Some("In the trash"),
            Life::Current => None,
        };
        let mut label = format!("{title}, {kind}");
        for more in [state, Some(what), item.space.as_deref()]
            .into_iter()
            .flatten()
        {
            // Under "Starred" the kind is what there is to say.
            if more != kind {
                label += &format!(", {more}");
            }
        }
        if let Some(at) = at {
            label += &format!(", {}", ago(at, Utc::now()));
        }
        let icon = match item.emoji.as_deref().and_then(letters) {
            Some(emoji) => div().child(emoji).into_any_element(),
            None => Icon::new(icon).small().text_color(muted).into_any_element(),
        };
        let chip = state.map(|state| {
            div()
                .flex_shrink_0()
                .px_1()
                .rounded(cx.theme().radius_tokens().sm)
                .bg(cx.roles().sunken)
                .text_xs()
                .text_color(muted)
                .child(state)
        });
        let who = by.map(|(id, name)| {
            let name = name.clone().map(SharedString::from);
            let shown = name.clone().unwrap_or_else(|| "Someone".into());
            let picture = person(name, cx).of(id.clone()).tiny();
            div()
                .flex_shrink_0()
                .child(named("by", id.as_deref(), &shown, Tab::Not, picture, cx))
        });
        // The name of a space can be long, and then the rest wouldn't show.
        let about = match &item.space {
            Some(space) => format!("{what} · {space}"),
            None => what.to_string(),
        };
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().min_w_0().child(name("title", title.clone())))
                    .children(chip),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .text_xs()
                    .text_color(muted)
                    .children(who)
                    .child(div().min_w_0().child(name("about", about))),
            );
        let time = at.map(|at| {
            // As wide in each row, so they line up.
            let end = h_flex().flex_shrink_0().w(px(80.)).justify_end();
            end.child(when(at, cx))
        });
        let pressed = self
            .pressed(line, label, cx)
            .py_1()
            .child(h_flex().w_5().flex_shrink_0().justify_center().child(icon))
            .child(text)
            .children(time);
        let more = (part == DRAFTS).then(|| {
            let line = line.clone();
            Button::new(SharedString::from(format!("draft-more-{}", item.id)))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .tooltip("More actions")
                .accessibility_label(format!("More actions for {title}"))
                .tab_stop(self.here == Some(line.id()))
                .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    let at = match click.is_keyboard() {
                        true => this.below.get(),
                        false => click.position(),
                    };
                    this.open_menu(&line, at, window, cx);
                }))
        });
        let star = (part == super::home::STARRED).then(|| {
            let (id, is_starred, kind) = (item.id, item.starred, kind.to_lowercase());
            let star = star(format!("star-{id}").into(), &kind, &title, is_starred, cx);
            star.tab_stop(self.here == Some(line.id()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.star_content(id, !is_starred, cx);
                }))
        });
        row.child(pressed).children(more).children(star)
    }
}

/// The heading of a day in a list that has the last one first.
pub fn by_day(
    all: impl Iterator<Item = (Option<DateTime<Utc>>, Line)>,
    now: DateTime<Utc>,
    lines: &mut Vec<Line>,
) {
    let mut last = None;
    for (at, line) in all {
        let heading = at.map_or("Longer ago", |at| crate::for_you::day_of(at, now));
        if last != Some(heading) {
            lines.push(Line::Heading(heading));
            last = Some(heading);
        }
        lines.push(line);
    }
}

/// Whether the title has every word that someone typed.
pub fn fits(item: &Item, words: &[String]) -> bool {
    let title = jirst_core::search::fold(&title_of(item));
    words.iter().all(|it| title.contains(it.as_str()))
}
