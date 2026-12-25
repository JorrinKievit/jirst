//! Gadgets that go somewhere: filters, quick links, spaces and labels.

use gpui_kit::{
    AnyElement, App, Context, Div, IntoElement, Pixels, Role, Window,
    component::{h_flex, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    dashboards::{Filled, Problem, Setup, SpaceRow, StarredFilter},
    jql::quote,
};

use super::{Around, GadgetSize, GadgetView, link, nothing, press, rows_that_fit, to_all_work};
use crate::{
    all_work::Base,
    dashboards::{both, gadget::GadgetFrame},
    screens::Screen,
    shell::thousands,
    theme::ActiveRoles,
    ui::{name, person},
    wallboard::layout::Fits,
};

/// One line of a list, with room between it and the next one.
fn row(id: String, cx: &App) -> gpui_kit::Stateful<Div> {
    h_flex()
        .id(gpui_kit::SharedString::from(id))
        .role(Role::ListItem)
        .min_h_8()
        .gap_3()
        .text_sm()
        .border_b_1()
        .border_color(cx.roles().line)
}

pub struct Links;

impl GadgetView for Links {
    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let rows: Vec<AnyElement> = match filled {
            Filled::Filters(all) if all.is_empty() => {
                return match around.size {
                    GadgetSize::Wallboard => nothing("No starred filters", cx),
                    _ => nothing("Star a filter in Jira, and it shows up here.", cx),
                };
            }
            Filled::Spaces(all) if all.is_empty() => return nothing("No spaces", cx),
            Filled::Filters(all) => all.iter().map(|it| filter(it, around, cx)).collect(),
            Filled::Spaces(all) => all.iter().map(|it| space(it, around, cx)).collect(),
            Filled::Links(all) => {
                let each = all.iter().map(|(name, jql)| {
                    let base = Some(Base::System(name.to_string()));
                    let id = format!("link-{name}");
                    let link = to_all_work(id.clone(), *name, jql.to_string(), base, around);
                    row(format!("row-{id}"), cx).child(link).into_any_element()
                });
                each.collect()
            }
            _ => Vec::new(),
        };
        let list = v_flex().id("list").role(Role::List).size_full();
        list.aria_label(around.title.clone())
            .child(rows_that_fit(rows, px(0.), around))
            .into_any_element()
    }
}

fn filter(it: &StarredFilter, around: &Around, cx: &App) -> AnyElement {
    let open = |id: String, label: String| {
        let base = Some(Base::Filter(it.id.clone()));
        to_all_work(id, label, it.jql.clone(), base, around)
    };
    let count = it.count.as_ref().map(|count| match count {
        Ok(count) => {
            let more = if count.complete { "" } else { "+" };
            let text = format!("{}{more}", thousands(count.items as u64));
            let what = if text == "1" { "item" } else { "items" };
            let label = format!("{text} work {what} in {}", it.name);
            let button = open(format!("count-{}", it.id), text);
            let button = button.with(|it| it.accessibility_label(label));
            button.into_any_element()
        }
        Err(problem) => {
            let why = match problem {
                Problem::Refused(why) => format!("Jira doesn't accept this query: {why}"),
                _ => "Only Jira can count this".into(),
            };
            let none = div()
                .id("no-count")
                .role(Role::Note)
                .aria_label(why.clone());
            none.text_color(cx.roles().text_muted)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(why.clone()).build(window, cx)
                })
                .child("–")
                .into_any_element()
        }
    });
    let title = open(format!("starred-{}", it.id), it.name.clone());
    row(format!("row-filter-{}", it.id), cx)
        .justify_between()
        .child(div().min_w_0().child(title))
        .children(count.map(|it| div().flex_shrink_0().child(it)))
        .into_any_element()
}

fn space(it: &SpaceRow, around: &Around, cx: &App) -> AnyElement {
    let id = |what: &str| format!("{what}-{}", it.id);
    let work = format!("project = {} ORDER BY created DESC", quote(&it.key));
    let title = match &it.board {
        Some(board) => {
            let board = board.clone();
            let to = press(around, move |shell, window, cx| {
                shell.open_board(&board, window, cx);
            });
            link(id("space"), it.name.clone(), around, to)
        }
        None => to_all_work(id("space"), it.name.clone(), work.clone(), None, around),
    };
    let all = to_all_work(id("space-work"), "Work items", work, None, around);
    let versions = it.has_versions.then(|| {
        let to = Screen::Releases {
            space: it.id.clone(),
            board: it.board.clone(),
            version: None,
        };
        let to = press(around, move |shell, window, cx| {
            shell.go(to.clone(), window, cx);
        });
        link(id("space-versions"), "Releases", around, to)
    });
    let lead = it.lead.as_ref().map(|lead| {
        let who = gpui_kit::SharedString::from(lead.name.clone());
        h_flex()
            .id("lead")
            .role(Role::Note)
            .aria_label(format!("Lead: {who}"))
            .min_w_0()
            .gap_1p5()
            .child(person(Some(who.clone()), cx).of(Some(lead.id.to_string())))
            .when(around.size != GadgetSize::Narrow, |it| {
                it.child(name("lead-name", who))
            })
    });
    let lead_width = match around.size {
        GadgetSize::Wide | GadgetSize::Wallboard => px(140.),
        GadgetSize::Narrow => px(24.),
    };
    let key = div()
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .child(it.key.clone());
    row(id("row-space"), cx)
        .child(
            h_flex()
                .flex_1()
                .min_w(px(96.))
                .gap_2()
                .child(div().min_w_0().child(title))
                .child(key),
        )
        // Always as wide, so the columns stay straight.
        .child(
            h_flex()
                .flex_shrink_0()
                .w(lead_width * around.scale)
                .children(lead),
        )
        // These only go somewhere.
        .when(around.size != GadgetSize::Wallboard, |row| {
            row.child(div().flex_shrink_0().child(all))
                .child(h_flex().flex_shrink_0().w(px(56.)).children(versions))
        })
        .into_any_element()
}

pub struct Labels;

impl GadgetView for Labels {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(100.)
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Slices { slices, .. } = filled else {
            return div().into_any_element();
        };
        if slices.is_empty() {
            return nothing("Nothing has a label yet", cx);
        }
        let most = slices.iter().map(|it| it.count()).max().unwrap_or(1).max(1);
        // By name, because the size says already which one is used most.
        let mut all: Vec<_> = slices
            .iter()
            .filter_map(|slice| Some((slice.value.as_ref()?.name.clone(), slice)))
            .collect();
        all.sort_by_cached_key(|(name, _)| name.to_lowercase());
        let all = all.into_iter().enumerate().map(|(at, (label, slice))| {
            let jql = around.jql.as_deref().unwrap_or_default();
            let jql = both(jql, &slice.jql).unwrap_or_else(|| slice.jql.clone());
            let count = slice.count();
            // In three steps, so a few that are used about as much look the same.
            let share = count as f32 / most as f32;
            let said = match count {
                1 => format!("{label}: 1 work item"),
                count => format!("{label}: {} work items", thousands(count as u64)),
            };
            let button = to_all_work(format!("label-{at}"), label, jql, None, around);
            button.with(|button| {
                let button = button.accessibility_label(said.clone()).tooltip(said);
                match share {
                    0.66.. => button.text_lg(),
                    0.33.. => button.text_base(),
                    _ => button.text_sm(),
                }
            })
        });
        if around.size == GadgetSize::Wallboard {
            let all = all.map(IntoElement::into_any_element).collect();
            return Fits::words(all, px(12.) * around.scale).into_any_element();
        }
        h_flex()
            .id("labels")
            .role(Role::List)
            .flex_wrap()
            .items_baseline()
            .gap_x_3()
            .gap_y(px(4.))
            .children(all)
            .into_any_element()
    }
}
