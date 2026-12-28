//! The links between bars: a line from the one that has to be done first to the one that waits, or
//! an icon beside a bar when there is no other bar to go to. Someone drags from a dot at the end of
//! a bar to make one.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

use gpui_kit::{
    AnyElement, App, Context, FontWeight, Hsla, IntoElement, MouseButton, MouseDownEvent,
    PathBuilder, Pixels, Point, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        popover::Popover,
        tooltip::Tooltip,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    edits::{Change, Step},
    facts::Facts,
    spans::Span,
    timeline::{By, Dependency, LinksAs, connect, is_late},
};

use super::{
    Timeline, TimelineEvent,
    axis::number,
    bars::{GAP, category, dates},
};
use crate::{
    all_work::table::ROW,
    board::card::{shown_key, summary},
    theme::{ActiveRoles, Roles, raised_shadow, seen, unseen},
    ui::Lozenge,
    window_tabs::opens::*,
};

/// How far a line goes on before it turns. The dot that makes a link fits in it.
pub(super) const STUB: f32 = 18.;
/// The corners of a line.
const BEND: f32 = 4.;
pub(crate) const ARROW: f32 = 6.;
pub(crate) const DASHES: [Pixels; 2] = [px(5.), px(3.)];
/// How close to a line a click has to be.
const NEAR: f32 = 5.;
/// How far a line goes on out of view.
const MARGIN: f32 = 40.;
/// Half of a dot that stands for one date.
pub(super) const HALF_DOT: f32 = 7.;
/// Where someone can take the dot at the end of a bar.
const HANDLE: f32 = 16.;
/// How far the pointer goes before a press is a drag.
const WOBBLE: f32 = 4.;

pub(crate) type Place = (f32, f32);

/// Which rows the links are between. Worked out once, until the rows or the dates change.
#[derive(Default)]
pub(super) struct Net {
    layout: u64,
    all: Vec<Dependency>,
    lines: Vec<Joined>,
    /// The links of each row, and those of them that are no line.
    of_row: HashMap<usize, Vec<usize>>,
    lone: HashMap<usize, Vec<usize>>,
}

/// One line. It stands for several links when a closed parent is at one of its ends.
struct Joined {
    from: usize,
    to: usize,
    links: Vec<usize>,
}

/// A line that is in view.
struct Drawn {
    corners: Vec<Place>,
    links: Vec<usize>,
    late: bool,
    arrow: bool,
}

/// The links that someone looks at.
pub(super) struct Looking {
    /// From the top left corner of the bars.
    at: Point<Pixels>,
    /// By type and both ends, because an id changes when Jira has the link.
    links: Vec<Dependency>,
}

/// A new link in the hand.
pub(super) struct Joining {
    pub item: u64,
    /// Where it was taken, and where the pointer is.
    taken: Point<Pixels>,
    at: Point<Pixels>,
    at_start: bool,
    is_drag: bool,
}

fn is_same(one: &Dependency, other: &Dependency) -> bool {
    (&one.kind, one.from, one.to) == (&other.kind, other.from, other.to)
}

/// Left and right of a bar, by where each day starts. With one date it is a dot, which is the third.
pub(super) fn sides(span: &Span, x: impl Fn(i64) -> f32) -> Option<(f32, f32, bool)> {
    let (start, end) = (span.start.map(|it| it.0), span.end.map(|it| it.0));
    let (one, other) = (start.or(end)?, end.or(start)?);
    let (left, right) = (x(number(one.min(other))), x(number(one.max(other)) + 1));
    Some(match start.is_none() || end.is_none() {
        true => {
            let middle = (left + right) / 2.;
            (middle - HALF_DOT, middle + HALF_DOT, true)
        }
        false => (left, right.max(left + 4.), false),
    })
}

/// The corners of a line from the end of one bar to the start of another. When that one starts too
/// early, the line goes back between the two rows.
pub(crate) fn route(from: Place, to: Place, row: f32) -> Vec<Place> {
    let out = from.0 + STUB;
    if to.0 - from.0 >= 2. * STUB {
        return vec![from, (out, from.1), (out, to.1), to];
    }
    let between = to.1 - (to.1 - from.1).signum() * row / 2.;
    let back = to.0 - STUB;
    vec![
        from,
        (out, from.1),
        (out, between),
        (back, between),
        (back, to.1),
        to,
    ]
}

/// The corners from a bar as in [`sides`], with `y` its middle. The name of a dot is at its right,
/// so there it leaves from above or below.
pub(super) fn way(
    (left, right, is_mark): (f32, f32, bool),
    y: f32,
    to: Place,
    row: f32,
) -> Vec<Place> {
    if !is_mark {
        return route((right, y), to, row);
    }
    let (x, side) = ((left + right) / 2., (to.1 - y).signum());
    let from = (x, y + side * HALF_DOT);
    let back = to.0 - STUB;
    if back >= x {
        return vec![from, (x, to.1), to];
    }
    let between = to.1 - side * row / 2.;
    vec![from, (x, between), (back, between), (back, to.1), to]
}

/// The same place when it is in view, else one that is closer. The dashes stay where they are.
fn closer(at: f32, most: f32) -> f32 {
    let step = DASHES.iter().map(|it| f32::from(*it)).sum::<f32>();
    let (first, last) = (-MARGIN, most + MARGIN);
    if at < first {
        at + ((first - at) / step).floor() * step
    } else if at > last {
        at - ((at - last) / step).floor() * step
    } else {
        at
    }
}

fn distance((x, y): Place, (from, to): (Place, Place)) -> f32 {
    // Every part goes sideways or up and down.
    let past = |at: f32, one: f32, other: f32| at - at.clamp(one.min(other), one.max(other));
    past(x, from.0, to.0).hypot(past(y, from.1, to.1))
}

/// Adds a line with round corners.
fn add_line(path: &mut PathBuilder, corners: &[Place], origin: Point<Pixels>) {
    let at = |(x, y): Place| origin + point(px(x), px(y));
    let toward = |from: Place, to: Place, by: f32| {
        let (x, y) = (to.0 - from.0, to.1 - from.1);
        let length = x.hypot(y);
        let part = if length > 0. {
            by.min(length / 2.) / length
        } else {
            0.
        };
        (from.0 + x * part, from.1 + y * part)
    };
    let [first, .., last] = corners else { return };
    path.move_to(at(*first));
    for turn in corners.windows(3) {
        path.line_to(at(toward(turn[1], turn[0], BEND)));
        path.curve_to(at(toward(turn[1], turn[2], BEND)), at(turn[1]));
    }
    path.line_to(at(*last));
}

fn add_arrow(path: &mut PathBuilder, (x, y): Place, origin: Point<Pixels>) {
    let at = |x, y| origin + point(px(x), px(y));
    path.move_to(at(x, y));
    path.line_to(at(x - ARROW, y - ARROW * 0.7));
    path.line_to(at(x - ARROW, y + ARROW * 0.7));
    path.close();
}

/// How lines look.
pub(crate) struct Look {
    pub width: f32,
    pub dashes: &'static [Pixels],
    pub colour: Hsla,
}

/// Paints lines that look the same, each with whether it has an arrow. They are one path, so
/// hundreds stay fast. `area` is what is in view, from `origin`.
pub(crate) fn paint<'a>(
    lines: impl Iterator<Item = (&'a [Place], bool)>,
    look: Look,
    area: (f32, f32),
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let mut path = PathBuilder::stroke(px(look.width));
    if !look.dashes.is_empty() {
        path = path.dash_array(look.dashes);
    }
    let mut arrows = PathBuilder::fill();
    // Two arrows on the same place would erase each other.
    let mut tips = HashSet::new();
    let mut count = 0;
    for (corners, has_arrow) in lines {
        let Some((x, y)) = corners.last().copied() else {
            continue;
        };
        count += 1;
        let corners = corners.iter();
        let corners = corners.map(|(x, y)| (closer(*x, area.0), closer(*y, area.1)));
        let mut corners: Vec<Place> = corners.collect();
        if has_arrow {
            if tips.insert((x.to_bits(), y.to_bits())) {
                add_arrow(&mut arrows, (x, y), origin);
            }
            if let Some(last) = corners.last_mut() {
                last.0 -= ARROW / 2.;
            }
        }
        add_line(&mut path, &corners, origin);
    }
    if count == 0 {
        return;
    }
    for path in [path, arrows] {
        if let Ok(path) = path.build() {
            window.paint_path(path, look.colour);
        }
    }
}

/// A line for the legend.
pub(crate) fn sample(
    dashes: &'static [Pixels],
    late: bool,
    has_arrow: bool,
    cx: &App,
) -> AnyElement {
    let colour = line_colour(late, cx.roles());
    let line = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (width, y) = (
                f32::from(bounds.size.width),
                f32::from(bounds.size.height) / 2.,
            );
            let end = if has_arrow { width - ARROW } else { width };
            let mut path = PathBuilder::stroke(px(1.5));
            if !dashes.is_empty() {
                path = path.dash_array(dashes);
            }
            path.move_to(bounds.origin + point(px(0.), px(y)));
            path.line_to(bounds.origin + point(px(end), px(y)));
            let mut arrow = PathBuilder::fill();
            if has_arrow {
                add_arrow(&mut arrow, (width, y), bounds.origin);
            }
            for path in [path, arrow] {
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            }
        },
    );
    line.w_8().h_4().into_any_element()
}

/// What the lines mean, for a legend: late, with an arrow, and the words.
pub(crate) const MEANINGS: [(bool, bool, &str); 3] = [
    (false, true, "The second waits for the first"),
    (true, true, "The second starts too early"),
    (false, false, "Linked, without an order"),
];

pub(crate) fn line_colour(late: bool, roles: &Roles) -> Hsla {
    match late {
        true => roles.danger,
        false => roles.text_muted,
    }
}

impl Timeline {
    /// Works out which rows the links are between, when that can be different.
    pub(super) fn follow_links(&mut self, cx: &App) {
        let layout = self.table.read(cx).layout(cx);
        if self.net.as_ref().is_none_or(|net| net.layout != layout) {
            self.net = Some(self.find_links(layout, cx));
        }
    }

    fn find_links(&self, layout: u64, cx: &App) -> Net {
        let mut net = Net {
            layout,
            ..Net::default()
        };
        let links = &self.data.links;
        let is_off = self.view.links == LinksAs::Off;
        let area = self.area.read(cx);
        let Some(index) = area.index().filter(|_| !is_off) else {
            return net;
        };
        net.all = links.inside.iter().chain(&links.outside).cloned().collect();
        if net.all.is_empty() {
            return net;
        }
        let table = self.table.read(cx);
        let places = table.places(cx);
        let row_of = |item: u64| {
            if let Some((row, _)) = places.get(&item) {
                return Some(*row);
            }
            // In a closed parent, that one stands for it. What the filter hides has no row at all.
            let mut now = Some(item).filter(|item| self.below.contains(item));
            // A circle in damaged data ends too.
            for _ in 0..10 {
                let parent = index.item(now?)?.first("parent")?.id.parse().ok()?;
                match places.get(&parent) {
                    Some((row, is_closed)) => return is_closed.then_some(*row),
                    None => now = Some(parent),
                }
            }
            None
        };
        let has_bar = |row: &usize| {
            let span = table
                .id_at(*row, cx)
                .and_then(|id| self.data.spans.get(&id));
            span.is_some_and(|span| span.start.is_some() || span.end.is_some())
        };
        let mut lines: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
        for (at, link) in net.all.iter().enumerate() {
            let rows = (row_of(link.from), row_of(link.to));
            for row in HashSet::from([rows.0, rows.1]).into_iter().flatten() {
                net.of_row.entry(row).or_default().push(at);
            }
            let (from, to) = (rows.0.filter(has_bar), rows.1.filter(has_bar));
            match (from, to) {
                (Some(from), Some(to)) if from != to => {
                    lines.entry((from, to)).or_default().push(at);
                }
                (Some(row), _) | (_, Some(row)) => net.lone.entry(row).or_default().push(at),
                (None, None) => {}
            }
        }
        let lines = lines.into_iter();
        net.lines = lines
            .map(|((from, to), links)| Joined { from, to, links })
            .collect();
        net
    }

    /// The dates of a work item, also when it isn't on this timeline.
    fn dates_of(&self, item: u64) -> Option<Span> {
        let elsewhere = || self.data.elsewhere.get(&item).cloned();
        self.span(item).or_else(elsewhere)
    }

    /// Whether the second starts too early. While someone moves a bar, by where it is now.
    fn is_late(&self, link: &Dependency) -> bool {
        let is_moving = self.held.as_ref().is_some_and(|it| it.is_moving());
        if !is_moving || self.view.by == By::Sprints {
            return link.late;
        }
        let spans = self.dates_of(link.from).zip(self.dates_of(link.to));
        link.arrow && spans.is_some_and(|(from, to)| is_late(&from, &to))
    }

    fn scrolled(&self, cx: &App) -> f32 {
        -f32::from(self.table.read(cx).scroll_handle(cx).offset().y)
    }

    /// The bar of a row, as in [`sides`].
    fn bar_at(&self, row: usize, cx: &App) -> Option<(f32, f32, bool)> {
        let item = self.table.read(cx).id_at(row, cx)?;
        sides(&self.span(item)?, |day| self.x(day))
    }

    /// The lines that run through what is in view.
    fn lines_in_view(&self, cx: &App) -> Vec<Drawn> {
        let Some(net) = self.net.as_ref() else {
            return Vec::new();
        };
        if self.view.links != LinksAs::Lines {
            return Vec::new();
        }
        let (row, scrolled) = (f32::from(ROW), self.scrolled(cx));
        let (width, height) = (self.width(), f32::from(self.bounds.size.height));
        let middle = |at: usize| (at as f32 + 0.5) * row - scrolled;
        let lines = net.lines.iter().filter_map(|line| {
            let (from, to) = (middle(line.from), middle(line.to));
            if from.max(to) < 0. || from.min(to) > height {
                return None;
            }
            let bar = self.bar_at(line.from, cx)?;
            let (left, ..) = self.bar_at(line.to, cx)?;
            let corners = way(bar, from, (left, to), row);
            let is_seen =
                corners.iter().any(|it| it.0 >= 0.) && corners.iter().any(|it| it.0 <= width);
            is_seen.then(|| Drawn {
                corners,
                links: line.links.clone(),
                late: line.links.iter().any(|at| self.is_late(&net.all[*at])),
                arrow: line.links.iter().any(|at| net.all[*at].arrow),
            })
        });
        lines.collect()
    }

    /// Draws the lines, behind the bars. The one under the pointer is thicker.
    pub(super) fn draw_lines(&self, cx: &App) -> Vec<AnyElement> {
        let lines = self.lines_in_view(cx);
        if lines.is_empty() {
            return Vec::new();
        }
        let area = (self.width(), f32::from(self.bounds.size.height));
        // For a screen reader. A click goes by the line itself, because bars lie over it.
        let words = lines.iter().map(|line| {
            // The part that goes up or down.
            let mut parts = line.corners.windows(2);
            let part = parts.find(|it| it[0].0 == it[1].0);
            let (one, other) = part.map_or((line.corners[0], line.corners[1]), |it| (it[0], it[1]));
            let first = line.links[0];
            div()
                .id(("link", first))
                .aria_label(self.words_of(&line.links, cx))
                .absolute()
                .left(px(one.0 - 1.))
                .top(px(one.1.min(other.1)))
                .w(px(2.))
                .h(px((one.1 - other.1).abs()))
                .test_support()
                .into_any_element()
        });
        let words: Vec<AnyElement> = words.collect();
        // The one that is open stays marked too, because the list on it covers most of it.
        let all = self.net.iter().flat_map(|net| &net.all).collect::<Vec<_>>();
        let is_open = |at: &usize| {
            let mut open = self.looking.iter().flat_map(|it| &it.links);
            open.any(|it| is_same(it, all[*at]))
        };
        let lines = lines.into_iter().map(|line| {
            let is_over = self.over_link == line.links.first().copied();
            (is_over || line.links.iter().any(is_open), line)
        });
        let lines: Vec<(bool, Drawn)> = lines.collect();
        let roles = cx.roles();
        let painting = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for late in [false, true] {
                    for is_bold in [false, true] {
                        let alike = lines
                            .iter()
                            .filter(|(bold, it)| it.late == late && *bold == is_bold);
                        let alike = alike.map(|(_, it)| (&*it.corners, it.arrow));
                        let look = Look {
                            width: if is_bold { 3. } else { 1.5 },
                            dashes: if late { &DASHES } else { &[] },
                            colour: line_colour(late, roles),
                        };
                        paint(alike, look, area, bounds.origin, window);
                    }
                }
            },
        );
        let painting = painting.absolute().size_full().into_any_element();
        std::iter::once(painting).chain(words).collect()
    }

    /// The links of the line at this place in the window. Not where a bar or its dots lie over it.
    fn link_at(&self, at: Point<Pixels>, cx: &App) -> Option<Vec<usize>> {
        let from = at - self.bounds.origin;
        let (x, y) = (f32::from(from.x), f32::from(from.y));
        let height = f32::from(ROW);
        let down = y + self.scrolled(cx);
        let row = (down / height).floor().max(0.) as usize;
        let is_beside = !(GAP..=height - GAP).contains(&down.rem_euclid(height));
        if let Some((left, right, is_mark)) = self.bar_at(row, cx).filter(|_| !is_beside) {
            let item = self.table.read(cx).id_at(row, cx);
            let dot = match item.is_some_and(|it| self.has_dots(it, cx)) {
                true => HANDLE,
                false => 0.,
            };
            let right = if is_mark { right } else { right + dot };
            if (left - dot..right).contains(&x) {
                return None;
            }
        }
        let near = self.lines_in_view(cx).into_iter().filter_map(|line| {
            let parts = line.corners.windows(2);
            let far = parts.map(|it| distance((x, y), (it[0], it[1])));
            let far = far.min_by(f32::total_cmp)?;
            (far <= NEAR).then_some((far, line.links))
        });
        let (_, links) = near.min_by(|one, other| one.0.total_cmp(&other.0))?;
        Some(links)
    }

    pub fn is_on_link(&self, at: Point<Pixels>, cx: &App) -> bool {
        self.link_at(at, cx).is_some()
    }

    /// Follows the pointer over the bars, to show which line a click would open.
    pub(super) fn hover_link(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let is_busy = self.held.is_some() || self.joining.is_some();
        let over = at.filter(|_| !is_busy).and_then(|at| self.link_at(at, cx));
        let over = over.and_then(|links| links.first().copied());
        if self.over_link != over {
            self.over_link = over;
            cx.notify();
        }
    }

    /// Shows the line at this place, if there is one.
    pub(super) fn click_link(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(links) = self.link_at(at, cx).filter(|_| !self.closed_menu) {
            self.look(at - self.bounds.origin, links, cx);
        }
    }

    fn look(&mut self, at: Point<Pixels>, links: Vec<usize>, cx: &mut Context<Self>) {
        let Some(net) = &self.net else { return };
        let links = links.iter().filter_map(|it| net.all.get(*it)).cloned();
        self.looking = Some(Looking {
            at,
            links: links.collect(),
        });
        cx.notify();
    }

    fn links_of(&self, item: u64, cx: &App) -> Option<(usize, Vec<usize>)> {
        let (row, _) = *self.table.read(cx).places(cx).get(&item)?;
        Some((row, self.net.as_ref()?.of_row.get(&row)?.clone()))
    }

    pub(super) fn has_links(&self, item: u64, cx: &App) -> bool {
        self.links_of(item, cx).is_some()
    }

    /// Shows the links of a work item, from its menu.
    pub(super) fn look_at(&mut self, item: u64, cx: &mut Context<Self>) {
        let Some((row, links)) = self.links_of(item, cx) else {
            return;
        };
        let y = (row as f32 + 1.) * f32::from(ROW) - self.scrolled(cx);
        let x = self.bar_at(row, cx).map_or(0., |(left, ..)| left);
        let x = x.clamp(0., (self.width() - 100.).max(0.));
        self.look(point(px(x), px(y)), links, cx);
    }

    /// What is under the bars moved, so what points to it closes.
    pub(super) fn stop_looking(&mut self) {
        self.looking = None;
        self.over_link = None;
    }

    /// Such as "AB-2 blocks AB-3, these dates overlap".
    fn words_of(&self, links: &[usize], cx: &App) -> String {
        let Some(net) = &self.net else {
            return String::new();
        };
        let words = links.iter().filter_map(|at| net.all.get(*at)).map(|link| {
            let [from, to] = [link.from, link.to].map(|item| self.key_of(item, link, cx));
            let late = match self.is_late(link) {
                true => ", these dates overlap",
                false => "",
            };
            format!("{from} {} {to}{late}", self.relation(&link.kind, cx))
        });
        words.collect::<Vec<_>>().join(". ")
    }

    /// What a screen reader says more about a row.
    pub(super) fn link_words(&self, row: usize, cx: &App) -> Option<String> {
        let links = self.net.as_ref()?.of_row.get(&row)?;
        Some(self.words_of(links, cx))
    }

    /// Such as "blocks".
    pub(crate) fn relation(&self, kind: &str, cx: &App) -> String {
        let names = self.area.read(cx).names();
        let mut kinds = names.into_iter().flat_map(|names| names.link_types());
        let name = kinds.find(|(id, _)| *id == kind);
        let name = name.and_then(|(_, it)| it["outward"].as_str());
        name.unwrap_or("is linked to").into()
    }

    fn facts<'a>(&self, item: u64, cx: &'a App) -> Option<&'a Facts> {
        self.area.read(cx).index()?.item(item)
    }

    /// What Jira says about one end in the link of the other one. Jirst can have no copy of it.
    pub(crate) fn end_of(
        &self,
        item: u64,
        link: &Dependency,
        cx: &App,
    ) -> Option<serde_json::Value> {
        let known = if item == link.from {
            link.to
        } else {
            link.from
        };
        let known = self.shell.upgrade()?.read(cx).item(known)?;
        let links = known.fields["issuelinks"].as_array()?.iter();
        let ends = links.flat_map(|it| [&it["outwardIssue"], &it["inwardIssue"]]);
        let id = item.to_string();
        ends.into_iter().find(|it| it["id"] == id).cloned()
    }

    pub(crate) fn key_of(&self, item: u64, link: &Dependency, cx: &App) -> String {
        if let Some(facts) = self.facts(item, cx) {
            return shown_key(&facts.key).to_string();
        }
        let end = self.end_of(item, link, cx);
        let key = end.as_ref().and_then(|end| end["key"].as_str());
        key.unwrap_or("A work item").into()
    }

    /// The links that the icon beside a bar stands for, and whether that says how many.
    pub(super) fn on_badge(&self, row: usize) -> Option<(&[usize], bool)> {
        let net = self.net.as_ref()?;
        match self.view.links {
            LinksAs::Off => None,
            LinksAs::Lines => Some((net.lone.get(&row)?, true)),
            LinksAs::Badges => Some((net.of_row.get(&row)?, self.view.counts)),
        }
    }

    pub(super) fn any_late(&self, links: &[usize]) -> bool {
        let all = self.net.iter().flat_map(|net| &net.all).collect::<Vec<_>>();
        links.iter().any(|at| self.is_late(all[*at]))
    }

    /// Those of [`MEANINGS`] that can be on the timeline.
    pub(super) fn meanings(&self) -> impl Iterator<Item = (bool, bool, &'static str)> + use<> {
        let mut all = self.net.iter().flat_map(|net| &net.all);
        let has_plain = all.any(|link| !link.arrow);
        let all = MEANINGS.into_iter();
        all.filter(move |(_, has_arrow, _)| *has_arrow || has_plain)
    }

    /// The icon with the number of links beside a bar.
    pub(super) fn badge(
        &self,
        row: usize,
        (left, right, is_mark): (f32, f32, bool),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (links, counts) = self.on_badge(row)?;
        let late = self.any_late(links);
        let words = self.words_of(links, cx);
        let colour = line_colour(late, cx.roles());
        let links = links.to_vec();
        let count = links.len();
        let button = Button::new(("links", row))
            .ghost()
            .xsmall()
            .tab_stop(false)
            .accessibility_label(words)
            .text_color(colour)
            .child(
                h_flex()
                    .gap_0p5()
                    .child(Icon::new(IconName::Link).size_3())
                    .when(counts, |it| it.child(count.to_string()))
                    // Not only its colour says so.
                    .when(late, |it| {
                        it.child(Icon::new(IconName::TriangleAlert).size_3())
                    }),
            )
            .on_click(
                cx.listener(move |this, click: &gpui_kit::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !this.closed_menu {
                        this.look(click.position() - this.bounds.origin, links.clone(), cx);
                    }
                }),
            );
        let badge = div()
            .absolute()
            .top(px(8.))
            .rounded(cx.theme().radius)
            .bg(self.behind_row(row, cx))
            .child(button);
        // The name of a dot is at its right.
        let badge = match is_mark {
            true => badge.right(px(self.width() - left + STUB)),
            false => badge.left(px(right + STUB + 4.)),
        };
        Some(badge.into_any_element())
    }

    /// The list with both ends of each link, at the place someone clicked.
    pub(super) fn looked_at(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let looking = self.looking.as_ref()?;
        let this = cx.weak_entity();
        let details = Popover::new("link-details")
            .open(true)
            .on_open_change(cx.listener(|this, is_open: &bool, window, cx| {
                if !is_open {
                    this.stop_looking();
                    this.focus.focus(window, cx);
                    cx.notify();
                }
            }))
            .trigger(
                Button::new("link-place")
                    .ghost()
                    .tab_stop(false)
                    .size(px(1.))
                    .p_0(),
            )
            .content(move |_, _, cx| {
                let details = this.update(cx, |this, cx| this.link_details(cx));
                details.unwrap_or_else(|_| div().into_any_element())
            });
        let place = div().absolute().left(looking.at.x).top(looking.at.y);
        Some(place.child(details).into_any_element())
    }

    fn link_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let looking = self.looking.iter().flat_map(|it| &it.links);
        // Those that are still there, with the id and dates of now.
        let now = self.net.iter().flat_map(|net| &net.all);
        let now: Vec<&Dependency> = now.collect();
        let links = looking.filter_map(|it| now.iter().find(|now| is_same(now, it)));
        let links: Vec<AnyElement> = links
            .enumerate()
            .map(|(at, link)| self.one_link(at, link, cx))
            .collect();
        let is_empty = links.is_empty();
        v_flex()
            .id("links")
            .role(Role::List)
            .aria_label("Links")
            .w(px(340.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .gap_4()
            .text_sm()
            .children(links)
            .when(is_empty, |it| it.child("This link is gone"))
            .test_support()
            .into_any_element()
    }

    fn one_link(&self, at: usize, link: &Dependency, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let muted = |text: String| div().text_xs().text_color(roles.text_muted).child(text);
        let ends = [(link.from, 0), (link.to, 1)].map(|(item, side)| {
            let key = self.key_of(item, link, cx);
            let area = self.area.read(cx);
            let known = area
                .index()
                .and_then(|index| index.item(item))
                .zip(area.names());
            let (title, status, dates) = match known {
                Some((facts, names)) => {
                    let status = facts.first("status").map(|it| it.name.to_string());
                    let status = status.map(|it| Lozenge::new(it, category(facts, names)));
                    let span = self.dates_of(item).unwrap_or_default();
                    let dates = match dates(&span, self.today(cx)) {
                        text if text.is_empty() => "No dates".into(),
                        text => text,
                    };
                    (summary(facts).to_string(), status, dates)
                }
                None => {
                    let end = self.end_of(item, link, cx).unwrap_or_default();
                    let title = end["fields"]["summary"].as_str().unwrap_or_default();
                    let dates = "Not in the local copy, so its dates aren't known";
                    (title.to_string(), None, dates.into())
                }
            };
            let open = Button::new(("link-end", at * 2 + side))
                .link()
                .xsmall()
                .label(key.clone())
                .accessibility_label(format!("Open {key}"))
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.stop_looking();
                    this.open(item, window, cx);
                    cx.notify();
                }));
            v_flex()
                .id(("link-side", at * 2 + side))
                .aria_label(format!("{key} {title}, {dates}"))
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .child(match known.is_some() {
                            true => open.into_any_element(),
                            false => div().text_xs().child(key).into_any_element(),
                        })
                        .child(crate::ui::name("end-title", title))
                        .children(status.map(|it| div().ml_auto().flex_shrink_0().child(it))),
                )
                .child(muted(dates))
                .test_support()
        });
        let [from, to] = ends;
        let late = self.is_late(link).then(|| {
            let icon = Icon::new(IconName::TriangleAlert).size_3p5();
            h_flex()
                .id(("overlap", at))
                .aria_label("These dates overlap")
                .gap_1()
                .text_color(roles.danger)
                .child(icon)
                .child("These dates overlap")
                .test_support()
        });
        let remove = self.owner_of(link, cx).map(|item| {
            let id = link.link.to_string();
            Button::new(("remove-link", at))
                .small()
                .label("Remove")
                .accessibility_label("Remove this link")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stop_looking();
                    let link = id.clone();
                    cx.emit(TimelineEvent::Unlink { item, link });
                    cx.notify();
                }))
        });
        v_flex()
            .id(("one-link", at))
            .role(Role::ListItem)
            .gap_2()
            .when(at > 0, |it| it.pt_4().border_t_1().border_color(roles.line))
            .child(from)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.relation(&link.kind, cx)),
            )
            .child(to)
            .child(
                h_flex()
                    .justify_between()
                    .child(div().children(late))
                    .children(remove),
            )
            .into_any_element()
    }

    /// The end that this person may take the link away from. The one that is here first, because for
    /// a space that nobody opened Jirst may not know what is allowed.
    fn owner_of(&self, link: &Dependency, cx: &App) -> Option<u64> {
        let mut ends = [link.from, link.to];
        ends.sort_by_key(|item| !self.data.scope.contains(item));
        ends.into_iter().find(|item| self.can_link(*item, cx))
    }

    /// Whether this person can link a work item here.
    pub(super) fn can_link(&self, item: u64, cx: &App) -> bool {
        let space = self.facts(item, cx).and_then(|it| it.first("project"));
        self.facts(item, cx).is_some()
            && space.is_none_or(|space| !self.data.unlinkable.contains(&*space.id))
    }

    // Making one.

    /// A link can be drawn from its bar.
    fn has_dots(&self, item: u64, cx: &App) -> bool {
        let names = self.area.read(cx).names();
        self.view.links != LinksAs::Off
            && names.is_some_and(|names| self.view.new_link(names).is_some())
            && self.can_link(item, cx)
    }

    /// The dots at the ends of a bar, to draw a link from. They show with the pointer or the
    /// keyboard there.
    pub(super) fn handles(
        &self,
        row: usize,
        item: u64,
        (left, right, is_mark): (f32, f32, bool),
        is_shown: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can = self.held.is_none() && self.has_dots(item, cx);
        // The dot that someone holds stays.
        let is_held = |it: &Joining| it.item == item;
        if !can || self.joining.as_ref().is_some_and(|it| !is_held(it)) {
            return None;
        }
        let is_shown = is_shown || self.joining.is_some();
        let group = SharedString::from(format!("bar-{row}"));
        let roles = cx.roles();
        let handle = |at_start: bool, cx: &mut Context<Self>| {
            let dot = div()
                .size_2p5()
                .rounded_full()
                .bg(roles.page)
                .border_2()
                .border_color(roles.accent_text);
            let handle = h_flex()
                .id((
                    if at_start {
                        "link-start"
                    } else {
                        "link-end-dot"
                    },
                    row,
                ))
                .absolute()
                .top_0()
                .h_full()
                .w(px(HANDLE))
                .justify_center()
                .cursor_crosshair()
                .child(dot)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.table.update(cx, |table, cx| table.choose_row(row, cx));
                        this.focus.focus(window, cx);
                        this.joining = Some(Joining {
                            item,
                            taken: event.position,
                            at: event.position,
                            at_start,
                            is_drag: false,
                        });
                        cx.notify();
                    }),
                )
                // A click here isn't one on the line.
                .on_click(|_, _, cx| cx.stop_propagation());
            let handle = match at_start {
                true => handle.left_0(),
                false => handle.right_0(),
            };
            let handle = match self.joining.is_none() {
                true => handle.tooltip(|window, cx| Tooltip::new("Drag to link").build(window, cx)),
                false => handle,
            };
            let handle = match is_shown {
                true => handle,
                false => unseen(handle).group_hover(group.clone(), seen),
            };
            handle.test_support().into_any_element()
        };
        let mut handles = vec![handle(true, cx)];
        // The name of a dot is at its right.
        if !is_mark {
            handles.push(handle(false, cx));
        }
        let around = div()
            .absolute()
            .top_0()
            .h_full()
            .left(px(left - HANDLE))
            .w(px(right - left + 2. * HANDLE))
            .group(group)
            .children(handles);
        Some(around.into_any_element())
    }

    /// The row and work item at this place in the window.
    fn row_at(&self, at: Point<Pixels>, cx: &App) -> Option<(usize, u64)> {
        if !self.bounds.contains(&at) {
            return None;
        }
        let y = f32::from(at.y - self.bounds.top()) + self.scrolled(cx);
        let row = (y / f32::from(ROW)).floor().max(0.) as usize;
        Some((row, self.table.read(cx).id_at(row, cx)?))
    }

    /// The edit for the link in the hand when it is dropped on this work item, or why it can't be.
    fn link_to(&self, to: u64, cx: &App) -> Result<Step, &'static str> {
        const NO: &str = "You can't link this one";
        let area = self.area.read(cx);
        let known = self.joining.as_ref().zip(area.index()).zip(area.names());
        let Some(((joining, index), names)) = known else {
            return Err(NO);
        };
        let Some(kind) = self.view.new_link(names) else {
            return Err(NO);
        };
        // A new one is only on the side that it was made from.
        let has = |one: u64, other: u64| {
            let links = index.item(one).map(Facts::links).unwrap_or_default();
            links
                .iter()
                .any(|it| it.other == other && kind["id"] == *it.kind)
        };
        if has(joining.item, to) || has(to, joining.item) {
            return Err("Linked already");
        }
        let step = connect(joining.item, to, &self.data.spans, kind, index);
        // Jira looks at the one that blocks.
        match self.can_link(step.item, cx) {
            true => Ok(step),
            false => Err(NO),
        }
    }

    /// The row that the link in the hand is over, unless it is its own.
    pub(super) fn join_row(&self, cx: &App) -> Option<(usize, u64)> {
        let joining = self.joining.as_ref().filter(|it| it.is_drag)?;
        self.row_at(joining.at, cx)
            .filter(|(_, item)| *item != joining.item)
    }

    pub(super) fn can_join(&self, item: u64, cx: &App) -> bool {
        self.link_to(item, cx).is_ok()
    }

    /// The line to the pointer, and what dropping it there does.
    pub(super) fn draw_joining(&self, cx: &App) -> Vec<AnyElement> {
        let Some(joining) = self.joining.as_ref().filter(|it| it.is_drag) else {
            return Vec::new();
        };
        let to = joining.at - self.bounds.origin;
        let row = self
            .table
            .read(cx)
            .places(cx)
            .get(&joining.item)
            .map(|it| it.0);
        let bar = row.and_then(|row| Some((row, self.bar_at(row, cx)?)));
        let from = bar.map(|(row, (left, right, _))| {
            let x = match joining.at_start {
                true => left - HANDLE / 2.,
                false => right + HANDLE / 2.,
            };
            let y = (row as f32 + 0.5) * f32::from(ROW) - self.scrolled(cx);
            point(px(x), px(y))
        });
        let colour = cx.roles().accent_text;
        let line = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let Some(from) = from else { return };
                let mut path = PathBuilder::stroke(px(2.));
                path.move_to(bounds.origin + from);
                path.line_to(bounds.origin + to);
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            },
        );
        let mut all = vec![line.absolute().size_full().into_any_element()];
        let Some((_, item)) = self.join_row(cx) else {
            return all;
        };
        let key = |item: u64| {
            let facts = self.facts(item, cx);
            facts.map_or_else(String::new, |it| shown_key(&it.key).to_string())
        };
        // The dates decide which one blocks, so it says so before someone lets go.
        let text = match self.link_to(item, cx) {
            Ok(Step {
                item,
                change: Change::Link { kind, other, .. },
                ..
            }) => {
                let relation = self.relation(kind["id"].as_str().unwrap_or_default(), cx);
                format!("{} {relation} {}", key(item), key(other.id))
            }
            Ok(_) => return all,
            Err(why) => why.into(),
        };
        // Beside the pointer, and never out of view or below the tools in the corner.
        let is_right = f32::from(to.x) > self.width() - 200.;
        let is_near_tools = f32::from(to.x) > self.width() - 520.;
        let room = if is_near_tools { 90. } else { 44. };
        let height = f32::from(self.bounds.size.height);
        let is_low = f32::from(to.y) > height - room;
        let tag = div()
            .id("join-words")
            .aria_label(text.clone())
            .absolute()
            .px_1p5()
            .py_0p5()
            .rounded(cx.theme().radius)
            .bg(cx.roles().menu)
            .shadow(raised_shadow(cx))
            .text_xs()
            .whitespace_nowrap()
            .child(text);
        let tag = match is_low {
            true => tag.bottom(px(height) - to.y + px(8.)),
            false => tag.top(to.y + px(12.)),
        };
        let tag = match is_right {
            true => tag.right(px(self.width()) - to.x + px(8.)),
            false => tag.left(to.x + px(12.)),
        };
        all.push(tag.test_support().into_any_element());
        all
    }

    pub(super) fn move_link(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(joining) = &mut self.joining {
            let from = at - joining.taken;
            let far = f32::from(from.x).hypot(f32::from(from.y));
            joining.at = at;
            joining.is_drag |= far > WOBBLE;
            cx.notify();
        }
    }

    /// Makes the link, or asks for the other one when the pointer didn't move.
    pub(super) fn drop_link(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_link(at, cx);
        let over = self.join_row(cx);
        let step = over.and_then(|(_, item)| self.link_to(item, cx).ok());
        let Some(joining) = self.joining.take() else {
            return;
        };
        cx.notify();
        if !joining.is_drag {
            let shell = self.shell.clone();
            let item = joining.item;
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |shell, cx| shell.choose_link(item, window, cx));
            });
        } else if let Some(step) = step {
            cx.emit(TimelineEvent::Link(Box::new(step)));
        }
    }

    pub(super) fn is_joining(&self) -> bool {
        self.joining.as_ref().is_some_and(|it| it.is_drag)
    }

    /// The rows of the ends of every line in view, for tests.
    #[cfg(test)]
    pub fn lines_now(&self, cx: &App) -> Vec<(String, bool, bool)> {
        let lines = self.lines_in_view(cx).into_iter();
        let lines = lines.map(|it| (self.words_of(&it.links, cx), it.late, it.arrow));
        lines.collect()
    }

    /// For a picture: the rows at both ends of each line, whether it is late, and has an arrow.
    pub(super) fn all_lines(&self, rows: Range<usize>) -> Vec<(usize, usize, bool, bool)> {
        let Some(net) = self
            .net
            .as_ref()
            .filter(|_| self.view.links == LinksAs::Lines)
        else {
            return Vec::new();
        };
        let lines = net.lines.iter();
        let lines = lines.filter(|it| rows.contains(&it.from) && rows.contains(&it.to));
        let lines = lines.map(|it| {
            let has = |what: fn(&Dependency) -> bool| it.links.iter().any(|at| what(&net.all[*at]));
            (
                it.from,
                it.to,
                has(|link| link.late),
                has(|link| link.arrow),
            )
        });
        lines.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn around_the_rows_between() {
        // Down to the row of the second bar, and then to it.
        assert_eq!(
            route((100., 18.), (200., 90.), 36.),
            [(100., 18.), (118., 18.), (118., 90.), (200., 90.)]
        );
        // One that starts earlier is reached along the line above its row, or below it.
        let down = route((100., 18.), (60., 90.), 36.);
        assert_eq!(down[2..5], [(118., 72.), (42., 72.), (42., 90.)]);
        let up = route((100., 90.), (60., 18.), 36.);
        assert_eq!(up[2..5], [(118., 36.), (42., 36.), (42., 18.)]);
    }

    #[test]
    fn past_the_name_of_a_dot() {
        let dot = (93., 107., true);
        let straight = way(dot, 18., (200., 90.), 36.);
        assert_eq!(straight, [(100., 25.), (100., 90.), (200., 90.)]);
        let back = way(dot, 90., (60., 18.), 36.);
        assert_eq!(
            back,
            [(100., 83.), (100., 36.), (42., 36.), (42., 18.), (60., 18.)]
        );
    }

    #[test]
    fn far_away_comes_closer() {
        assert_eq!(closer(50., 100.), 50.);
        for at in [-100_000., 100_000.] {
            let near = closer(at, 100.);
            assert!(
                (-MARGIN - 8.0..=100. + MARGIN + 8.).contains(&near),
                "{near}"
            );
            assert_eq!((near - at) % 8., 0.);
        }
    }

    #[test]
    fn distance_to_a_part() {
        assert_eq!(distance((5., 3.), ((0., 0.), (10., 0.))), 3.);
        assert_eq!(distance((13., 4.), ((10., 0.), (0., 0.))), 5.);
    }
}
