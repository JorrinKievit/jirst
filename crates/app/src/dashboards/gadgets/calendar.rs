//! A month, with work items and versions on their days.

use chrono::{Datelike, Days, Months, NaiveDate};
use gpui_kit::{
    Anchor, AnyElement, App, Context, FontWeight, IntoElement, Pixels, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px, rems,
};
use jirst_core::dashboards::{Filled, Setup, VersionOn};

use super::{Around, Fits, Follow, GadgetSize, GadgetView, link, press, to_all_work};
use crate::{
    board::card::{shown_key, summary},
    dashboards::{both, gadget::GadgetFrame},
    theme::ActiveRoles,
    ui::Hint,
    window_tabs::opens::*,
};

/// Always this many, so nothing moves from month to month.
const WEEKS: u64 = 6;
/// From this width a day has room for a key and the start of a summary.
const NAMES: Pixels = px(860.);
/// How many work items a day has room for then.
const FEW: usize = 2;
const HEAD: f32 = 32.;
const DAY_NAMES: f32 = 20.;
/// The least height of a day on a wallboard.
const DAY: f32 = 21.;

/// The first week, how many, and if the month is above them. With little room the weeks from now
/// on matter most.
fn weeks_in(height: Pixels, needed: u64, now: u64) -> (u64, u64, bool) {
    let room = f32::from(height) - DAY_NAMES;
    let has_head = room >= HEAD + DAY;
    let room = if has_head { room - HEAD } else { room };
    let shown = ((room / DAY) as u64).clamp(1, needed);
    (now.min(needed - shown), shown, has_head)
}

#[derive(Default)]
pub struct Calendar {
    /// How many months from this one.
    month: i32,
}

impl Calendar {
    fn first(&self, today: NaiveDate) -> NaiveDate {
        let first = today.with_day(1).unwrap_or(today);
        let by = Months::new(self.month.unsigned_abs());
        let moved = match self.month < 0 {
            true => first.checked_sub_months(by),
            false => first.checked_add_months(by),
        };
        moved.unwrap_or(first)
    }
}

/// The work items with this date on this day, of what the gadget is about.
fn on(day: NaiveDate, around: &Around) -> Option<String> {
    let field = around.setup.date_field.as_deref().unwrap_or("duedate");
    let field = match field.strip_prefix("customfield_") {
        Some(number) => format!("cf[{number}]"),
        None if field == "resolutiondate" => "resolved".into(),
        None => field.into(),
    };
    let next = day.checked_add_days(Days::new(1))?;
    // Some of these fields have a time too.
    let on = format!("{field} >= \"{day}\" AND {field} < \"{next}\"");
    both(around.jql.as_deref()?, &on)
}

impl GadgetView for Calendar {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(405.)
    }

    fn go_to(&mut self, month: i32) {
        self.month = month;
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Calendar { items, versions } = filled else {
            return div().into_any_element();
        };
        let names = &around.known.names;
        let today = around.now.with_timezone(&names.zone()).date_naive();
        let first = self.first(today);
        let before = first.weekday().days_since(names.week_start());
        let start = first - Days::new(before.into());
        let is_wall = around.size == GadgetSize::Wallboard;
        // Room is short there, and nothing moves when the month turns.
        let needed = (u64::from(before) + u64::from(first.num_days_in_month())).div_ceil(7);
        let (from, shown, has_head) = match is_wall {
            true => weeks_in(around.height, needed, (today - start).num_days() as u64 / 7),
            false => (0, WEEKS, true),
        };
        let title = SharedString::from(first.format("%B %Y").to_string());
        let go = |id: &'static str, label: &'static str, to: i32| {
            Button::new(id)
                .ghost()
                .xsmall()
                .tooltip(label)
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.with_view(|view| view.go_to(to), cx);
                }))
        };
        let step = |id: &'static str, label: &'static str, to: i32, icon: IconName| {
            Follow::new(id, go(id, label, to).icon(icon), around)
        };
        let head = h_flex()
            .h(rems(HEAD / 16.))
            .flex_shrink_0()
            .gap_1()
            .child(
                div()
                    .id("month")
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .test_support()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(self.month != 0, |head| {
                let today = go("this-month", "Go to this month", 0).label("Today");
                head.child(Follow::new("this-month", today, around))
            })
            .when(!is_wall, |head| {
                let (back, on) = (self.month - 1, self.month + 1);
                let (left, right) = (IconName::ChevronLeft, IconName::ChevronRight);
                head.child(step("previous-month", "Previous month", back, left))
                    .child(step("next-month", "Next month", on, right))
            });
        let day_names = (0..7).map(|at| {
            let day = (start + Days::new(at)).format("%a").to_string();
            div().flex_1().min_w_0().px_1().child(day)
        });
        let day_names = h_flex()
            .h(rems(if is_wall { DAY_NAMES } else { 24. } / 16.))
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .children(day_names);
        let weeks = (from..from + shown).map(|week| {
            let days = (0..7).map(|at| {
                let day = start + Days::new(week * 7 + at);
                let from = items.partition_point(|(it, _)| *it < day);
                let to = items.partition_point(|(it, _)| *it <= day);
                let items: Vec<u64> = items[from..to].iter().map(|(_, id)| *id).collect();
                let due = versions.iter().filter(|it| it.day == day);
                let due: Vec<_> = due.cloned().collect();
                let is_faint = day.month() != first.month();
                cell(day, (day == today, is_faint), &items, &due, around, cx)
            });
            h_flex()
                .items_stretch()
                .when(is_wall, |week| week.flex_1().min_h_0())
                .children(days.collect::<Vec<_>>())
        });
        let weeks = v_flex()
            .when(is_wall, |weeks| weeks.flex_1().min_h_0())
            .border_t_1()
            .border_l_1()
            .border_color(cx.roles().line)
            .children(weeks.collect::<Vec<_>>());
        v_flex()
            .when(is_wall, |all| all.size_full())
            .when(has_head, |all| all.child(head))
            .child(day_names)
            .child(weeks)
            .into_any_element()
    }
}

fn cell(
    day: NaiveDate,
    (is_today, is_faint): (bool, bool),
    items: &[u64],
    versions: &[VersionOn],
    around: &Around,
    cx: &App,
) -> AnyElement {
    if around.size == GadgetSize::Wallboard {
        return cell_on_wall(day, (is_today, is_faint), items, versions, around, cx);
    }
    let roles = cx.roles();
    let is_wide = around.width >= NAMES;
    let number = div()
        .text_xs()
        .text_color(match (is_today, is_faint) {
            (true, _) => roles.accent_text,
            (_, true) => roles.text_muted,
            _ => roles.text,
        })
        .when(is_today, |it| it.font_weight(FontWeight::SEMIBOLD))
        .child(day.day().to_string());
    let due = (!versions.is_empty()).then(|| {
        let names: Vec<_> = versions.iter().map(|it| &*it.name).collect();
        let names = names.join(", ");
        let id = SharedString::from(format!("versions-{day}"));
        let button = Button::new(id.clone())
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Tag).text_color(roles.note))
            .accessibility_label(format!("Releases: {names}"));
        let (shell, versions) = (around.shell.clone(), versions.to_vec());
        let open = move |it: &VersionOn, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                shell.open_version(&it.space, &it.id, window, cx);
            });
        };
        if let [one] = &versions[..] {
            let one = one.clone();
            let button = button.tooltip(names);
            let button = button.on_open(move |_, window, cx| open(&one, window, cx));
            return Follow::new(id, button, around).into_any_element();
        }
        let menu =
            button
                .hint(names)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    versions.iter().fold(menu, |menu, it| {
                        let (it, open) = (it.clone(), open.clone());
                        let item = PopupMenuItem::new(it.name.clone());
                        menu.item(item.on_click(move |_, window, cx| open(&it, window, cx)))
                    })
                });
        menu.into_any_element()
    });
    // The rest, or all of them where there is no room for names.
    let named = match (is_wide, items.len()) {
        (false, _) => 0,
        (true, count) if count <= FEW => count,
        _ => FEW - 1,
    };
    let rest = items.len() - named;
    let rest = (rest > 0).then(|| {
        let label = match named {
            0 => rest.to_string(),
            _ => format!("+{rest}"),
        };
        let said = match items.len() {
            1 => format!("1 work item on {}", crate::releases::date(day)),
            count => format!("{count} work items on {}", crate::releases::date(day)),
        };
        let jql = on(day, around).unwrap_or_default();
        to_all_work(format!("day-{day}"), label, jql, None, around)
            .with(|it| it.xsmall().accessibility_label(said.clone()).tooltip(said))
    });
    let index = &around.known.index;
    let named = items[..named].iter().filter_map(|id| {
        let (id, item) = (*id, index.item(*id)?);
        let open = press(around, move |shell, window, cx| {
            shell.open_item(id, window, cx)
        });
        let text = format!("{} {}", shown_key(&item.key), summary(item));
        Some(link(format!("on-{day}-{id}"), text, around, open).with(|it| it.xsmall()))
    });
    v_flex()
        .id(SharedString::from(format!("cell-{day}")))
        .flex_1()
        .min_w_0()
        .h(px(58.))
        .p_1()
        .items_start()
        .overflow_hidden()
        .border_b_1()
        .border_r_1()
        .border_color(roles.line)
        .when(is_faint, |it| it.bg(roles.day_off))
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .child(number)
                .children(due),
        )
        .children(named)
        .children(rest)
        .into_any_element()
}

/// All that matters is on one line, because a day can be very low there. Names are below it when
/// the calendar is wide.
fn cell_on_wall(
    day: NaiveDate,
    (is_today, is_faint): (bool, bool),
    items: &[u64],
    versions: &[VersionOn],
    around: &Around,
    cx: &App,
) -> AnyElement {
    let roles = cx.roles();
    let is_wide = around.width >= NAMES;
    let chip = || div().flex_shrink_0().px_0p5().rounded(cx.theme().radius);
    let number = chip()
        .map(|it| match (is_today, is_faint) {
            (true, _) => it.bg(roles.accent).text_color(roles.on_accent),
            (_, true) => it.text_color(roles.text_muted),
            _ => it.text_color(roles.text),
        })
        .when(is_today, |it| it.font_weight(FontWeight::SEMIBOLD))
        .child(day.day().to_string());
    let due = (!versions.is_empty()).then(|| {
        let names: Vec<_> = versions.iter().map(|it| &*it.name).collect();
        let names = SharedString::from(names.join(", "));
        h_flex()
            .id(SharedString::from(format!("versions-{day}")))
            .role(Role::Note)
            .aria_label(format!("Releases: {names}"))
            .test_support()
            .min_w_0()
            .gap_1()
            .text_color(roles.note)
            .child(Icon::new(IconName::Tag).size_3().flex_shrink_0())
            .when(is_wide, |it| it.child(div().truncate().child(names)))
    });
    let count = (!items.is_empty()).then(|| {
        let said = match items.len() {
            1 => format!("1 work item on {}", crate::releases::date(day)),
            count => format!("{count} work items on {}", crate::releases::date(day)),
        };
        chip()
            .id(SharedString::from(format!("day-{day}")))
            .role(Role::Note)
            .aria_label(said)
            .test_support()
            .bg(roles.pressed)
            .text_color(roles.text)
            .child(items.len().to_string())
    });
    let named = items.iter().filter(|_| is_wide).filter_map(|id| {
        let item = around.known.index.item(*id)?;
        let text = format!("{} {}", shown_key(&item.key), summary(item));
        Some(div().truncate().child(text).into_any_element())
    });
    let named: Vec<_> = named.collect();
    v_flex()
        .id(SharedString::from(format!("cell-{day}")))
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .px_0p5()
        .py_0p5()
        .overflow_hidden()
        .text_xs()
        .line_height(gpui_kit::relative(1.3))
        .border_b_1()
        .border_r_1()
        .border_color(roles.line)
        .when(is_faint, |it| it.bg(roles.day_off))
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .justify_between()
                .child(number)
                .child(h_flex().min_w_0().gap_0p5().children(due).children(count)),
        )
        .when(!named.is_empty(), |cell| {
            let named = Fits::rows(named, px(0.));
            cell.child(div().flex_1().min_h_0().px_1().child(named))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_that_fit() {
        assert_eq!(weeks_in(px(300.), 5, 3), (0, 5, true));
        assert_eq!(weeks_in(px(120.), 5, 1), (1, 3, true));
        // The last days of a month still fill the room.
        assert_eq!(weeks_in(px(120.), 5, 4), (2, 3, true));
        assert_eq!(weeks_in(px(45.), 5, 3), (3, 1, false));
    }
}
