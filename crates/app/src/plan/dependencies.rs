//! The dependencies in a plan as tiles: what blocks something is left of it, with a line between
//! them. Only the tiles in view are drawn.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use chrono::{Datelike, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    MouseButton, Pixels, Point, Render, Role, ScrollHandle, SharedString, Stateful, Subscription,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        scroll::{ScrollableElement, ScrollbarAxis},
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    jql::Names,
    model::RefKind,
    month::fits,
    plan::{GroupBy, Lifted, Opened, Tile, tiles},
    query::{Basic, Choice, FieldFilter},
    spans::Span,
    timeline::{Dependency, TimelineView, dependencies},
};

use super::PlanScreen;
use crate::{
    all_work::basic::InSpaces,
    board::{
        BoardArea,
        card::{shown_key, summary, work_type_of},
    },
    filter_bar::{FilterBar, FilterChanged},
    shell::{Shell, thousands},
    shortcuts::TILES,
    space::summary::pressed,
    theme::{ActiveRoles, raised_shadow},
    timeline::{
        category,
        lines::{DASHES, Look, MEANINGS, Place, line_colour, paint, route, sample},
    },
    ui::{Lozenge, name},
};

/// Whether the tab shows.
pub const READY: bool = true;

const WIDTH: f32 = 232.;
const HEIGHT: f32 = 76.;
/// Between two columns, with room for "12 links".
const BESIDE: f32 = 112.;
const BELOW: f32 = 16.;
/// Around everything.
const EDGE: f32 = 16.;
/// The name of a group, above its tiles.
const HEAD: f32 = 36.;
/// How far out of view tiles are drawn already.
const MARGIN: f32 = 200.;
/// A line that stands for other links than one between its two tiles.
const DOTS: [Pixels; 2] = [px(1.5), px(4.)];
const SUM_HEIGHT: f32 = 20.;

const GROUPS: [(&str, Option<GroupBy>); 5] = [
    ("None", None),
    ("Team", Some(GroupBy::Team)),
    ("Sprint", Some(GroupBy::Sprint)),
    ("Space", Some(GroupBy::Space)),
    ("Parent", Some(GroupBy::Parent)),
];

struct Group {
    name: SharedString,
    /// Its first row.
    row: usize,
    count: usize,
}

/// What the plan and the choices gave.
struct Known {
    from: Arc<Opened>,
    tiles: Vec<Tile>,
    lines: Vec<Lifted>,
    groups: Vec<Group>,
    /// By work item.
    places: HashMap<u64, usize>,
    /// Links there are without the filters.
    all: usize,
    size: (usize, usize),
}

pub struct DependenciesPage {
    plan: WeakEntity<PlanScreen>,
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    search: Entity<InputState>,
    bar: Entity<FilterBar>,
    filters: Vec<FieldFilter>,
    /// The ids of the types of links. `None` is "Blocks".
    kinds: Option<Vec<String>>,
    group: Option<GroupBy>,
    level: u8,
    known: Option<Known>,
    /// The tile that the keyboard is on.
    current: Option<u64>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Where the tiles are, in the last frame.
    view: Rc<Cell<Bounds<Pixels>>>,
    _listening: [Subscription; 3],
}

impl Known {
    /// Where a row starts.
    fn top(&self, row: usize) -> f32 {
        let above = self.groups.iter().filter(|it| it.row <= row).count();
        EDGE + row as f32 * (HEIGHT + BELOW) + above as f32 * HEAD
    }

    fn at(&self, tile: &Tile) -> Place {
        let left = EDGE + tile.column as f32 * (WIDTH + BESIDE);
        (left, self.top(tile.row))
    }

    fn tile(&self, item: u64) -> Option<&Tile> {
        self.tiles.get(*self.places.get(&item)?)
    }

    /// The corners of a line, from the right of one tile to the left of another.
    fn corners(&self, line: &Lifted) -> Option<Vec<Place>> {
        let (from, to) = (self.tile(line.from)?, self.tile(line.to)?);
        let (one, other) = (self.at(from), self.at(to));
        let start = (one.0 + WIDTH, one.1 + HEIGHT / 2.);
        let end = (other.0, other.1 + HEIGHT / 2.);
        if from.column >= to.column {
            // A circle: it goes back between the rows.
            return Some(match from.row == to.row {
                true => {
                    let under = start.1 + (HEIGHT + BELOW) / 2.;
                    let (out, back) = (start.0 + 14., end.0 - 14.);
                    vec![
                        start,
                        (out, start.1),
                        (out, under),
                        (back, under),
                        (back, end.1),
                        end,
                    ]
                }
                false => route(start, end, HEIGHT + BELOW),
            });
        }
        if to.column > from.column + 1 {
            // Between the rows, because it would be hidden behind the tiles on its way.
            let down = if to.row < from.row { -1. } else { 1. };
            let between = start.1 + down * (HEIGHT + BELOW) / 2.;
            // Each row turns at its own place here too.
            let shift = (from.row % 5) as f32;
            let (out, turn) = (start.0 + 4. + shift * 2., end.0 - 10. - shift * 4.);
            return Some(vec![
                start,
                (out, start.1),
                (out, between),
                (turn, between),
                (turn, end.1),
                end,
            ]);
        }
        // Lines from tiles below each other don't turn at the same place.
        let turn = start.0 + 14. + (from.row % 5) as f32 * 5.;
        Some(vec![start, (turn, start.1), (turn, end.1), end])
    }
}

/// Such as "3 dependencies".
fn links(count: usize) -> String {
    match count {
        1 => "1 dependency".into(),
        _ => format!("{} dependencies", thousands(count as u64)),
    }
}

impl DependenciesPage {
    pub fn new(
        plan: &PlanScreen,
        this: WeakEntity<PlanScreen>,
        window: &mut Window,
        cx: &mut Context<PlanScreen>,
    ) -> Entity<DependenciesPage> {
        let (area, shell, screen) = (plan.area.clone(), plan.shell.clone(), cx.entity());
        cx.new(|cx| {
            let everywhere = Choice {
                name: String::new(),
                ids: Vec::new(),
            };
            let offers = Rc::new(InSpaces::one(area.downgrade(), everywhere));
            let bar = cx.new(|cx| FilterBar::new(offers, false, cx.focus_handle()));
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search work items"));
            let listening = [
                cx.observe(&screen, |_, _, cx| cx.notify()),
                cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                    if let InputEvent::Change = event {
                        this.changed(cx);
                    }
                }),
                cx.subscribe_in(&bar, window, |this: &mut Self, _, event, window, cx| {
                    let FilterChanged(filter) = event;
                    this.filters.retain(|it| it.field != filter.field);
                    if !filter.test.is_empty() {
                        this.filters.push(filter.clone());
                    }
                    this.show_filters(window, cx);
                    this.changed(cx);
                }),
            ];
            let mut this = DependenciesPage {
                plan: this,
                shell,
                area,
                search,
                bar,
                filters: Vec::new(),
                kinds: None,
                group: None,
                level: 0,
                known: None,
                current: None,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                // Close enough for the first frame.
                view: Rc::new(Cell::new(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: window.viewport_size(),
                })),
                _listening: listening,
            };
            this.show_filters(window, cx);
            this
        })
    }

    /// The work item that the shortcuts are about.
    pub fn current(&self) -> Option<u64> {
        self.current.filter(|_| self.known.is_some())
    }

    #[cfg(test)]
    pub fn search_state(&self) -> Entity<InputState> {
        self.search.clone()
    }

    /// A place on that tile, in the window.
    pub fn spot(&self) -> Option<Point<Pixels>> {
        let known = self.known.as_ref()?;
        let (x, y) = known.at(known.tile(self.current?)?);
        let at = self.view.get().origin + self.scroll.offset();
        Some(at + point(px(x + 8.), px(y + 24.)))
    }

    pub fn is_real(&mut self, was: u64, id: u64) {
        if self.current == Some(was) {
            self.current = Some(id);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.known = None;
        cx.notify();
    }

    fn show_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.area.read(cx).names();
        let sprint = names.and_then(|it| it.sprint_field()).map(String::from);
        let fixed = std::iter::once("project".to_string()).chain(sprint);
        let (fixed, filters) = (fixed.collect(), self.filters.clone());
        self.bar
            .update(cx, |bar, cx| bar.show(fixed, filters, window, cx));
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.filters.clear();
        self.show_filters(window, cx);
        self.changed(cx);
    }

    fn is_filtered(&self, cx: &App) -> bool {
        !self.filters.is_empty() || !self.search.read(cx).value().trim().is_empty()
    }

    /// Works the tiles out again when the plan or a choice is another one.
    fn follow(&mut self, screen: &PlanScreen, cx: &App) -> Option<()> {
        let (plan, opened) = (screen.plan.as_ref()?, screen.opened.as_ref()?);
        let names = screen.area.read(cx).names()?;
        if let Some(known) = &self.known
            && Arc::ptr_eq(&known.from, opened)
        {
            return Some(());
        }
        let usual = TimelineView::default().kinds(names);
        let chosen = self.kinds.clone().unwrap_or_else(|| usual.clone());
        let all = match chosen == usual {
            true => opened.dependencies.clone(),
            // ponytail: as on the timeline, another end outside the plan has no dates then.
            false => dependencies(
                &opened.items,
                &chosen,
                &opened.spans,
                plan.same_period,
                &opened.index,
                names,
            ),
        };
        let mut links: Vec<Dependency> = all.inside.into_iter().chain(all.outside).collect();
        let count = links.len();
        if self.is_filtered(cx) {
            let filter = Basic {
                fields: self.filters.clone(),
                text: self.search.read(cx).value().to_string(),
                ..Basic::default()
            };
            let now = Utc::now();
            let is_in = |id: u64| {
                let item = opened.index.item(id);
                item.is_some_and(|it| fits(it, &filter, names, now))
            };
            links.retain(|it| is_in(it.from) || is_in(it.to));
        }
        let (tiles, lines) = tiles(&links, self.level, self.group, opened, names);
        let mut in_order: Vec<&Tile> = tiles.iter().collect();
        in_order.sort_by_key(|it| (it.row, it.column));
        let mut groups: Vec<Group> = Vec::new();
        if let Some(by) = self.group {
            let teams = screen.team_names(cx);
            let mut last = None;
            for tile in &in_order {
                match last == Some(&tile.group) {
                    true => {
                        if let Some(group) = groups.last_mut() {
                            group.count += 1;
                        }
                    }
                    false => groups.push(Group {
                        name: group_name(by, tile.group.as_deref(), opened, names, &teams),
                        row: tile.row,
                        count: 1,
                    }),
                }
                last = Some(&tile.group);
            }
        }
        let most = |of: fn(&Tile) -> usize| tiles.iter().map(|it| of(it) + 1).max().unwrap_or(0);
        let size = (most(|it| it.column), most(|it| it.row));
        let first = in_order.first().map(|it| it.item);
        let places: HashMap<u64, usize> = tiles.iter().map(|it| it.item).zip(0..).collect();
        self.current = self.current.filter(|it| places.contains_key(it)).or(first);
        self.known = Some(Known {
            from: opened.clone(),
            tiles,
            lines,
            groups,
            places,
            all: count,
            size,
        });
        Some(())
    }

    /// What is in view, from the left top of everything: left, top, right and bottom.
    fn in_view(&self) -> [f32; 4] {
        let (at, size) = (self.scroll.offset(), self.view.get().size);
        let (left, top) = (-f32::from(at.x), -f32::from(at.y));
        [
            left,
            top,
            left + f32::from(size.width),
            top + f32::from(size.height),
        ]
    }

    /// Goes to another tile with the arrow keys.
    fn step(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(known) = &self.known else {
            return false;
        };
        let Some(now) = self.current.and_then(|it| known.tile(it)) else {
            return false;
        };
        let (column, row) = (now.column, now.row);
        let all = known.tiles.iter();
        let next = match key {
            "right" => all
                .filter(|it| it.column > column)
                .min_by_key(|it| (it.column, it.row.abs_diff(row), it.row)),
            "left" => all
                .filter(|it| it.column < column)
                .min_by_key(|it| (column - it.column, it.row.abs_diff(row), it.row)),
            "down" => all
                .filter(|it| it.row > row)
                .min_by_key(|it| (it.row, it.column.abs_diff(column))),
            "up" => all
                .filter(|it| it.row < row)
                .min_by_key(|it| (row - it.row, it.column.abs_diff(column))),
            "home" => all.min_by_key(|it| (it.row, it.column)),
            "end" => all.max_by_key(|it| (it.row, it.column)),
            _ => return false,
        };
        if let Some(next) = next {
            let (item, at) = (next.item, known.at(next));
            self.current = Some(item);
            self.bring(at);
            cx.notify();
        }
        true
    }

    /// Scrolls until a tile is in view.
    fn bring(&self, (x, y): Place) {
        let [left, top, right, bottom] = self.in_view();
        let mut offset = self.scroll.offset();
        let by = |from: f32, to: f32, first: f32, last: f32| {
            let over = (to + EDGE - last).max(0.);
            let under = (first - (from - EDGE)).max(0.);
            px(under - if under > 0. { 0. } else { over })
        };
        offset.x += by(x, x + WIDTH, left, right);
        // With the name of its group.
        offset.y += by(y - HEAD, y + HEIGHT, top, bottom);
        self.scroll.set_offset(offset);
    }

    // What is on the screen.

    fn tools(&self, screen: &Entity<PlanScreen>, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let search = Input::new(&self.search)
            .id("search-dependencies")
            .aria_label("Search work items")
            .cleanable(true)
            .prefix(
                Icon::new(IconName::Search)
                    .small()
                    .text_color(roles.text_muted),
            );
        let menu = |id: &'static str, about: &str, value: String| {
            Button::new(id)
                .ghost()
                .small()
                .dropdown_caret(true)
                .label(format!("{about}: {value}"))
        };
        let this = cx.weak_entity();
        let now = self.group;
        let named = GROUPS
            .iter()
            .find(|it| it.1 == now)
            .map_or("None", |it| it.0);
        let group = menu("group-tiles", "Group by", named.into());
        let group = group.dropdown_menu({
            let this = this.clone();
            move |menu, _, _| {
                GROUPS.into_iter().fold(menu, |menu, (name, by)| {
                    let this = this.clone();
                    let line = PopupMenuItem::new(name).checked(by == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.group = by;
                            this.changed(cx);
                        });
                    }))
                })
            }
        });

        // What is below the lowest one always stands under its parent.
        let levels = screen.read(cx).level_names(cx).into_iter();
        let levels = levels.filter_map(|(level, name)| Some((u8::try_from(level).ok()?, name)));
        let levels: Vec<(u8, String)> = levels.collect();
        let at = levels.iter().find(|it| it.0 == self.level);
        let at = at.map(|it| it.1.clone()).unwrap_or_default();
        // The menu has all of them.
        let at = match at.split(", ").collect::<Vec<_>>()[..] {
            [first, second, _, _, ..] => {
                let more = at.split(", ").count() - 2;
                format!("{first}, {second} and {more} more")
            }
            _ => at,
        };
        let level = (levels.len() > 1).then(|| {
            let (this, now) = (this.clone(), self.level);
            menu("tile-level", "Level", at).dropdown_menu(move |menu, _, _| {
                levels.iter().fold(menu, |menu, (level, name)| {
                    let (this, level) = (this.clone(), *level);
                    let line = PopupMenuItem::new(name.clone()).checked(level == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.level = level;
                            this.changed(cx);
                        });
                    }))
                })
            })
        });

        let names = self.area.read(cx).names();
        let types = names.into_iter().flat_map(|it| it.link_types());
        let types = types.map(|(id, it)| {
            let name = it["name"].as_str().unwrap_or_default().to_string();
            (id.to_string(), name)
        });
        let types: Vec<(String, String)> = types.collect();
        let usual = names.map(|it| TimelineView::default().kinds(it));
        let on = self.kinds.clone().or(usual).unwrap_or_default();
        let named = types.iter().filter(|it| on.contains(&it.0));
        let named: Vec<&str> = named.map(|it| &*it.1).collect();
        let named = match named[..] {
            [] => "None".to_string(),
            [one] => one.into(),
            _ => named.len().to_string(),
        };
        let kinds = menu("link-types", "Link type", named).dropdown_menu(move |menu, _, _| {
            types.iter().fold(menu, |menu, (id, name)| {
                let (this, id, on) = (this.clone(), id.clone(), on.clone());
                let is_on = on.contains(&id);
                let line = PopupMenuItem::new(name.clone()).checked(is_on);
                menu.item(line.on_click(move |_, _, cx| {
                    let mut new = on.clone();
                    match is_on {
                        true => new.retain(|it| *it != id),
                        false => new.push(id.clone()),
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.kinds = Some(new);
                        this.changed(cx);
                    });
                }))
            })
        });
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pb_2()
            .gap_x_2()
            .gap_y_1()
            .child(div().w(px(220.)).child(search))
            .child(self.bar.clone())
            .child(kinds)
            .child(div().flex_1())
            .children(level)
            .child(group)
    }

    /// How much there is, and what the lines mean.
    fn legend(&self, known: &Known, cx: &App) -> impl IntoElement {
        let shown = known.lines.iter().map(|it| it.links.len()).sum::<usize>();
        let late = known.lines.iter().flat_map(|it| &it.links);
        let late = late.filter(|it| it.late).count();
        let mut text = links(shown);
        if late > 0 {
            text += &format!(", {} late", thousands(late as u64));
        }
        // Only what is there.
        let plain = known.lines.iter().filter(|it| !it.is_sum());
        let meanings = MEANINGS.into_iter().filter(|(late, arrow, _)| {
            let mut all = plain.clone();
            all.any(|it| (it.late, it.arrow) == (*late, *arrow))
        });
        let mut meanings: Vec<(&'static [Pixels], bool, bool, &str)> = meanings
            .map(|(late, arrow, text)| (if late { &DASHES[..] } else { &[] }, late, arrow, text))
            .collect();
        let sums = [
            (false, "Several links, or links of the work below"),
            (true, "One of those starts too early"),
        ];
        for (late, text) in sums {
            if known.lines.iter().any(|it| it.is_sum() && it.late == late) {
                meanings.push((&DOTS, late, true, text));
            }
        }
        let meanings = meanings.into_iter().map(|(dashes, late, arrow, text)| {
            h_flex()
                .gap_1p5()
                .child(sample(dashes, late, arrow, cx))
                .child(text.to_string())
        });
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pb_2()
            .gap_x_4()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(
                div()
                    .id("count-dependencies")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .test_support()
                    .child(text),
            )
            .children(meanings)
    }

    /// Such as "AB-2 blocks AB-3, these dates overlap".
    fn words(&self, link: &Dependency, screen: &PlanScreen, cx: &App) -> String {
        let chart = screen.chart.read(cx);
        let [from, to] = [link.from, link.to].map(|it| chart.key_of(it, link, cx));
        let late = if link.late {
            ", these dates overlap"
        } else {
            ""
        };
        format!("{from} {} {to}{late}", chart.relation(&link.kind, cx))
    }

    fn tile(
        &self,
        known: &Known,
        tile: &Tile,
        screen: &PlanScreen,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (roles, item) = (cx.roles(), tile.item);
        let names = screen.area.read(cx).names()?;
        let (left, top) = known.at(tile);
        // ponytail: this goes through every line for each tile in view, which is some 30.
        let own = known.lines.iter();
        let own: Vec<&Lifted> = own.filter(|it| it.from == item || it.to == item).collect();
        let is_late = own.iter().any(|it| it.late && it.to == item);
        let facts = known.from.index.item(item);
        let link = own.iter().find_map(|it| it.links.first())?;
        let is_known = facts.is_some();
        let (key, title, icon, status, when) = match facts {
            Some(it) => {
                let kind = it.first("issuetype").map(|it| &*it.id).unwrap_or_default();
                let status = it.first("status");
                let status =
                    status.map(|named| Lozenge::new(named.name.to_string(), category(it, names)));
                let today = Utc::now().with_timezone(&names.zone()).date_naive();
                let span = known.from.spans.get(&item).cloned().unwrap_or_default();
                let when = match short_dates(&span, today) {
                    text if text.is_empty() => "No dates".into(),
                    text => text,
                };
                (
                    shown_key(&it.key).to_string(),
                    summary(it).to_string(),
                    Some(work_type_of(kind, names).icon(cx)),
                    status,
                    when,
                )
            }
            None => {
                let chart = screen.chart.read(cx);
                let end = chart.end_of(item, link, cx).unwrap_or_default();
                let title = end["fields"]["summary"].as_str().unwrap_or_default();
                let when = "Not on this computer, so without dates";
                (
                    chart.key_of(item, link, cx),
                    title.to_string(),
                    None,
                    None,
                    when.to_string(),
                )
            }
        };
        let is_here = known.from.items.contains(&item);
        let outside = (!is_here && is_known).then_some("Not in this plan");
        // For a screen reader, which has no lines.
        let said = own.iter().flat_map(|it| &it.links).take(5);
        let said: Vec<String> = said.map(|it| self.words(it, screen, cx)).collect();
        let label = [
            format!("{key} {title}"),
            when.clone(),
            outside.unwrap_or_default().into(),
            said.join(". "),
        ];
        let label: Vec<String> = label.into_iter().filter(|it| !it.is_empty()).collect();
        let is_current = self.current == Some(item);
        let is_open = screen.card.as_ref();
        let is_open = is_open.is_some_and(|(card, _)| card.read(cx).item == item);
        let box_: Stateful<Div> = div().id(("tile", item));
        let box_ = pressed(box_, cx)
            .bg(if is_open {
                roles.selected
            } else {
                roles.raised
            })
            .rounded(cx.theme().radius_lg)
            .shadow(raised_shadow(cx))
            .aria_label(label.join(". "))
            .when(is_current, |it| {
                it.track_focus(&self.focus.clone().tab_stop(true))
            })
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .px_3()
            .py_2()
            // There is nothing to open.
            .when(!is_known, |it| it.role(Role::Note).cursor_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose(item, window, cx);
                if !is_known {
                    return;
                }
                let open =
                    move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                        shell.open_item(item, window, cx);
                    };
                super::page::with_shell(&this.shell, open, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &gpui_kit::MouseDownEvent, window, cx| {
                    this.choose(item, window, cx);
                    let at = press.position;
                    let menu =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.choose_at(at, Shell::open_card_menu, item, window, cx);
                        };
                    super::page::with_shell(&this.shell, menu, window, cx);
                }),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .h_5()
                            .gap_1p5()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .children(icon)
                            .child(div().flex_1().min_w_0().truncate().child(key))
                            .children(status.map(|it| div().max_w(px(110.)).child(it))),
                    )
                    .child(
                        div()
                            .text_sm()
                            .when(!is_here, |it| it.text_color(roles.text_muted))
                            .child(name("tile-name", title)),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(match is_late {
                                true => roles.danger,
                                false => roles.text_muted,
                            })
                            .children(is_late.then(|| Icon::new(IconName::TriangleAlert).size_3()))
                            .child(name(
                                "tile-dates",
                                match outside {
                                    Some(outside) => format!("{outside}, {when}"),
                                    None => when,
                                },
                            )),
                    ),
            );
        Some(box_.test_support().into_any_element())
    }

    fn choose(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.current = Some(item);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The button on a line that stands for several, with the list behind it.
    fn sum(
        &self,
        at: usize,
        line: &Lifted,
        place: Place,
        screen: &PlanScreen,
        cx: &Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let count = match line.links.len() {
            1 => "1 link".to_string(),
            count => format!("{count} links"),
        };
        let chart = screen.chart.read(cx);
        let words = line.links.iter().map(|link| {
            let [from, to] = [link.from, link.to].map(|it| {
                let title = known_title(&screen.opened, it);
                (
                    title.is_some().then_some(it),
                    chart.key_of(it, link, cx),
                    title,
                )
            });
            (from, chart.relation(&link.kind, cx), to, link.late)
        });
        let words: Rc<[_]> = words.collect();
        let late = match line.late {
            true => ", late",
            false => "",
        };
        let ends = [line.from, line.to].map(|it| {
            let facts = screen.opened.as_ref().and_then(|it_| it_.index.item(it));
            facts.map_or("work elsewhere".to_string(), |it| {
                shown_key(&it.key).to_string()
            })
        });
        // One tab stop for all tiles, and then the links of the one that the keyboard is on.
        let is_current = [line.from, line.to].map(Some).contains(&self.current);
        let button = Button::new(("sum", at))
            .xsmall()
            .tab_stop(is_current)
            .accessibility_label(format!("{count} from {} to {}{late}", ends[0], ends[1]))
            .child(
                h_flex()
                    .gap_1()
                    .text_color(line_colour(line.late, roles))
                    .children(
                        line.late
                            .then(|| Icon::new(IconName::TriangleAlert).size_3()),
                    )
                    .child(count),
            );
        let shell = self.shell.clone();
        let list = Popover::new(("sum-links", at))
            .trigger(button)
            .content(move |_, _, cx| {
                let roles = cx.roles();
                let (danger, muted) = (roles.danger, roles.text_muted);
                let rows = words
                    .iter()
                    .enumerate()
                    .map(|(at, (from, relation, to, late))| {
                        let end = |side: usize,
                                       (item, key, title): &(
                                Option<u64>,
                                String,
                                Option<String>,
                            )| {
                                let title = title.clone().unwrap_or_default();
                                let shell = shell.clone();
                                let open = item.map(|item| {
                                    Button::new(("sum-end", at * 2 + side))
                                        .link()
                                        .xsmall()
                                        .label(key.clone())
                                        .accessibility_label(format!("Open {key} {title}"))
                                        .on_click(move |_, window, cx| {
                                            let open =
                                    move |shell: &mut Shell,
                                          window: &mut Window,
                                          cx: &mut Context<Shell>| {
                                        shell.open_item(item, window, cx);
                                    };
                                            super::page::with_shell(&shell, open, window, cx);
                                        })
                                });
                                // What isn't on this computer can't open.
                                let plain =
                                    item.is_none().then(|| div().text_xs().child(key.clone()));
                                h_flex()
                                    .gap_2()
                                    .children(open)
                                    .children(plain)
                                    .child(name("sum-title", title))
                            };
                        let late = late.then(|| {
                            h_flex()
                                .gap_1()
                                .text_color(danger)
                                .child(Icon::new(IconName::TriangleAlert).size_3())
                                .child("These dates overlap")
                        });
                        v_flex()
                            .id(("sum-link", at))
                            .role(Role::ListItem)
                            .gap_0p5()
                            .child(end(0, from))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(relation.clone())
                                    .children(late),
                            )
                            .child(end(1, to))
                    });
                v_flex()
                    .id("sum-list")
                    .role(Role::List)
                    .aria_label("Links")
                    .w(px(340.))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .gap_4()
                    .text_sm()
                    .children(rows)
                    .test_support()
            });
        div()
            .absolute()
            .left(px(place.0))
            .top(px(place.1))
            // The line stops at it. A button lets some of it through.
            .rounded(cx.theme().radius)
            .bg(roles.page)
            .child(list)
            .into_any_element()
    }

    fn drawing(&self, known: &Known, screen: &PlanScreen, cx: &Context<Self>) -> AnyElement {
        let [left, top, right, bottom] = self.in_view();
        let is_near = |from: Place, to: Place| {
            to.0 >= left - MARGIN
                && from.0 <= right + MARGIN
                && to.1 >= top - MARGIN
                && from.1 <= bottom + MARGIN
        };
        let shown = known.tiles.iter().filter(|it| {
            let (x, y) = known.at(it);
            // The one with the keyboard has to be there for that.
            is_near((x, y), (x + WIDTH, y + HEIGHT)) || self.current == Some(it.item)
        });
        let shown: Vec<AnyElement> = shown
            .filter_map(|it| self.tile(known, it, screen, cx))
            .collect();
        let mut lines: Vec<(Vec<Place>, bool, bool, bool)> = Vec::new();
        let (mut sums, mut taken) = (Vec::new(), HashSet::new());
        for (at, line) in known.lines.iter().enumerate() {
            let Some(corners) = known.corners(line) else {
                continue;
            };
            let side = |of: fn(&Place) -> f32, pick: fn(f32, f32) -> f32| {
                corners.iter().map(of).reduce(pick).unwrap_or_default()
            };
            let first = (side(|it| it.0, f32::min), side(|it| it.1, f32::min));
            let last = (side(|it| it.0, f32::max), side(|it| it.1, f32::max));
            if line.is_sum() {
                // In the gap where the line turns. Another one there moves it down.
                let mut x = corners[0].0 + BESIDE - 76.;
                let mut y = (corners[1].1 + corners[2].1 - SUM_HEIGHT) / 2.;
                if let [_, _, bend, back, ..] = corners[..]
                    && corners.len() > 4
                {
                    // On the part between the rows, just after the bend.
                    y = bend.1 - SUM_HEIGHT / 2.;
                    if back.0 < bend.0 {
                        x = corners[0].0 + 4.;
                    }
                }
                let slot = |y: f32| (x.to_bits(), (y / SUM_HEIGHT) as i64);
                while !taken.insert(slot(y)) {
                    y += SUM_HEIGHT;
                }
                if is_near((x, y), (x + 76., y + SUM_HEIGHT)) {
                    sums.push(self.sum(at, line, (x, y), screen, cx));
                }
            }
            if is_near(first, last) {
                lines.push((corners, line.late, line.is_sum(), line.arrow));
            }
        }
        let heads = known.groups.iter().enumerate();
        let heads = heads.filter_map(|(at, group)| {
            let y = known.top(group.row) - HEAD;
            if !is_near((left, y), (right, y + HEAD)) {
                return None;
            }
            let count = match group.count {
                1 => "1 work item".to_string(),
                count => format!("{} work items", thousands(count as u64)),
            };
            Some(
                h_flex()
                    .id(("tile-group", at))
                    .role(Role::Heading)
                    .aria_label(format!("{}, {count}", group.name))
                    .absolute()
                    // It stays in view when someone scrolls to the right.
                    .left(px(left + EDGE))
                    .max_w(px(right - left - 2. * EDGE))
                    .top(px(y))
                    .h(px(HEAD - 4.))
                    .gap_2()
                    .text_sm()
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name("group-name", group.name.clone())),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(cx.roles().text_muted)
                            .child(count),
                    )
                    .test_support(),
            )
        });
        let heads: Vec<_> = heads.collect();
        let (columns, rows) = known.size;
        let width = 2. * EDGE + columns as f32 * (WIDTH + BESIDE) - BESIDE;
        let height = known.top(rows) + EDGE;
        let (scroll, view) = (self.scroll.clone(), self.view.clone());
        let this = cx.weak_entity();
        let roles = cx.roles();
        let painting = canvas(
            move |bounds, _, cx| {
                // Tiles at the edges come with the next frame when there is more room.
                if view.replace(bounds).size != bounds.size {
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            },
            move |bounds, _, window, _| {
                // They scroll along with the tiles, that lie over them.
                let at = scroll.offset();
                let area = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let lines = lines.iter().map(|(corners, late, is_sum, arrow)| {
                    let corners = corners.iter();
                    let corners = corners.map(|(x, y)| (x + f32::from(at.x), y + f32::from(at.y)));
                    (corners.collect::<Vec<_>>(), *late, *is_sum, *arrow)
                });
                let lines: Vec<_> = lines.collect();
                for late in [false, true] {
                    for is_sum in [false, true] {
                        let alike = lines.iter();
                        let alike = alike.filter(|it| (it.1, it.2) == (late, is_sum));
                        let look = Look {
                            width: 1.5,
                            dashes: match (is_sum, late) {
                                (true, _) => &DOTS,
                                (_, true) => &DASHES,
                                _ => &[],
                            },
                            colour: line_colour(late, roles),
                        };
                        paint(
                            alike.map(|it| (&*it.0, it.3)),
                            look,
                            area,
                            bounds.origin,
                            window,
                        );
                    }
                }
            },
        );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(painting.absolute().size_full())
            .child(
                div()
                    .id("tiles")
                    .role(Role::Group)
                    .aria_label("Dependencies")
                    .key_context(TILES)
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                        let keys = &event.keystroke;
                        if !keys.modifiers.modified() && this.step(&keys.key, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .relative()
                            .w(px(width.max(0.)))
                            .h(px(height))
                            .children(heads)
                            .children(shown)
                            .children(sums),
                    )
                    .test_support(),
            )
            .scrollbar(&self.scroll, ScrollbarAxis::Both)
            .into_any_element()
    }

    /// Instead of the tiles.
    fn nothing(&self, known: &Known, cx: &Context<Self>) -> AnyElement {
        let is_filtered = known.all > 0 && self.is_filtered(cx);
        let (title, text) = match (known.all, is_filtered) {
            (_, true) => (
                "No dependencies match",
                "Neither side of a link has what you filter on.",
            ),
            (0, _) => (
                "No dependencies",
                "Work that blocks other work shows up here. Link work items on the timeline, or \
                 choose another link type.",
            ),
            _ => (
                "No dependencies between these",
                "Every link is inside one of the work items at this level. Choose a lower level.",
            ),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let empty = Empty::new().header(header).when(is_filtered, |empty| {
            let clear = Button::new("clear-filters").label("Clear filters");
            let clear = clear.on_click(cx.listener(|this, _, window, cx| {
                this.clear(window, cx);
            }));
            empty.content(EmptyContent::new().child(h_flex().justify_center().child(clear)))
        });
        div()
            .id("no-tiles")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .flex_1()
            .min_h_0()
            .child(empty)
            .test_support()
            .into_any_element()
    }
}

/// Such as "11 Dec to 22 Jan 2027". Whole months don't fit on a tile.
fn short_dates(span: &Span, today: NaiveDate) -> String {
    let day = |side: Option<(NaiveDate, _)>| {
        let (day, _) = side?;
        let format = match day.year() == today.year() {
            true => "%-d %b",
            false => "%-d %b %Y",
        };
        Some(day.format(format).to_string())
    };
    match (day(span.start), day(span.end)) {
        (Some(start), Some(end)) => format!("{start} to {end}"),
        (Some(start), None) => format!("From {start}"),
        (None, Some(end)) => format!("Until {end}"),
        (None, None) => String::new(),
    }
}

/// `None` for one that isn't on this computer.
fn known_title(opened: &Option<Arc<Opened>>, item: u64) -> Option<String> {
    let facts = opened.as_ref()?.index.item(item);
    facts.map(|it| summary(it).to_string())
}

fn group_name(
    by: GroupBy,
    id: Option<&str>,
    opened: &Opened,
    names: &Names,
    teams: &HashMap<String, SharedString>,
) -> SharedString {
    let Some(id) = id else {
        return match by {
            GroupBy::Team => "No team",
            GroupBy::Sprint => "No sprint",
            GroupBy::Space => "No space",
            GroupBy::Parent => "No parent",
        }
        .into();
    };
    let thing = |kind| Some(SharedString::from(names.thing(kind, id)?.0.to_string()));
    let name = match by {
        GroupBy::Team => teams.get(id).cloned(),
        GroupBy::Sprint => thing(RefKind::Sprint),
        GroupBy::Space => thing(RefKind::Space),
        GroupBy::Parent => {
            let item = id.parse().ok().and_then(|id| opened.index.item(id));
            item.map(|it| format!("{} {}", shown_key(&it.key), summary(it)).into())
        }
    };
    name.unwrap_or("Not on this computer".into())
}

impl Focusable for DependenciesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DependenciesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(screen) = self.plan.upgrade() else {
            return div().into_any_element();
        };
        self.follow(screen.read(cx), cx);
        let tools = self.tools(&screen, cx).into_any_element();
        let content = self.known.as_ref().map(|known| {
            let content = match known.tiles.is_empty() {
                true => self.nothing(known, cx),
                false => self.drawing(known, screen.read(cx), cx),
            };
            let legend =
                (!known.tiles.is_empty()).then(|| self.legend(known, cx).into_any_element());
            (legend, content)
        });
        let (legend, content) = content.unzip();
        v_flex()
            .id("plan-dependencies")
            .aria_label("Dependencies")
            .size_full()
            .child(tools)
            .children(legend.flatten())
            .children(content)
            .test_support()
            .into_any_element()
    }
}
