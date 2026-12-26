//! What is above and below the rows: searching, grouping, columns, saved views and the menu.

use chrono::Utc;
use gpui_kit::{
    AnyElement, Context, IntoElement, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::Input,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    jql::write,
    query::Control,
    rows::{Column, Row, RowsView, closing, rows},
};

use super::{Choosing, List};
use crate::{
    filter_bar::{Adding, Offers, add_button},
    jql_editor,
    screens::Screen,
    shell::{Shell, ago, thousands},
    theme::ActiveRoles,
    ui::{Hint, Note, chosen, name, problem, search_icon},
};

impl List {
    pub(super) fn search_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.only.is_some() {
            return None;
        }
        // As high as the first line of the input, which grows.
        let beside = || h_flex().flex_shrink_0().h_8();
        let clear = self.is_filtered().then(|| {
            let clear = Button::new("clear-all")
                .link()
                .small()
                .label("Clear filters");
            clear.on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
        });
        let line = h_flex().items_start().gap_2().text_sm();
        let (line, wrong) = match &self.editor {
            Some((editor, _)) => {
                let wrong = editor.read(cx).wrong().map(String::from);
                let line = line
                    .child(div().flex_1().min_w_0().child(editor.clone()))
                    .child(beside().child(jql_editor::help("jql-help")));
                (line, wrong)
            }
            None => {
                let words = Input::new(&self.words)
                    .cleanable(true)
                    .prefix(search_icon(cx))
                    .aria_label(match self.time {
                        Some(_) => "Search this timeline",
                        None => "Search this list",
                    });
                let words = div().flex_shrink_0().w(px(200.)).child(words);
                let bar = div().flex_1().min_w_0().child(self.bar.clone());
                let of_board = self.board_filters(cx).map(|it| beside().child(it));
                (line.child(words).child(bar).children(of_board), None)
            }
        };
        let line = v_flex()
            .flex_shrink_0()
            .px_4()
            .pt_2()
            .gap_1()
            .child(line.children(clear.map(|it| beside().child(it))))
            .children(wrong.map(|text| problem(text, cx)));
        Some(line.into_any_element())
    }

    /// How many there are, and how to show them.
    pub(super) fn count_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let text = match self.total {
            _ if self.asking.is_some() => "Jira is answering this".into(),
            _ if self.trouble.is_some() || self.version == 0 => String::new(),
            1 => "1 work item".into(),
            count => format!("{} work items", thousands(count as u64)),
        };
        let only = self.only.as_ref().map(|(title, _)| {
            let clear = Button::new("clear-only").link().small().label("Clear");
            h_flex()
                .min_w_0()
                .gap_2()
                .child(name("only", title.clone()))
                .child(clear.on_click(cx.listener(|this, _, window, cx| {
                    let all = Screen::SpaceList {
                        space: this.space.clone(),
                        board: this.board.clone(),
                        only: None,
                    };
                    let shell = this.shell.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.go(all, window, cx));
                    });
                })))
        });
        let refresh = self.news.map(|(new, gone)| {
            let parts = [(new, "new"), (gone, "gone")].into_iter();
            let parts = parts.filter(|(count, _)| *count > 0);
            let parts = parts.map(|(count, what)| format!("{} {what}", thousands(count as u64)));
            let parts: Vec<String> = parts.collect();
            let label = match parts.is_empty() {
                true => "Refresh".into(),
                false => format!("Refresh ({})", parts.join(", ")),
            };
            Button::new("refresh")
                .small()
                .icon(IconName::RefreshCw)
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
        });
        h_flex()
            .flex_shrink_0()
            // In a narrow window, what doesn't fit goes to a second line.
            .flex_wrap()
            .px_4()
            .py_2()
            .gap_x_2()
            .gap_y_1()
            .text_sm()
            .children(only)
            .child(
                div()
                    .id("count")
                    .flex_shrink_0()
                    .aria_label(text.clone())
                    .text_color(cx.roles().text_muted)
                    .child(text)
                    .test_support(),
            )
            .children(refresh)
            .child(
                h_flex()
                    .ml_auto()
                    .gap_2()
                    .children(self.time_settings(cx))
                    .child(self.group_button(cx))
                    .child(self.column_button(cx))
                    .child(self.views.clone())
                    .children(self.export_button(cx))
                    .children(
                        self.time
                            .as_ref()
                            .and_then(|_| Shell::full_screen_button(&self.shell, cx)),
                    )
                    .child(self.menu_button(cx)),
            )
    }

    fn group_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let group = self.view.rows.group.as_deref();
        let label = match group {
            Some(field) => format!("Group: {}", self.name_of(field, cx)),
            None => "Group".into(),
        };
        let button = Button::new("group")
            .ghost()
            .small()
            .max_w(px(220.))
            .icon(IconName::ListTree)
            .dropdown_caret(true)
            .accessibility_label(label.clone())
            .child(name("group-name", label));
        let button = chosen(button, group.is_some(), cx);
        let open = self.open_list(Choosing::Group);
        let act = |this: &mut Self, is_open: bool, window: &mut Window, cx: &mut Context<Self>| {
            this.choose(Choosing::Group, is_open, window, cx);
        };
        let button = add_button(button, open, act, cx);
        let clear = group.map(|_| {
            Button::new("no-group")
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip("Stop grouping")
                .accessibility_label("Stop grouping")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.view.rows.group = None;
                    this.changed(cx);
                }))
        });
        h_flex().id("group-by").child(button).children(clear)
    }

    fn column_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = Button::new("add-column")
            .ghost()
            .small()
            .icon(IconName::Columns2)
            .label("Add column");
        let open = self.open_list(Choosing::Column);
        let act = |this: &mut Self, is_open: bool, window: &mut Window, cx: &mut Context<Self>| {
            this.choose(Choosing::Column, is_open, window, cx);
        };
        div().id("columns").child(add_button(button, open, act, cx))
    }

    fn open_list(&self, what: Choosing) -> Option<&Adding> {
        let open = self.choosing.as_ref()?;
        (open.0 == what).then_some(&open.1)
    }

    fn choose(
        &mut self,
        what: Choosing,
        is_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if !is_open {
            // Another one can be open already.
            self.choosing.take_if(|open| open.0 == what);
            return;
        }
        let offers = self.offers.clone();
        let adding = match what {
            Choosing::Group => {
                // Nearly every text is different, and everything is in one space.
                let all = offers.fields(cx).into_iter();
                let texts = all.filter(|it| {
                    matches!(it.control, Control::Text | Control::LongText) || it.id == "project"
                });
                let without: Vec<String> = texts.map(|it| it.id).collect();
                Adding::new(&*offers, &without, Self::group_by, window, cx)
            }
            Choosing::Column => {
                let shown = self.view.columns.iter().map(|it| it.field.clone());
                // Those are in the first column.
                let first = ["summary", "issuetype"].map(String::from);
                let without: Vec<String> = shown.chain(first).collect();
                Adding::new(&*offers, &without, Self::add_column, window, cx)
            }
        };
        self.choosing = Some((what, adding));
    }

    fn group_by(&mut self, field: String, _: &mut Window, cx: &mut Context<Self>) {
        self.choosing = None;
        // The groups of another field are open.
        self.view.rows.group = Some(field);
        self.changed(cx);
    }

    fn add_column(&mut self, field: String, _: &mut Window, cx: &mut Context<Self>) {
        self.choosing = None;
        self.view.columns.push(Column { field, width: None });
        self.changed(cx);
    }

    fn open_all(&mut self, cx: &mut Context<Self>) {
        self.view.rows.closed.clear();
        self.changed(cx);
    }

    fn close_all(&mut self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return;
        };
        let open = RowsView {
            closed: Vec::new(),
            ..self.view.rows.clone()
        };
        let all = rows(&self.scope(cx), None, &open, false, index, names);
        let mut group: Option<String> = None;
        let mut closed = Vec::new();
        for row in &all.rows {
            match row {
                Row::Group { id, .. } => {
                    closed.push(closing(row, None));
                    group = Some(id.clone());
                }
                Row::Item { children: 1.., .. } => closed.push(closing(row, group.as_deref())),
                _ => {}
            }
        }
        self.view.rows.closed = closed;
        self.changed(cx);
    }

    fn menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = self.view.rows.clone();
        let is_jql = self.view.jql.is_some();
        let has_filter = self.only.is_none();
        // There it is in "View settings".
        let is_timeline = self.time.is_some();
        let has_formats = self.format.is_open();
        let names = self.area.read(cx).names();
        let has_category = names.is_some_and(|it| it.category_field().is_some());
        let categories = (self.is_business && has_category).then(|| {
            let shell = self.shell.upgrade()?;
            let site = &shell.read(cx).session().credentials.site;
            Some(format!("{site}/jira/core/projects/{}/list", self.key))
        });
        let categories = categories.flatten();
        let this = cx.weak_entity();
        Button::new("list-menu")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label(match is_timeline {
                true => "More for this timeline",
                false => "More for this list",
            })
            .hint("More")
            .dropdown_menu(move |menu: PopupMenu, _, _| {
                let entry =
                    |label: &'static str, act: fn(&mut List, &mut Window, &mut Context<List>)| {
                        let this = this.clone();
                        PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| act(this, window, cx));
                        })
                    };
                let nested = entry("Children below their parent", |this, _, cx| {
                    this.view.rows.nested = !this.view.rows.nested;
                    this.changed(cx);
                });
                let hide = entry("Hide finished work items", |this, _, cx| {
                    this.view.rows.hide_done = !this.view.rows.hide_done;
                    this.changed(cx);
                });
                let jql = match is_jql {
                    true => entry("Filter with choices", |this, window, cx| {
                        this.set_jql(None, window, cx);
                    }),
                    false => entry("Filter with JQL", |this, window, cx| {
                        let jql = write(&this.view.filter.to_query());
                        this.set_jql(Some(jql), window, cx);
                    }),
                };
                let categories = categories.clone();
                let formats = entry("Format rules", |this, window, cx| {
                    this.toggle_formats(window, cx);
                });
                menu.when(!is_timeline, |menu| menu.item(nested.checked(view.nested)))
                    .item(hide.checked(view.hide_done))
                    .separator()
                    .item(entry("Open all", |this, _, cx| this.open_all(cx)))
                    .item(entry("Close all", |this, _, cx| this.close_all(cx)))
                    .when(!is_timeline, |menu| {
                        menu.separator().item(formats.checked(has_formats))
                    })
                    .when(has_filter, |menu| menu.separator().item(jql))
                    .when_some(categories, |menu, url| {
                        let open = PopupMenuItem::new("Edit categories in browser")
                            .icon(IconName::ExternalLink);
                        menu.separator()
                            .item(open.on_click(move |_, _, cx| cx.open_url(&url)))
                    })
            })
    }

    /// What someone has to know about the rows.
    pub(super) fn notes(&self, cx: &mut Context<Self>) -> Vec<Note> {
        let mut notes = Vec::new();
        let of_time = self.time_notes(cx);
        let mut add = |text: String, detail: String, button: Option<Button>| {
            notes.push(Note {
                text: text.into(),
                detail: detail.into(),
                is_problem: false,
                button,
            });
        };
        let small =
            |id: &'static str, label: &'static str| Button::new(id).link().xsmall().label(label);
        let area = self.area.read(cx);
        let (is_copying, is_offline) = (area.is_copying(), area.is_offline());
        if self.trouble.is_some() || self.version == 0 {
            return notes;
        }
        if self.done_hidden > 0 {
            let text = match self.done_hidden {
                1 => "1 finished work item hidden".into(),
                count => format!("{} finished work items hidden", thousands(count as u64)),
            };
            let show = small("show-done", "Show").on_click(cx.listener(|this, _, _, cx| {
                this.view.rows.hide_done = false;
                this.changed(cx);
            }));
            add(text, String::new(), Some(show));
        }
        if is_copying {
            let text = "Still copying. Some work items may be missing.";
            add(text.into(), String::new(), None);
        }
        if let Some(answer) = &self.answer {
            let again = (self.asking.is_none() && !is_offline).then(|| {
                small("ask-again", "Ask again").on_click(cx.listener(|this, _, _, cx| {
                    this.answer = None;
                    this.refresh(cx);
                }))
            });
            let text = format!("Jira answered this {}", ago(answer.at, Utc::now()));
            add(text, answer.part.clone(), again);
            if answer.failed {
                let text = "Jira stopped answering halfway, so some can be missing";
                add(text.into(), String::new(), None);
            }
        }
        notes.extend(of_time);
        notes
    }
}
