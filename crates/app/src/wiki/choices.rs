//! A list to search and choose one from, in a dialog of the editor.

use std::rc::Rc;

use gpui_kit::{
    App, Context, IntoElement, SharedString, Task, Window,
    assets::IconName,
    component::{
        ActiveTheme, Icon, IndexPath, Sizable, h_flex,
        list::{ListDelegate, ListItem, ListState},
        v_flex,
    },
    div,
    prelude::*,
};

use crate::{
    theme::ActiveRoles,
    ui::{enter_bar, name},
};

#[derive(Clone)]
pub(super) struct Row<T> {
    pub icon: IconName,
    pub title: SharedString,
    /// What it is, and where.
    pub about: SharedString,
    pub what: T,
}

/// Finds the rows for what someone typed.
pub(super) type Look<T> = Box<dyn Fn(&str, &App) -> Vec<Row<T>>>;
/// Says why there are none.
pub(super) type Empty = Box<dyn Fn(&App) -> SharedString>;

type Choose<T> = Rc<dyn Fn(Row<T>, &mut Window, &mut App)>;

pub(super) struct Choices<T> {
    look: Look<T>,
    empty: Empty,
    choose: Choose<T>,
    query: String,
    rows: Vec<Row<T>>,
    selected: Option<IndexPath>,
}

impl<T: Clone + PartialEq + 'static> Choices<T> {
    pub fn new(
        look: Look<T>,
        empty: Empty,
        choose: impl Fn(Row<T>, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Choices<T> {
        let rows = look("", cx);
        Choices {
            look,
            empty,
            choose: Rc::new(choose),
            query: String::new(),
            rows,
            selected: None,
        }
    }

    pub fn chosen(&self) -> Option<&Row<T>> {
        self.rows.get(self.selected?.row)
    }

    /// Something else can be found by now. The same row stays chosen.
    pub fn look_again(
        list: &mut ListState<Self>,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let this = list.delegate_mut();
        let was = this.chosen().map(|it| it.what.clone());
        this.rows = (this.look)(&this.query, cx);
        let same = this
            .rows
            .iter()
            .position(|it| Some(&it.what) == was.as_ref());
        let first = (!this.query.is_empty() && !this.rows.is_empty()).then_some(0);
        let now = same.or(first).map(|row| IndexPath::default().row(row));
        list.set_selected_index(now, window, cx);
        cx.notify();
    }
}

impl<T: Clone + PartialEq + 'static> ListDelegate for Choices<T> {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.trim().to_string();
        self.rows = (self.look)(&self.query, cx);
        // So Enter takes the best one.
        cx.defer_in(window, |list, window, cx| {
            let first = (!list.delegate().rows.is_empty()).then(IndexPath::default);
            list.set_selected_index(first, window, cx);
        });
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let it = self.rows.get(at.row)?;
        let muted = cx.roles().text_muted;
        let about = div().text_xs().text_color(muted);
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .child(name("choice", it.title.clone()))
            .child(about.child(name("choice-about", it.about.clone())));
        let line = h_flex()
            .w_full()
            .relative()
            .min_w_0()
            .gap_2()
            .text_sm()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .child(Icon::new(it.icon).small().text_color(muted))
            .child(words);
        let item = ListItem::new(at).py_1().px_2().rounded(cx.theme().radius);
        Some(item.child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, _: &App) -> Option<SharedString> {
        let it = self.rows.get(at.row)?;
        Some(format!("{}, {}", it.title, it.about).into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let line = div().py_3().px_2().text_sm();
        let why = (self.empty)(cx);
        line.text_color(cx.roles().text_muted).child(why)
    }

    fn set_selected_index(
        &mut self,
        at: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = at;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(row) = self.chosen().cloned() else {
            return;
        };
        let choose = self.choose.clone();
        window.defer(cx, move |window, cx| choose(row, window, cx));
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        window.defer(cx, |window, cx| {
            use gpui_kit::component::WindowExt;
            window.close_dialog(cx);
        });
    }
}
