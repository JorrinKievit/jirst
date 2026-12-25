//! The list of filters next to the table: Jira's own, the starred ones and the last used ones.

use gpui_kit::{
    AnyElement, Context, IntoElement, Role, SharedString,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{jql::parse, model::Reference, query::SYSTEM_FILTERS, store::Viewed};

use super::{AllWork, Base, Search};
use crate::{
    theme::ActiveRoles,
    ui::{LONG_NAME, chosen, section},
};

/// How many filters "Recent" has.
const RECENT: usize = 5;

impl AllWork {
    /// Reads the filters again.
    pub(super) fn read_filters(&mut self) {
        let store = self.copy.store.borrow();
        let Some(store) = store.as_ref() else { return };
        // Unreadable ones are only missing here.
        let filters = store.references(jirst_core::model::RefKind::Filter);
        self.filters = filters.unwrap_or_default();
        let viewed = store.viewed().unwrap_or_default().into_iter();
        let recent = viewed.filter_map(|(it, _)| match it {
            Viewed::Filter(id) => Some(id),
            _ => None,
        });
        let recent: Vec<String> = recent.take(RECENT).collect();
        // Those that are listed stay in their place, under the pointer.
        self.recent.retain(|id| recent.contains(id));
        let new = recent.into_iter().filter(|id| !self.recent.contains(id));
        let new: Vec<String> = new.collect();
        self.recent.splice(..0, new);
    }

    /// Whether the open search is this one, in whatever order. Someone can have changed it since.
    fn is_open(&self, search: &Search) -> bool {
        let clause = |jql: &str| parse(jql).ok().map(|query| query.clause);
        self.search.base == search.base && clause(&self.search.jql) == clause(&search.jql)
    }

    fn entry(
        &self,
        id: String,
        name: &str,
        search: Search,
        is_on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = SharedString::from(name.to_string());
        let button = Button::new(SharedString::from(id))
            .ghost()
            .small()
            .w_full()
            .justify_start()
            .aria_selected(is_on)
            .accessibility_label(name.clone())
            .child(div().w_full().min_w_0().truncate().child(name.clone()))
            .when(name.len() >= LONG_NAME, |it| it.tooltip(name))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.search(search.clone(), window, cx);
            }));
        chosen(button, is_on, cx).into_any_element()
    }

    pub(super) fn side(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let system = SYSTEM_FILTERS.map(|(name, jql)| {
            let search = Search {
                jql: jql.into(),
                base: Some(Base::System(name.into())),
            };
            let is_on = self.is_open(&search);
            self.entry(format!("filter-{name}"), name, search, is_on, cx)
        });
        let theirs = |section: &str, filter: &Reference, cx: &mut Context<Self>| {
            let search = Search {
                jql: filter.json["jql"].as_str().unwrap_or_default().into(),
                base: Some(Base::Filter(filter.id.clone())),
            };
            let is_on = self.is_open(&search);
            let id = format!("{section}-filter-{}", filter.id);
            self.entry(id, &filter.name, search, is_on, cx)
        };
        let is_starred = |it: &&Reference| it.json["favourite"] == true;
        let starred = self.filters.iter().filter(is_starred);
        let starred: Vec<_> = starred.map(|it| theirs("starred", it, cx)).collect();
        let recent = self.recent.iter();
        let recent = recent.filter_map(|id| self.filters.iter().find(|it| it.id == *id));
        let recent: Vec<_> = recent.map(|it| theirs("recent", it, cx)).collect();
        let part = |name: &'static str, rows: Vec<AnyElement>, cx: &mut Context<Self>| {
            (!rows.is_empty()).then(|| {
                let title = h_flex().h_8().items_end().pb_1().px_2();
                v_flex()
                    .child(title.child(section(name, cx)))
                    .children(rows)
            })
        };
        let starred = part("Starred filters", starred, cx);
        let recent = part("Recent filters", recent, cx);
        let list = v_flex()
            .size_full()
            .px_2()
            .py_2()
            .children(system)
            .children(starred)
            .children(recent);
        div()
            .id("filters")
            .role(Role::Navigation)
            .aria_label("Filters")
            .test_support()
            .flex_shrink_0()
            .w(px(200.))
            .h_full()
            .border_r_1()
            .border_color(cx.roles().line)
            .child(list.overflow_y_scrollbar())
    }
}
