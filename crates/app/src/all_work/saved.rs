//! The filter that is open: its name, what someone changed in it, and saving that.

use gpui_kit::{
    AnyElement, App, Context, Focusable, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::DropdownMenu,
    },
    div,
    prelude::*,
};
use jirst_core::{jql::parse, model::Reference};

use super::{AllWork, Search};
use crate::{
    filters::{can_change, filter_menu, star},
    shell::Shell,
    theme::ActiveRoles,
    ui::{Hint, name},
};

/// Whether two queries say the same. Spaces and capitals of words such as `AND` don't matter.
fn is_same(a: &str, b: &str) -> bool {
    match (parse(a), parse(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.trim() == b.trim(),
    }
}

fn jql_of(filter: &Reference) -> &str {
    filter.json["jql"].as_str().unwrap_or_default()
}

impl AllWork {
    /// The id of the filter that is open.
    pub fn open_filter(&self) -> Option<&str> {
        self.search.filter()
    }

    /// The filters are different now.
    pub fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.read_filters();
        cx.notify();
    }

    /// Takes in another query of the open filter, when nothing on screen has to change for it.
    pub(super) fn follow_filter(&mut self) {
        let now = self.filter().map(|it| jql_of(it).to_string());
        if let Some(now) = now
            && (self.filter_jql.is_none() || is_same(&now, &self.search.jql))
        {
            self.filter_jql = Some(now);
        }
    }

    /// The open filter has this query now, in Jira too.
    pub fn saved(
        &mut self,
        id: &str,
        jql: String,
        is_theirs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Its button goes.
        if self.save_focus.is_focused(window) {
            self.table.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        if self.open_filter() != Some(id) {
            return;
        }
        // Someone can have changed it again since.
        let is_new = !is_same(&jql, &self.search.jql);
        // Or someone opened it again, with the query from before.
        let is_old = is_new && !self.is_edited();
        // What someone typed since is theirs to keep, also when they chose the query of another.
        let sent = self.sent.take();
        let now = match self.shows_basic() {
            true => self.search.jql.clone(),
            false => self.editor.read(cx).text(),
        };
        let is_typed = is_new && sent.is_some_and(|sent| !is_same(&sent, &now));
        if is_typed || !is_theirs && !is_old {
            self.filter_jql = Some(jql);
            return self.save(cx);
        }
        let base = self.search.base.clone();
        self.search(Search { jql, base }, window, cx);
    }

    /// As if someone typed another query and ran it.
    #[cfg(test)]
    pub fn change_query(&mut self, jql: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.jql = jql.into();
        self.rewritten(window, cx);
    }

    #[cfg(test)]
    pub fn filter_is_starred(&self, id: &str) -> bool {
        let mut filters = self.filters.iter();
        filters.any(|it| it.id == id && it.json["favourite"] == true)
    }

    fn is_edited(&self) -> bool {
        let was = self.filter_jql.as_ref();
        was.is_some_and(|was| !is_same(was, &self.search.jql))
    }

    /// Whether someone else gave the open filter another query.
    fn is_overtaken(&self) -> bool {
        let now = self.filter().map(jql_of);
        let was = self.filter_jql.as_deref();
        now.zip(was).is_some_and(|(now, was)| !is_same(now, was))
    }

    /// Goes back to what the filter has in Jira.
    fn open_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = self.filter() {
            let search = Search {
                jql: jql_of(filter).into(),
                base: self.search.base.clone(),
            };
            self.search(search, window, cx);
        }
    }

    /// Why the search can't be saved.
    fn why_not_saved(&self, cx: &App) -> Option<&'static str> {
        if self.is_offline(cx) {
            return Some("Saving a filter needs a connection");
        }
        let typed = self.editor.read(cx).text();
        let is_wrong = !self.shows_basic() && parse(&typed).is_err();
        is_wrong.then_some("There is a mistake in this query")
    }

    fn with_shell(
        &mut self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        // It draws this screen, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    /// Also what someone typed and didn't run yet.
    fn take_all(&mut self, cx: &mut Context<Self>) -> String {
        if !self.shows_basic() {
            self.take_typed(cx);
        }
        self.search.jql.clone()
    }

    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let jql = self.take_all(cx);
        let name = self.filter().map(|it| format!("Copy of {}", it.name));
        let create = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let name = name.unwrap_or_default();
            shell.create_filter("Save filter", (&name, "", jql), true, window, cx);
        };
        self.with_shell(create, window, cx);
    }

    fn save_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let jql = self.take_all(cx);
        let Some((filter, was)) = self.filter().cloned().zip(self.filter_jql.clone()) else {
            return;
        };
        self.sent = Some(jql.clone());
        let this = cx.weak_entity();
        let save = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let saving = shell.save_query(&filter, was, jql, window, cx);
            let _ = this.update(cx, |this, cx| {
                cx.observe(&saving, |_, _, cx| cx.notify()).detach();
                this.saving = Some(saving);
            });
        };
        self.with_shell(save, window, cx);
    }

    /// For a search that isn't a filter yet.
    pub(super) fn save_new(&self, cx: &mut Context<Self>) -> Option<Button> {
        if self.filter().is_some() {
            return None;
        }
        let why_not = self.why_not_saved(cx);
        let save = Button::new("save-filter")
            .ghost()
            .small()
            .icon(IconName::Funnel)
            .accessibility_label("Save filter")
            .map(|button| match self.is_tight() {
                true => button.tooltip("Save filter"),
                false => button.label("Save filter"),
            })
            .disabled(why_not.is_some())
            .when_some(why_not, |button, why| button.tooltip(why));
        Some(save.on_click(cx.listener(|this, _, window, cx| this.save_as(window, cx))))
    }

    /// The line with the name of the open filter.
    pub(super) fn filter_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let filter = self.filter()?;
        let roles = cx.roles();
        let id = filter.id.clone();
        let star = star("open-star", filter, self.is_offline(cx), cx).on_click(cx.listener(
            move |this, _, window, cx| {
                let id = id.clone();
                this.with_shell(move |shell, _, cx| shell.star_filter(&id, cx), window, cx);
            },
        ));
        let title = SharedString::from(filter.name.clone());
        let title = div()
            .id("filter-name")
            .role(Role::Heading)
            .aria_label(title.clone())
            .test_support()
            .min_w_0()
            .font_weight(FontWeight::SEMIBOLD)
            .child(name("filter", title));
        let said = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .role(Role::Status)
                .aria_label(text)
                .test_support()
                .flex_shrink_0()
                .text_color(roles.text_muted)
                .child(text)
        };
        let overtaken = self.is_overtaken().then(|| {
            let warning = Icon::new(IconName::TriangleAlert).size_3();
            let show = Button::new("show-changed")
                .link()
                .small()
                .label(match self.is_edited() {
                    true => "Discard my changes and show it",
                    false => "Show it",
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_again(window, cx)));
            h_flex()
                .flex_shrink_0()
                .gap_1p5()
                .child(warning.text_color(roles.warning))
                .child(said("filter-changed", "This filter changed"))
                .child(show)
        });
        let why_not = self.why_not_saved(cx);
        let edited = self.is_edited().then(|| {
            let button = |id: &'static str, label: &'static str| {
                let button = Button::new(id).small().label(label);
                button
                    .disabled(why_not.is_some())
                    .when_some(why_not, |button, why| button.tooltip(why))
            };
            let is_saving = self.saving.as_ref().is_some_and(|it| it.read(cx).is_busy());
            let save = can_change(filter).then(|| {
                button("save-changes", "Save")
                    .track_focus(&self.save_focus)
                    .loading(is_saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save_changes(window, cx)))
            });
            let save_as = button("save-as", "Save as")
                .on_click(cx.listener(|this, _, window, cx| this.save_as(window, cx)));
            // Next to a newer query, that button does the same.
            let discard = (!self.is_overtaken()).then(|| {
                Button::new("discard-changes")
                    .ghost()
                    .small()
                    .label("Discard changes")
                    .on_click(cx.listener(|this, _, window, cx| this.open_again(window, cx)))
            });
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .child(said("filter-edited", "Edited").pr_1())
                .children(save)
                .child(save_as)
                .children(discard)
        });
        let menu = {
            let (shell, filter) = (self.shell.clone(), filter.clone());
            Button::new("filter-actions")
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .accessibility_label(format!("More actions for {}", filter.name))
                .hint("More actions")
                .dropdown_menu(move |menu, _, cx| filter_menu(menu, &shell, &filter, cx))
        };
        let line = h_flex()
            .flex_shrink_0()
            .h_8()
            .px_4()
            .gap_2()
            .text_sm()
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .child(star)
                    .child(title.truncate()),
            )
            .child(menu)
            .children(overtaken)
            .children(edited);
        Some(line.into_any_element())
    }
}
