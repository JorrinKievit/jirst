//! The labels of a space or of all of them, and the content that has one or several.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    Role, ScrollHandle, ScrollStrategy, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::List,
        popover::Popover,
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    query::{Choice, FieldFilter, Test},
    search::fold,
    wiki::find::{self, Filters, SPACE, Search},
};
use serde_json::Value;

use super::{
    finder::{Finder, FinderEvent},
    links::with_shell,
    results::{Answered, Results},
    screens::WikiScreen,
};
use crate::{
    fields::choice::Pick,
    releases::row_after,
    reports::source::Choosing,
    screens::Screen,
    shell::{Shell, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{LONG_NAME, Note, chosen, if_long, name, notes_below, search_icon, section, stay_in_view},
};

const ROW: gpui_kit::Pixels = px(36.);
/// A cloud with more than this is no overview.
const MOST_IN_CLOUD: usize = 150;
const MOST_RELATED: usize = 12;
/// What the list of spaces calls all of them.
const EVERY: &str = "every";

pub struct Labels {
    shell: WeakEntity<Shell>,
    finder: Entity<Finder>,
    space: Option<u64>,
    /// The chosen ones. Without them, this is the list of all.
    labels: Vec<String>,
    /// With how much content has it, by name.
    all: Vec<(String, usize)>,
    /// The places in there that show.
    shown: Vec<usize>,
    related: Vec<(String, usize)>,
    by_size: bool,
    filter: Entity<InputState>,
    choosing: Option<Choosing>,
    cursor: usize,
    focus: FocusHandle,
    /// Someone went from the list to one of them, so the keyboard comes back to it.
    is_left: Cell<bool>,
    scope: FocusHandle,
    scroll: VirtualListScrollHandle,
    cloud_scroll: ScrollHandle,
    results: Entity<Results>,
    _following: [Subscription; 3],
}

impl Labels {
    /// `label` can be several, with a space between them: a label has none in it.
    pub fn new(
        space: Option<&str>,
        label: Option<&str>,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Labels> {
        let (weak, results) = (cx.weak_entity(), Results::new(shell, cx));
        let finder = shell.wiki.finder.clone();
        let space = space.and_then(|it| it.parse().ok());
        let labels = label.unwrap_or_default().split_whitespace();
        let labels = labels.map(String::from).collect();
        cx.new(|cx| {
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search labels"));
            let following = [
                cx.subscribe(&finder, |this: &mut Labels, _, _: &FinderEvent, cx| {
                    this.read(cx);
                }),
                cx.subscribe(&filter, |this, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.cursor = 0;
                        this.arrange(cx);
                    }
                }),
                cx.subscribe(&results, |_, _, _: &Answered, cx| cx.notify()),
            ];
            let mut page = Labels {
                shell: weak,
                finder,
                space,
                labels,
                all: Vec::new(),
                shown: Vec::new(),
                related: Vec::new(),
                by_size: false,
                filter,
                choosing: None,
                cursor: 0,
                focus: cx.focus_handle().tab_stop(true),
                is_left: Cell::new(false),
                scope: cx.focus_handle(),
                scroll: VirtualListScrollHandle::new(),
                cloud_scroll: ScrollHandle::new(),
                results,
                _following: following,
            };
            page.read(cx);
            page
        })
    }

    /// Where the keyboard was when someone opened a label or a result.
    pub fn come_back(&self, cx: &App) -> Option<FocusHandle> {
        if !self.labels.is_empty() {
            return self.results.read(cx).come_back();
        }
        let was_here = self.is_left.replace(false) && !self.shown.is_empty();
        was_here.then(|| self.focus.clone())
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(known) = self.finder.read(cx).known().cloned() else {
            (self.all, self.related) = (Vec::new(), Vec::new());
            return self.arrange(cx);
        };
        if self.labels.is_empty() {
            self.all = find::labels(&known, self.space);
            return self.arrange(cx);
        }
        self.related = find::related(&known, self.space, &self.labels);
        self.related.truncate(MOST_RELATED);
        let space = self.space.map(|id| known.space(id));
        if space == Some(None) {
            // It left the copy, and without it this would be about all spaces.
            return cx.notify();
        }
        let space = space.flatten();
        let mut fields = Filters::labels(&self.labels);
        fields.extend(space.map(|it| FieldFilter {
            field: SPACE.into(),
            test: Test::Any(vec![Some(Choice {
                name: it.name.clone(),
                ids: vec![it.key.clone()],
            })]),
        }));
        let filters = Filters {
            fields,
            archived: space.is_some_and(|it| it.archived),
            ..Filters::default()
        };
        self.results.update(cx, |results, cx| {
            results.look_for(Search::Filters(filters), cx)
        });
        cx.notify();
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let on = self.label_at(self.cursor).map(|it| it.0.clone());
        let typed = fold(self.filter.read(cx).value().trim());
        let all = self.all.iter().enumerate();
        let mut shown: Vec<usize> = all
            .filter(|(_, it)| fold(&it.0).contains(&typed))
            .map(|(at, _)| at)
            .collect();
        if self.by_size && shown.len() > MOST_IN_CLOUD {
            shown.sort_by_key(|at| std::cmp::Reverse(self.all[*at].1));
            shown.truncate(MOST_IN_CLOUD);
            shown.sort_unstable();
        }
        self.shown = shown;
        let same = (0..self.shown.len())
            .find(|at| self.label_at(*at).map(|it| &it.0) == on.as_ref())
            .filter(|_| on.is_some());
        let last = self.shown.len().saturating_sub(1);
        self.cursor = same.unwrap_or(self.cursor).min(last);
        cx.notify();
    }

    fn label_at(&self, row: usize) -> Option<&(String, usize)> {
        self.all.get(*self.shown.get(row)?)
    }

    fn go(
        &self,
        space: Option<u64>,
        labels: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = WikiScreen::Labels {
            space: space.map(|it| it.to_string()),
            label: (!labels.is_empty()).then(|| labels.join(" ")),
        };
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.go(Screen::Wiki(screen), window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn set_by_size(&mut self, on: bool, cx: &mut Context<Self>) {
        self.by_size = on;
        self.arrange(cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut event = event.clone();
        if self.by_size {
            // They stand beside each other.
            let key = &mut event.keystroke.key;
            match &**key {
                "left" => *key = "up".into(),
                "right" => *key = "down".into(),
                _ => {}
            }
        }
        if let Some(to) = row_after(self.cursor, self.shown.len(), &event) {
            self.cursor = to;
            cx.stop_propagation();
            match self.by_size {
                true => self.cloud_scroll.scroll_to_item(to),
                false => self.scroll.scroll_to_item(to, ScrollStrategy::Nearest),
            }
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    // How it looks.

    fn space_name(&self, cx: &Context<Self>) -> SharedString {
        let known = self.finder.read(cx).known();
        match self.space {
            None => "All spaces".into(),
            Some(id) => {
                let space = known.and_then(|it| it.space(id));
                space.map_or("One space".into(), |it| it.name.clone().into())
            }
        }
    }

    fn choose_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let known = self.finder.read(cx).known().cloned();
        let spaces = known.iter().flat_map(|it| &it.spaces);
        let mut spaces: Vec<Pick> = spaces
            .map(|it| Pick::new(it.id.to_string(), it.name.clone(), Value::Null))
            .collect();
        spaces.sort_by_cached_key(|it| it.name.to_lowercase());
        spaces.insert(0, Pick::new(EVERY, "All spaces", Value::Null));
        let now = self.space.map_or(EVERY.into(), |it| it.to_string());
        let done = |this: &mut Labels,
                    pick: Option<Pick>,
                    window: &mut Window,
                    cx: &mut Context<Labels>| {
            this.choosing = None;
            this.scope.focus(window, cx);
            if let Some(pick) = pick {
                let space = pick.id.parse().ok();
                if space != this.space {
                    this.go(space, &this.labels, window, cx);
                }
            }
            cx.notify();
        };
        self.choosing = Some(Choosing::new(spaces, &[], &now, done, window, cx));
        cx.notify();
    }

    fn scope(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = self.space_name(cx);
        let button = Button::new("labels-of")
            .track_focus(&self.scope)
            .max_w(px(260.))
            .accessibility_label(format!("Labels of: {label}"))
            .dropdown_caret(true)
            .child(div().min_w_0().child(name("scope", label)));
        let popover = Popover::new("labels-of-list")
            .p_0()
            .open(self.choosing.is_some())
            .on_open_change(cx.listener(|this, open: &bool, window, cx| {
                if *open {
                    this.choose_scope(window, cx);
                } else {
                    this.choosing = None;
                    cx.notify();
                }
            }))
            .trigger(button);
        let Some(list) = self.choosing.as_ref().map(|it| it.list.clone()) else {
            return popover.into_any_element();
        };
        let popover = popover.track_focus(&list.focus_handle(cx));
        let popover = popover.content(move |_, _, _| {
            let list = List::new(&list).search_placeholder("Search spaces");
            list.w(px(320.)).max_h(px(420.)).p_1()
        });
        popover.into_any_element()
    }

    /// Above the list of all labels.
    fn tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let mode = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let is_on = on == self.by_size;
            let button = Button::new(id).ghost().small().label(label);
            chosen(button.aria_selected(is_on), is_on, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.set_by_size(on, cx)))
        };
        let filter = Input::new(&self.filter)
            .cleanable(true)
            .prefix(search_icon(cx))
            .aria_label("Search labels");
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pt_1()
            .pb_3()
            .gap_2()
            .child(self.scope(cx))
            .child(div().w(px(200.)).child(filter))
            .child(
                h_flex()
                    .id("labels-as")
                    .role(Role::Group)
                    .aria_label("How to show them")
                    .gap_0p5()
                    .child(mode("labels-by-name", "List", false, cx))
                    .child(mode("labels-by-size", "By size", true, cx)),
            )
            .into_any_element()
    }

    /// Above the content with the chosen labels.
    fn chosen_labels(&self, cx: &mut Context<Self>) -> AnyElement {
        let chips = self.labels.iter().enumerate().map(|(at, label)| {
            let without: Vec<String> = self
                .labels
                .iter()
                .filter(|it| *it != label)
                .cloned()
                .collect();
            Button::new(("chosen-label", at))
                .small()
                .max_w(px(260.))
                .icon(IconName::Tag)
                .accessibility_label(format!("Take away label {label}"))
                .tooltip(format!("Take away {label}"))
                .child(div().min_w_0().truncate().child(label.clone()))
                .child(Icon::new(IconName::X).xsmall())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go(this.space, &without, window, cx);
                }))
        });
        let chips: Vec<_> = chips.collect();
        let related = self.related.iter().enumerate().map(|(at, (label, _))| {
            let with = [&self.labels[..], std::slice::from_ref(label)].concat();
            Button::new(("related-label", at))
                .xsmall()
                .max_w(px(200.))
                .icon(IconName::Plus)
                .accessibility_label(format!("Only with label {label} too"))
                .when(label.len() >= LONG_NAME, |it| it.tooltip(label.clone()))
                .child(div().min_w_0().truncate().child(label.clone()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go(this.space, &with, window, cx);
                }))
        });
        let related: Vec<_> = related.collect();
        let related = (!related.is_empty()).then(|| {
            h_flex()
                .id("related-labels")
                .role(Role::Group)
                .aria_label("Related labels")
                .test_support()
                .flex_wrap()
                .gap_1p5()
                .child(section("Related labels", cx))
                .children(related)
        });
        let every = Button::new("every-label").ghost().small();
        let every = every
            .icon(IconName::ArrowLeft)
            .label("All labels")
            .on_click(cx.listener(|this, _, window, cx| this.go(this.space, &[], window, cx)));
        let count = self.results.read(cx).count().unwrap_or_default();
        v_flex()
            .flex_shrink_0()
            .px_4()
            .pt_1()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(every)
                    .child(self.scope(cx))
                    .children(chips)
                    .child(
                        div()
                            .ml_auto()
                            .text_sm()
                            .text_color(cx.roles().text_muted)
                            .child(count),
                    ),
            )
            .children(related)
            .into_any_element()
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (label, count) = self.label_at(at)?.clone();
        let count = thousands(count as u64);
        let button = self
            .button(at, &label, &count, cx)
            .size_full()
            .justify_start()
            .child(
                h_flex()
                    .size_full()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Tag)
                            .size_3p5()
                            .text_color(cx.roles().text_muted),
                    )
                    .child(div().min_w_0().child(name("label", label)))
                    .child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.roles().text_muted)
                            .child(count),
                    ),
            );
        let line = div()
            .id(("label-row", at))
            .role(Role::ListItem)
            .aria_position_in_set(at);
        let line = line.w_full().max_w(px(560.)).h(ROW).px_1().py_0p5();
        Some(line.child(button).into_any_element())
    }

    fn button(&self, at: usize, label: &str, count: &str, cx: &mut Context<Self>) -> Button {
        let has_cursor = at == self.cursor;
        let only = [label.to_string()];
        Button::new(("one-label", at))
            .ghost()
            .tab_stop(has_cursor)
            .when(has_cursor, |it| it.track_focus(&self.focus))
            .accessibility_label(match count {
                "1" => format!("{label}, used once"),
                _ => format!("{label}, used {count} times"),
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.cursor = at;
                this.is_left.set(true);
                this.go(this.space, &only, window, cx);
            }))
    }

    /// The more it is used, the bigger.
    fn cloud(&self, cx: &mut Context<Self>) -> AnyElement {
        let counts = self.shown.iter().map(|at| self.all[*at].1);
        // One label that everything has would make the others equally small.
        let most = (counts.max().unwrap_or(1) as f32).ln().max(1.);
        let labels = (0..self.shown.len()).filter_map(|at| {
            let (label, count) = self.label_at(at)?.clone();
            let share = (count as f32).ln() / most;
            let count = thousands(count as u64);
            let word = div().min_w_0().truncate().child(label.clone());
            let word = match share {
                0.8.. => word.text_2xl(),
                0.6.. => word.text_xl(),
                0.4.. => word.text_lg(),
                0.2.. => word.text_base(),
                _ => word.text_sm(),
            };
            let button = self.button(at, &label, &count, cx).max_w(px(320.));
            let hint = match if_long(&label).is_empty() {
                true => count,
                false => format!("{label}, {count}"),
            };
            Some(button.tooltip(hint).child(word))
        });
        h_flex()
            .id("label-cloud")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.cloud_scroll)
            .content_start()
            .items_center()
            .flex_wrap()
            .px_2()
            .gap_x_1()
            .gap_y_2()
            .children(labels.collect::<Vec<_>>())
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.shown.is_empty() {
            return self.nothing(cx);
        }
        let list = div()
            .id("label-list")
            .role(Role::List)
            .aria_label("Labels")
            .aria_size_of_set(self.shown.len())
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_key))
            .test_support()
            .size_full();
        if self.by_size {
            return list.child(self.cloud(cx)).into_any_element();
        }
        let sizes = vec![size(px(0.), ROW); self.shown.len()];
        let rows = v_virtual_list(
            cx.entity(),
            "label-rows",
            Rc::new(sizes),
            |this, range: Range<usize>, _, cx| {
                stay_in_view(&mut this.cursor, &range, this.shown.len());
                range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
            },
        );
        let rows = rows.size_full().px_2().pb_4().track_scroll(&self.scroll);
        list.child(rows)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }

    fn nothing(&self, cx: &Context<Self>) -> AnyElement {
        let finder = self.finder.read(cx);
        let known = finder.known();
        let (title, text) = match known {
            None if finder.is_reading() => return div().into_any_element(),
            None => (
                "No labels yet",
                "They show here once Jirst has copied something from Confluence.",
            ),
            Some(_) if !self.all.is_empty() => (
                "No label with these letters",
                "Try fewer letters, or look in all spaces.",
            ),
            Some(known) if !known.has_labels => (
                "Still getting the labels",
                "They show here as soon as Confluence gives them.",
            ),
            Some(_) => (
                "No labels",
                "Someone adds a label to a page to find it by a word that isn't in it.",
            ),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        Empty::new().header(header).into_any_element()
    }

    /// In the place of everything, for a space that left the copy or isn't in it yet.
    fn without_space(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let known = self.finder.read(cx).known()?;
        self.space.filter(|id| known.space(*id).is_none())?;
        let text = match known.is_whole {
            true => "It is gone, or you can't see it. You can choose another one above.",
            false => "Jirst is still copying Confluence. It shows here when it has this space.",
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child("This space isn't here"))
            .description(EmptyDescription::new().child(text));
        Some(Empty::new().header(header).into_any_element())
    }

    fn notes(&self, cx: &Context<Self>) -> Vec<Note> {
        let known = self.finder.read(cx).known();
        let is_partial = known.is_some_and(|it| !it.has_labels);
        let partial = is_partial.then(|| Note {
            text: "Still getting labels. Some can be missing.".into(),
            detail: "The counts go up as the rest comes in.".into(),
            is_problem: false,
            button: None,
        });
        let results = self.results.read(cx);
        let others = match self.labels.is_empty() {
            true => Vec::new(),
            false => results.notes(cx),
        };
        partial.into_iter().chain(others).collect()
    }
}

impl Render for Labels {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (head, body) = match self.labels.is_empty() {
            true => (self.tools(cx), self.list(cx)),
            false => (
                self.chosen_labels(cx),
                self.results.clone().into_any_element(),
            ),
        };
        let body = self.without_space(cx).unwrap_or(body);
        v_flex()
            .id("wiki-labels")
            .aria_label("Labels")
            .test_support()
            .size_full()
            .child(head)
            .child(div().flex_1().min_h_0().child(body))
            .children(notes_below(self.notes(cx), cx))
    }
}
