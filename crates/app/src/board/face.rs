//! What a card shows next to its summary, key and people, and the list of its linked work items.

use std::rc::Rc;

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Hsla, IntoElement, MouseButton, Pixels, Role,
    SharedString,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    canvas,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div, fill, point,
    prelude::*,
    relative, rems, size,
};
use jirst_core::{
    agents::{Session, State},
    board::{Cover, Face, dots},
    details::Shown,
    development::{Development, PullRequestState},
    facts::Facts,
    forms::May,
    model::WorkItem,
};

use super::{
    BoardArea, BoardEvent,
    card::{Act, browse_url, shown_key, summary, work_type},
};
use crate::{
    agents::{AGENT, name_of},
    panel::{date_text, day_text, due_text, links},
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory, WorkType, card_colour, name, section},
};

/// More labels, people or versions than this are "+9".
const VALUES: usize = 3;
/// A name and value longer than this together don't fit in a narrow column.
const LINE: usize = 30;
/// More linked work items than this are in the panel only.
const LINKS: usize = 10;

/// A linked work item in the list on a card.
#[derive(Clone)]
pub struct LinkedItem {
    /// The id of the link.
    pub link: String,
    /// In the words of the site, such as "is blocked by".
    pub relation: SharedString,
    pub id: Option<u64>,
    pub key: SharedString,
    pub summary: SharedString,
    pub work_type: WorkType,
    pub status: Option<(SharedString, StatusCategory)>,
    pub can_remove: bool,
}

/// What a card does with its linked work items.
#[derive(Clone)]
pub struct OnLinks {
    /// Opens or closes the list.
    pub toggle: Act<()>,
    pub open: Act<LinkedItem>,
    /// Gets the id of the link.
    pub unlink: Act<String>,
    /// Shows all of them.
    pub all: Act<()>,
}

/// "1 day" or "5 days".
pub fn counted(count: u32, one: &str, more: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { more })
}

pub fn days_text(days: u16) -> String {
    format!("{} in this column", counted(days.into(), "day", "days"))
}

fn links_text(count: u16) -> String {
    counted(count.into(), "linked work item", "linked work items")
}

/// The value on one line, how many more there are, and all of it.
fn value(value: &Shown) -> (String, usize, String) {
    let line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let list = |all: Vec<&str>| {
        let first = all.iter().take(VALUES).copied().collect::<Vec<_>>();
        let more = all.len().saturating_sub(VALUES);
        (first.join(", "), more, all.join(", "))
    };
    let one = |text: String| (line(&text), 0, text);
    match value {
        Shown::Text(text) => one(text.clone()),
        Shown::Number(number) => one(number.to_string()),
        Shown::Date(date) => one(day_text(*date)),
        Shown::Time(time) => one(date_text(*time)),
        Shown::Due(until) => one(due_text(*until, Utc::now())),
        Shown::Person(person) => one(person.name.clone()),
        Shown::People(all) => list(all.iter().map(|it| &*it.name).collect()),
        Shown::Tags(all) => list(all.iter().map(|it| &**it).collect()),
        Shown::Link(url) => one(url.clone()),
        Shown::WorkItem { summary, .. } => one(summary.clone()),
        Shown::Rich(_) | Shown::Unknown => one(String::new()),
    }
}

/// All of a value in words.
pub fn text(it: &Shown) -> String {
    value(it).2
}

type Words = Option<(IconName, String)>;

pub fn pull_requests(it: &Development) -> Words {
    let text = counted(it.pull_requests, "pull request", "pull requests");
    let (icon, text) = match it.state {
        Some(PullRequestState::Open) => (IconName::GitPullRequest, format!("{text}, open")),
        Some(PullRequestState::Merged) => (IconName::GitMerge, format!("{text}, merged")),
        Some(PullRequestState::Declined) => {
            (IconName::GitPullRequestClosed, format!("{text}, declined"))
        }
        None => (IconName::GitPullRequest, text),
    };
    (it.pull_requests > 0).then_some((icon, text))
}

pub fn commits(it: &Development) -> Words {
    let text = counted(it.commits, "commit", "commits");
    (it.commits > 0).then_some((IconName::GitCommitHorizontal, text))
}

pub fn branches(it: &Development) -> Words {
    let text = counted(it.branches, "branch", "branches");
    (it.branches > 0).then_some((IconName::GitBranch, text))
}

/// The icon and words of the furthest step. `None` when there is nothing to say.
fn development(it: &Development) -> Words {
    let furthest = pull_requests(it).or_else(|| commits(it));
    let (icon, mut text) = furthest.or_else(|| branches(it))?;
    if it.builds_failed == Some(true) {
        text += ". A build failed";
    }
    Some((icon, text))
}

/// The same for who can't see it.
pub fn in_words(face: &Face, cx: &App) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    all.extend(face.agent.as_ref().map(|it| agent_words(it, cx)));
    all.extend(face.flagged.then(|| "Flagged".into()));
    let fields = face.fields.iter();
    all.extend(fields.map(|(name, it)| format!("{name}: {}", value(it).2)));
    all.extend(face.days.filter(|days| *days > 0).map(days_text));
    all.extend(face.estimate.iter().map(|it| format!("Estimate: {it}")));
    all.extend((face.links > 0).then(|| links_text(face.links)));
    all.extend(
        face.development
            .as_ref()
            .and_then(|it| Some(development(it)?.1)),
    );
    all.extend(face.cover.as_ref().map(|cover| match cover {
        Cover::Colour(colour) => format!("Cover: {}", card_colour(*colour, cx).0),
        Cover::Picture { .. } => "Cover: a picture".into(),
    }));
    all
}

/// The fields that someone chose, each on one line.
pub fn fields(face: &Face, cx: &App) -> Option<Div> {
    let muted = cx.roles().text_muted;
    let lines = face.fields.iter().enumerate().map(|(at, (field, it))| {
        let (text, more, all) = value(it);
        let is_long = more > 0 || field.chars().count() + all.chars().count() > LINE;
        let all = SharedString::from(format!("{field}: {all}"));
        h_flex()
            .id(("field", at))
            .role(Role::Note)
            .aria_label(all.clone())
            .gap_1p5()
            .text_xs()
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.45))
                    .truncate()
                    .text_color(muted)
                    .child(field.to_string()),
            )
            .child(div().min_w_0().truncate().child(text))
            .when(more > 0, |line| {
                let rest = div().flex_shrink_0().text_color(muted);
                line.child(rest.child(format!("+{more}")))
            })
            .when(is_long, |line| {
                line.tooltip(move |window, cx| Tooltip::new(all.clone()).build(window, cx))
            })
            .test_support()
    });
    let lines: Vec<_> = lines.collect();
    (!lines.is_empty()).then(|| v_flex().gap_0p5().children(lines))
}

/// Something small in the bottom row that says what it is when the pointer rests on it.
fn told(id: &'static str, text: impl Into<SharedString>, it: impl IntoElement) -> AnyElement {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Image)
        .aria_label(text.clone())
        .child(it)
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        .test_support()
        .into_any_element()
}

/// The card would take this click too.
fn own_click(it: impl IntoElement) -> Div {
    div()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(it)
}

/// What an agent does, such as "Robin: Needs input".
pub fn agent_words(session: &Session, cx: &App) -> String {
    let name = name_of(&session.agent, cx).unwrap_or(AGENT.into());
    format!("{name}: {}", session.state.words())
}

/// The text and what is behind it.
fn agent_colours(state: State, cx: &App) -> (Hsla, Hsla) {
    let roles = cx.roles();
    match state {
        State::Working => (roles.accent_text, roles.info_tint),
        State::NeedsInput => (roles.warning, roles.warning_tint),
        State::Failed => (roles.danger, roles.danger_tint),
        State::Finished => (roles.text_muted, roles.sunken),
    }
}

/// What an agent does, along the bottom edge of a card with this padding: "Robin needs input".
pub fn agent_row(session: &Session, padding: Pixels, cx: &App) -> Div {
    let row = agent_line(session, cx).px(padding);
    let row = row.rounded_b(cx.theme().radius);
    let edge = div().mx(-padding).mb(-padding).mt_0p5();
    edge.child(told("agent", agent_words(session, cx), row))
}

/// The same next to the status of a work item.
pub fn agent_pill(session: &Session, cx: &App) -> AnyElement {
    let pill = agent_line(session, cx).px_2().rounded(cx.theme().radius);
    told("agent", agent_words(session, cx), pill)
}

fn agent_line(session: &Session, cx: &App) -> Div {
    let (colour, behind) = agent_colours(session.state, cx);
    let does = match session.state {
        State::Working => "is working",
        State::NeedsInput => "needs input",
        State::Finished => "finished",
        State::Failed => "failed",
    };
    let agent = name_of(&session.agent, cx).unwrap_or(AGENT.into());
    h_flex()
        .min_w_0()
        .py_1()
        .gap_1()
        .bg(behind)
        .text_xs()
        .text_color(colour)
        .child(Icon::new(IconName::Bot).size_3p5().flex_shrink_0())
        .child(div().min_w_0().truncate().child(agent))
        .child(div().flex_shrink_0().child(does))
}

/// The state of an agent on a row or in the panel. It stands still, because something that
/// moves draws the whole window again for every frame.
pub fn agent_sign(session: &Session, cx: &App) -> AnyElement {
    let (colour, _) = agent_colours(session.state, cx);
    let pill = h_flex().gap_1().text_xs().text_color(colour);
    let pill = pill.child(Icon::new(IconName::Bot).size_3().flex_shrink_0());
    let words = session.state.words();
    told("agent", agent_words(session, cx), pill.child(words))
}

/// The agents that start on what comes into a column.
pub fn column_sign(agents: &[SharedString], cx: &App) -> Option<AnyElement> {
    let words = match agents.len() {
        0 => return None,
        1 => "Agent",
        _ => "Agents",
    };
    let icon = Icon::new(IconName::Bot).size_3();
    let icon = icon.text_color(cx.roles().text_muted);
    Some(told(
        "agents",
        format!("{words}: {}", agents.join(", ")),
        icon,
    ))
}

/// Days, estimate, links, development and flag, in that order. `is_current` says whether Tab
/// stops at them, because it would otherwise stop at every card of the board.
pub fn signs(
    face: &Face,
    is_open: bool,
    is_current: bool,
    on_development: Option<Act<()>>,
    on_links: Option<Act<()>>,
    cx: &App,
) -> Vec<AnyElement> {
    let roles = cx.roles();
    let mut all = Vec::new();
    if let Some(days) = face.days.filter(|days| *days > 0) {
        // One element and not one for each dot, because a drag draws every card again and again.
        const DOT: f32 = 0.25;
        const STEP: f32 = DOT + 0.125;
        let (count, colour) = (self::dots(days), roles.text_muted);
        let dots = canvas(
            |_, _, _| {},
            move |area, (), window, _| {
                let rem = window.rem_size();
                let top = area.center().y - rem * (DOT / 2.);
                for at in 0..count {
                    let left = area.left() + rem * (STEP * at as f32);
                    let dot = Bounds::new(point(left, top), size(rem * DOT, rem * DOT));
                    window.paint_quad(fill(dot, colour).corner_radii(rem * (DOT / 2.)));
                }
            },
        );
        let dots = dots.h_4().w(rems(STEP * count as f32 - (STEP - DOT)));
        all.push(told("days", days_text(days), dots));
    }
    if let Some(estimate) = &face.estimate {
        let text = estimate.to_string();
        // `sunken` can't be seen on a flagged card.
        let (fill, color) = match face.flagged {
            true => (roles.pressed, roles.text),
            false => (roles.sunken, roles.text_muted),
        };
        let pill = div().px_1().text_xs().text_color(color).bg(fill);
        let pill = pill.rounded(cx.theme().radius_tokens().sm);
        let about = format!("Estimate: {text}");
        all.push(told("estimate", about, pill.child(text)));
    }
    if face.links > 0 {
        let text = links_text(face.links);
        let label = format!("{} {text}", if is_open { "Hide" } else { "Show" });
        let icon = Icon::new(IconName::Link).size_3();
        let button = Button::new("links")
            .ghost()
            .xsmall()
            .px_1()
            .tab_stop(is_current)
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(
                h_flex()
                    .gap_1()
                    .text_color(roles.text_muted)
                    .child(icon)
                    .child(face.links.to_string()),
            )
            .when_some(on_links, |button, act| {
                button.on_click(move |_, window, cx| act(&(), window, cx))
            });
        all.push(own_click(button).into_any_element());
    }
    if let Some((icon, text)) = face.development.as_ref().and_then(development) {
        let has_failed = face.development.and_then(|it| it.builds_failed) == Some(true);
        let (icon, color) = match has_failed {
            true => (IconName::CircleX, roles.danger),
            false => (icon, roles.text_muted),
        };
        // One opens itself, and several are in the panel.
        let what = match face.development.map_or(0, |it| it.pull_requests) {
            2.. => "Show them",
            _ => "Open in browser",
        };
        let label = format!("{text}. {what}");
        let button = Button::new("development")
            .ghost()
            .xsmall()
            .tab_stop(is_current)
            .icon(Icon::new(icon).text_color(color))
            .accessibility_label(label.clone())
            .tooltip(label)
            .when_some(on_development, |button, act| {
                button.on_click(move |_, window, cx| act(&(), window, cx))
            });
        all.push(own_click(button).into_any_element());
    }
    if face.flagged {
        let flag = Icon::new(IconName::Flag).size_4().text_color(roles.warning);
        all.push(told("flag", "Flagged", flag));
    }
    all
}

/// The list below a card, with those of one relation together. `is_tinted` is for a card with
/// another background than usual.
pub fn linked(
    all: Vec<LinkedItem>,
    is_current: bool,
    is_tinted: bool,
    on: Option<OnLinks>,
    cx: &App,
) -> Div {
    let roles = cx.roles();
    let hovered = if is_tinted {
        roles.pressed
    } else {
        roles.hover
    };
    let radius = cx.theme().radius_tokens().sm;
    let left = all.len().saturating_sub(LINKS);
    let mut relation = None;
    let mut list = v_flex().mx_neg_1().gap_0p5();
    for it in all.into_iter().take(LINKS) {
        if relation.as_ref() != Some(&it.relation) {
            let title = div().px_1().pt_1().truncate();
            list = list.child(title.child(section(it.relation.clone(), cx).truncate()));
            relation = Some(it.relation.clone());
        }
        let key = shown_key(&it.key);
        let status = it.status.as_ref().map(|(name, _)| name.to_string());
        let unlink = it.can_remove.then(|| {
            let (on, link) = (on.clone(), it.link.clone());
            let button = Button::new(SharedString::from(format!("unlink-{link}")))
                .ghost()
                .xsmall()
                .tab_stop(is_current)
                .icon(Icon::new(IconName::X).text_color(roles.text_muted))
                .accessibility_label(format!("Unlink {key}"))
                .tooltip("Unlink")
                .when_some(on, |button, on| {
                    button.on_click(move |_, window, cx| (on.unlink)(&link, window, cx))
                });
            // Beside the key.
            own_click(button).mt_0p5()
        });
        let row = v_flex()
            .id(SharedString::from(format!("link-{}", it.link)))
            .role(Role::Button)
            .aria_label(format!("{key} {}", it.summary))
            .aria_description(status.unwrap_or_default())
            .test_support()
            .tab_index(0)
            .tab_stop(is_current)
            .min_w_0()
            .flex_1()
            .p_0p5()
            .gap_0p5()
            .rounded(radius)
            .text_xs()
            .hover(move |row| row.bg(hovered))
            .active(|row| row.bg(roles.pressed))
            // Not a shadow, because that shows through a row without a background.
            .border_2()
            .border_color(Hsla::default())
            .focus_visible(|row| row.border_color(roles.accent_text))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(on.clone(), |row, on| {
                let it = it.clone();
                row.on_click(move |_, window, cx| (on.open)(&it, window, cx))
            })
            .child(
                h_flex()
                    .gap_1p5()
                    .child(it.work_type.icon(cx).size_3().flex_shrink_0())
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(roles.text_muted)
                            .child(key),
                    )
                    .children(it.status.map(|(name, kind)| {
                        let status = div().min_w_0().overflow_hidden();
                        status.child(Lozenge::new(name, kind))
                    })),
            )
            .child(name("summary", it.summary))
            // With this, Tab scrolls to it.
            .a11y_disabled(false);
        list = list.child(h_flex().items_start().child(row).children(unlink));
    }
    if left > 0 {
        let more = Button::new("more-links")
            .link()
            .xsmall()
            .tab_stop(is_current)
            .label(format!("Show {left} more in the work item"))
            .when_some(on, |button, on| {
                button.on_click(move |_, window, cx| (on.all)(&(), window, cx))
            });
        list = list.child(own_click(h_flex().child(more)));
    }
    list
}

impl BoardArea {
    /// The linked work items of a card, as the list on it shows them.
    fn read_links(&self, item: u64) -> Option<Vec<LinkedItem>> {
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let shown = store.work_item(&index.item(item)?.key).ok()??;
        let space = shown.fields["project"]["id"].as_str().unwrap_or_default();
        let may = store.may(space).ok().flatten();
        let may_link = may.unwrap_or_else(May::everything).link;
        let all = links::read(&shown.fields["issuelinks"]).into_iter();
        let all = all.map(|it| {
            // What the link itself says can be older.
            let here = it.id.and_then(|id| index.item(id));
            let from_link = || {
                Facts::of(&WorkItem {
                    id: it.id.unwrap_or(0),
                    key: it.key.clone(),
                    space_key: String::new(),
                    updated: Default::default(),
                    fields: it.fields.clone(),
                })
            };
            let other = here.cloned().unwrap_or_else(from_link);
            let status = other.first("status").map(|status| {
                let category = StatusCategory::of(names.status_category(&status.id));
                (status.name.to_string().into(), category)
            });
            LinkedItem {
                can_remove: may_link && !it.link.is_empty(),
                link: it.link,
                relation: it.relation.into(),
                id: here.map(|here| here.id),
                key: it.key.into(),
                summary: summary(&other),
                work_type: work_type(&other, names),
                status,
            }
        });
        let all: Vec<_> = all.collect();
        (!all.is_empty()).then_some(all)
    }

    /// Opens or closes the list of linked work items on a card.
    pub(super) fn toggle_links(&mut self, card: u64, cx: &mut Context<Self>) {
        let was_open = match &mut self.open {
            Some(open) => open.linked.remove(&card).is_some(),
            None => return,
        };
        let links = (!was_open).then(|| self.read_links(card)).flatten();
        if let (Some(open), Some(links)) = (&mut self.open, links) {
            open.linked.insert(card, links);
        }
        cx.notify();
    }

    /// Has the lists that are open follow the local copy.
    pub(super) fn refresh_links(&self, open: &mut super::Open) {
        let cards: Vec<u64> = open.linked.keys().copied().collect();
        for card in cards {
            match self.read_links(card) {
                Some(links) => open.linked.insert(card, links),
                None => open.linked.remove(&card),
            };
        }
    }

    pub(super) fn on_links(&self, card: u64, cx: &mut Context<Self>) -> OnLinks {
        OnLinks {
            toggle: Rc::new(cx.listener(move |this, _, _, cx| this.toggle_links(card, cx))),
            open: Rc::new(cx.listener(|this, it: &LinkedItem, _, cx| match it.id {
                Some(id) => cx.emit(BoardEvent::Selected(id)),
                // Jirst has no copy of it, so there is no panel to show.
                None => cx.open_url(&browse_url(&this.session.credentials.site, &it.key)),
            })),
            unlink: Rc::new(cx.listener(move |_, link: &String, _, cx| {
                cx.emit(BoardEvent::Unlink {
                    item: card,
                    link: link.clone(),
                });
            })),
            all: Rc::new(cx.listener(move |this, _, _, cx| this.select(Some(card), cx))),
        }
    }
}

impl BoardArea {
    /// Opens the pull request of a card, or the card when it has several. Jira itself has the
    /// commits and branches, and is the way when it doesn't say where the pull request is.
    pub(super) fn open_development(
        &mut self,
        card: u64,
        pull_requests: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.index.as_ref().and_then(|it| it.item(card)) else {
            return;
        };
        let url = browse_url(&self.site, &item.key);
        match pull_requests {
            0 => return cx.open_url(&url),
            1 => {}
            _ => return self.select(Some(card), cx),
        }
        let asking = crate::edit::ask(
            self.questions.clone(),
            move |jira| jira.pull_requests(card),
            cx,
        );
        cx.spawn(async move |_, cx| {
            let found = asking.await.unwrap_or_default();
            let url = found.first().map_or(url, |it| it.url.clone().into());
            cx.update(|cx| cx.open_url(&url));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_values() {
        let labels: Vec<String> = (1..=12).map(|it| format!("label{it}")).collect();
        let (text, more, all) = value(&Shown::Tags(labels.clone()));
        assert_eq!((&*text, more), ("label1, label2, label3", 9));
        assert_eq!(all, labels.join(", "));
        let (text, more, all) = value(&Shown::Text("One\n\ntwo".into()));
        assert_eq!((&*text, more, &*all), ("One two", 0, "One\n\ntwo"));
    }

    #[test]
    fn furthest_step() {
        let mut it = Development::default();
        assert!(development(&it).is_none());
        (it.branches, it.commits) = (1, 4);
        let said = |it: &Development| development(it).unwrap().1;
        assert_eq!(said(&it), "4 commits");
        it.pull_requests = 2;
        it.state = Some(PullRequestState::Merged);
        assert_eq!(said(&it), "2 pull requests, merged");
        it.builds_failed = Some(true);
        assert_eq!(said(&it), "2 pull requests, merged. A build failed");
    }
}
