//! Which work a program board shows.

use std::collections::BTreeMap;

use gpui_kit::{
    AnyElement, App, Context, Focusable, IntoElement, SharedString, Subscription, Window,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        list::{List, ListEvent},
        popover::Popover,
    },
    prelude::*,
    px,
};
use jirst_core::{facts::Index, timeline::Dependency};
use serde_json::Value;

use super::{PlanScreen, ProgramView};
use crate::{
    board::card::{shown_key, summary},
    fields::choice::Pick,
    plan::sources::{self, Choices},
    ui::chosen,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Space,
    Parent,
    Type,
}

pub type Choosing = (Filter, Choices, Subscription);

impl Filter {
    pub const ALL: [Filter; 3] = [Filter::Space, Filter::Parent, Filter::Type];

    fn name(self) -> &'static str {
        match self {
            Filter::Space => "Space",
            Filter::Parent => "Parent",
            Filter::Type => "Work type",
        }
    }

    fn field(self) -> &'static str {
        match self {
            Filter::Space => "project",
            Filter::Parent => "parent",
            Filter::Type => "issuetype",
        }
    }

    fn of(self, view: &ProgramView) -> &Vec<String> {
        match self {
            Filter::Space => &view.spaces,
            Filter::Parent => &view.parents,
            Filter::Type => &view.types,
        }
    }

    fn set(self, view: &mut ProgramView, ids: Vec<String>) {
        *match self {
            Filter::Space => &mut view.spaces,
            Filter::Parent => &mut view.parents,
            Filter::Type => &mut view.types,
        } = ids;
    }
}

impl ProgramView {
    pub fn passes(&self, item: u64, index: &Index, links: Option<&Vec<Dependency>>) -> bool {
        let Some(facts) = index.item(item) else {
            return false;
        };
        let has = |filter: Filter| {
            let ids = filter.of(self);
            // A parent shows with its child items.
            let is_it = filter == Filter::Parent && ids.contains(&item.to_string());
            ids.is_empty() || is_it || ids.iter().any(|id| facts.has(filter.field(), id))
        };
        let is_late = || links.is_some_and(|it| it.iter().any(|link| link.late));
        Filter::ALL.into_iter().all(has) && (!self.late || is_late())
    }

    pub(super) fn is_filtered(&self) -> bool {
        self.late || Filter::ALL.iter().any(|it| !it.of(self).is_empty())
    }
}

impl PlanScreen {
    /// What the work of the plan has, by name.
    pub(super) fn choices_of(&self, filter: Filter) -> Vec<Pick> {
        let Some(opened) = &self.opened else {
            return Vec::new();
        };
        let mut found: BTreeMap<(String, String), Pick> = BTreeMap::new();
        for item in opened.items.iter().filter_map(|id| opened.index.item(*id)) {
            let Some(value) = item.first(filter.field()) else {
                continue;
            };
            let id = value.id.to_string();
            let name = match filter {
                Filter::Parent => {
                    let parent = id.parse().ok().and_then(|id| opened.index.item(id));
                    parent.map_or(shown_key(&value.name).to_string(), |it| {
                        format!("{} {}", shown_key(&it.key), summary(it))
                    })
                }
                _ => value.name.to_string(),
            };
            let key = (name.to_lowercase(), id.clone());
            found
                .entry(key)
                .or_insert_with(|| Pick::new(id, name, Value::Null));
        }
        found.into_values().collect()
    }

    fn open_filter(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        let now = filter.of(&self.view.program).clone();
        let list = sources::several(self.choices_of(filter), &now, window, cx);
        let choosing = cx.subscribe(&list, move |this, list, event, cx| {
            if matches!(event, ListEvent::Confirm(_)) {
                let ids = sources::ids(&list, cx);
                this.change_program(|view| filter.set(view, ids), cx);
            }
        });
        list.focus_handle(cx).focus(window, cx);
        self.program.choosing = Some((filter, list, choosing));
        cx.notify();
    }

    fn filter_button(&self, filter: Filter, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = filter.of(&self.view.program).len();
        let shown = self.program.shown.as_ref();
        if count == 0 && !shown.is_some_and(|it| it.offers.contains(&filter)) {
            return None;
        }
        let name = filter.name();
        let label = match count {
            0 => name.to_string(),
            count => format!("{name}: {count}"),
        };
        let button = Button::new(SharedString::from(format!("by-{name}")))
            .ghost()
            .small()
            .dropdown_caret(true)
            .label(label);
        let open = self.program.choosing.as_ref();
        let open = open.filter(|it| it.0 == filter).map(|it| it.1.clone());
        let popover = Popover::new(SharedString::from(format!("choose-{name}")))
            .p_0()
            .open(open.is_some())
            .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
                match is_open {
                    true => this.open_filter(filter, window, cx),
                    false => this.program.choosing = None,
                }
                cx.notify();
            }))
            .trigger(chosen(button, count > 0, cx));
        Some(match open {
            None => popover.into_any_element(),
            Some(list) => popover
                .track_focus(&list.focus_handle(cx))
                .content(move |_, _, _| {
                    let list = List::new(&list).search_placeholder("Search");
                    list.w(px(300.)).max_h(px(320.)).p_1()
                })
                .into_any_element(),
        })
    }

    pub(super) fn filter_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = &self.view.program;
        let mut all: Vec<AnyElement> = Filter::ALL
            .into_iter()
            .filter_map(|it| self.filter_button(it, cx))
            .collect();
        let shown = self.program.shown.as_ref();
        let has_late = shown.is_some_and(|it| it.links.values().flatten().any(|it| it.late));
        if has_late || view.late {
            let late = Button::new("late-dependencies")
                .ghost()
                .small()
                .label("Late dependencies")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.change_program(|view| view.late = !view.late, cx);
                }));
            all.push(chosen(late, view.late, cx).into_any_element());
        }
        all
    }

    pub(super) fn clear_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let clear = self.view.program.is_filtered().then(|| {
            Button::new("clear-program-filters")
                .ghost()
                .small()
                .label("Clear filters")
        });
        clear.map(|it| it.on_click(cx.listener(|this, _, _, cx| this.clear_program_filters(cx))))
    }

    pub(super) fn clear_program_filters(&mut self, cx: &mut Context<Self>) {
        let act = |view: &mut ProgramView| {
            view.late = false;
            Filter::ALL.iter().for_each(|it| it.set(view, Vec::new()));
        };
        self.change_program(act, cx);
    }

    /// Whether the filters hide everything.
    pub(super) fn hides_all(&self, _: &App) -> bool {
        let shown = self.program.shown.as_ref();
        shown.is_some_and(|it| {
            let cells = it.placed.lanes.iter().flat_map(|it| &it.1);
            let is_empty = it.placed.unplanned.is_empty() && cells.flatten().next().is_none();
            let all = it.all.lanes.iter().flat_map(|it| &it.1).flatten();
            let has_work = all.chain(&it.all.unplanned).next().is_some();
            has_work && is_empty && self.view.program.is_filtered()
        })
    }
}
