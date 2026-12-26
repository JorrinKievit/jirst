//! The search as choices instead of JQL.

use std::{cell::RefCell, rc::Rc, time::Duration};

use chrono::{Utc, Weekday};
use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, Role, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    jql::{Query, parse, write},
    query::{
        Basic, Choice, Control, FieldFilter, FilterOn, Found, Test, basic::CURRENT_USER, options,
    },
};

use super::AllWork;
use crate::{
    board::BoardArea,
    fields::choice::Look,
    filter_bar::{FilterBar, FilterChanged, Offers},
    ui::{chosen, problem, search_icon},
};

/// Those that always have a button, as in Jira.
const ALWAYS: [&str; 4] = ["project", "issuetype", "status", "assignee"];
/// After the last key in the text. Jira has to look for words, so it is longer than for a query
/// that Jirst can answer.
const WORDS: Duration = Duration::from_millis(500);

/// What there is to choose from: what the work items of the chosen spaces have.
pub(crate) struct InSpaces {
    pub area: WeakEntity<BoardArea>,
    /// The filter on the space.
    pub spaces: Rc<RefCell<Option<FieldFilter>>>,
}

impl InSpaces {
    /// Only what there is in this space.
    pub fn one(area: WeakEntity<BoardArea>, space: Choice) -> InSpaces {
        let only = FieldFilter {
            field: "project".into(),
            test: Test::Any(vec![Some(space)]),
        };
        InSpaces {
            area,
            spaces: Rc::new(RefCell::new(Some(only))),
        }
    }
}

impl Offers for InSpaces {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        self.area.fields(cx)
    }

    fn field(&self, id: &str, cx: &App) -> FilterOn {
        self.area.field(id, cx)
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        let Some(area) = self.area.upgrade() else {
            return Vec::new();
        };
        let area = area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return Vec::new();
        };
        let spaces = self.spaces.borrow();
        // The other spaces stay there to choose.
        let spaces = spaces.as_ref().filter(|_| field != "project");
        let bound = spaces.and_then(|filter| {
            let basic = Basic {
                fields: vec![filter.clone()],
                ..Basic::default()
            };
            basic.to_query().bind(names, index, Utc::now()).ok()
        });
        let items = || {
            let is_here = |it: &&_| bound.as_ref().is_none_or(|bound| bound.matches(it));
            index.iter().filter(is_here)
        };
        let mut all = options(field, items(), test, names, index);
        if names.filter_on(field).control == Control::People {
            // Those two come first, as in Jira. "Current user" is whoever opens the filter.
            let is_me = |it: &Choice| it.ids.iter().any(|id| id == CURRENT_USER);
            all.retain(|it| !it.choice.as_ref().is_some_and(is_me));
            let nobody = all.iter().position(|it| it.choice.is_none());
            let nobody = nobody.map_or(0, |at| all.remove(at).count);
            let account = self.area.me(cx);
            let of_me = |it: &&Found| {
                let ids = it.choice.as_ref().map(|it| &it.ids);
                ids.is_some_and(|ids| ids.contains(&account))
            };
            let mine = all.iter().find(of_me).map_or(0, |it| it.count);
            let me = Choice {
                name: "Current user".into(),
                ids: vec![CURRENT_USER.into()],
            };
            let first = [(Some(me), mine), (None, nobody)];
            all.splice(..0, first.map(|(choice, count)| Found { choice, count }));
        }
        all
    }

    fn look(&self, field: &str, id: &str, cx: &App) -> Look {
        self.area.look(field, id, cx)
    }

    fn me(&self, _: &App) -> String {
        CURRENT_USER.into()
    }

    fn week_start(&self, cx: &App) -> Weekday {
        self.area.week_start(cx)
    }
}

/// The controls of "Basic".
pub(super) struct Controls {
    bar: Entity<FilterBar>,
    words: Entity<InputState>,
    spaces: Rc<RefCell<Option<FieldFilter>>>,
    /// The search in choices. `None` when there is no way to show it with those.
    now: Option<Basic>,
    /// Someone wants "Basic" for a search that it can't show.
    is_too_complex: bool,
}

impl Controls {
    pub fn new(
        area: &Entity<BoardArea>,
        window: &mut Window,
        cx: &mut Context<AllWork>,
    ) -> Controls {
        let spaces = Rc::<RefCell<_>>::default();
        let offers = InSpaces {
            area: area.downgrade(),
            spaces: spaces.clone(),
        };
        let bar = cx.new(|cx| FilterBar::new(Rc::new(offers), true, cx.focus_handle()));
        cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
            let FilterChanged(filter) = event;
            this.set_filter(filter.clone(), window, cx);
        })
        .detach();
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search work items"));
        cx.subscribe_in(&words, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.typing = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(WORDS).await;
                    let _ = this.update_in(cx, |this, window, cx| this.take_words(window, cx));
                });
            }
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.take_words(window, cx),
            InputEvent::Focus => {}
        })
        .detach();
        Controls {
            bar,
            words,
            spaces,
            // Until the first answer, nobody knows better.
            now: Some(Basic::default()),
            is_too_complex: false,
        }
    }
}

impl AllWork {
    /// Whether the search shows as choices now.
    pub(super) fn shows_basic(&self) -> bool {
        self.is_basic && self.basic.now.is_some()
    }

    fn in_basic(&self, query: &Query, cx: &App) -> Option<Basic> {
        let area = self.area.read(cx);
        Basic::of(query, area.names()?, area.index()?)
    }

    /// Has the choices follow the search.
    pub(super) fn show_basic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        if area.names().is_none() || area.index().is_none() {
            return;
        }
        let query = parse(&self.search.jql).ok();
        self.basic.now = query.and_then(|query| {
            let clause = Query {
                order: Vec::new(),
                ..query
            };
            self.in_basic(&clause, cx)
        });
        self.basic.is_too_complex = false;
        let now = self.basic.now.clone().unwrap_or_default();
        let spaces = now.fields.iter().find(|it| it.field == "project");
        *self.basic.spaces.borrow_mut() = spaces.cloned();
        let always = ALWAYS.map(String::from).to_vec();
        self.basic
            .bar
            .update(cx, |bar, cx| bar.show(always, now.fields, window, cx));
        self.basic.words.update(cx, |words, cx| {
            if words.value().trim() != now.text.trim() {
                words.set_value(now.text, window, cx);
            }
        });
        cx.notify();
    }

    /// Searches for something else than these choices, in the same order.
    fn change_basic(
        &mut self,
        change: impl FnOnce(&mut Basic),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(mut basic), Ok(mut query)) = (self.basic.now.clone(), parse(&self.search.jql))
        else {
            return;
        };
        change(&mut basic);
        query.clause = basic.to_query().clause;
        self.search.jql = write(&query);
        self.rewritten(window, cx);
    }

    fn set_filter(&mut self, filter: FieldFilter, window: &mut Window, cx: &mut Context<Self>) {
        let change = |basic: &mut Basic| {
            let fields = &mut basic.fields;
            match fields.iter_mut().find(|it| it.field == filter.field) {
                Some(old) => *old = filter,
                None => fields.push(filter),
            }
            fields.retain(|it| !it.test.is_empty());
        };
        self.change_basic(change, window, cx);
    }

    fn take_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.basic.words.read(cx).value().trim().to_string();
        let now = self.basic.now.as_ref();
        if self.shows_basic() && now.is_some_and(|it| it.text.trim() != words) {
            self.change_basic(|basic| basic.text = words, window, cx);
        }
    }

    pub(super) fn set_basic(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on && !self.shows_basic() {
            let typed = self.editor.read(cx).text();
            let query = parse(&typed).ok();
            let fits = query.is_some_and(|query| {
                let clause = Query {
                    order: Vec::new(),
                    ..query
                };
                self.in_basic(&clause, cx).is_some()
            });
            if !fits {
                self.basic.is_too_complex = true;
                return cx.notify();
            }
            // Also what they didn't run yet.
            self.take_typed(cx);
        }
        self.is_basic = on;
        self.basic.is_too_complex = false;
        self.write_query(window, cx);
        self.save(cx);
        if !on {
            // They want to write, and here a letter could be a shortcut.
            self.editor.focus_handle(cx).focus(window, cx);
        }
    }

    /// "Basic" and "JQL", next to the search.
    pub(super) fn modes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_basic = self.shows_basic();
        let mode = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let button = Button::new(id).ghost().small().label(label);
            let button = button.aria_selected(on == is_basic);
            chosen(button, on == is_basic, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.set_basic(on, window, cx);
            }))
        };
        h_flex()
            .id("modes")
            .role(Role::Group)
            .aria_label("How to search")
            .flex_shrink_0()
            .gap_0p5()
            .child(mode("mode-basic", "Basic", true, cx))
            .child(mode("mode-jql", "JQL", false, cx))
    }

    pub(super) fn basic_line(&self, cx: &App) -> impl IntoElement + use<> {
        let words = Input::new(&self.basic.words)
            .cleanable(true)
            .prefix(search_icon(cx))
            .aria_label("Search work items");
        // The filters go below the search when there is no room beside it.
        let bar = div().flex_1().min_w(px(240.));
        h_flex()
            .flex_wrap()
            .items_start()
            .gap_2()
            .child(div().w(px(200.)).max_w_full().child(words))
            .child(bar.child(self.basic.bar.clone()))
    }

    pub(super) fn too_complex(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.basic.is_too_complex.then(|| {
            let stay = Button::new("stay-in-jql")
                .link()
                .small()
                .label("Stay in JQL");
            let stay = stay.on_click(cx.listener(|this, _, _, cx| {
                this.basic.is_too_complex = false;
                cx.notify();
            }));
            let text = "This query is too complex for Basic";
            h_flex()
                .id("too-complex")
                .role(Role::Alert)
                .aria_label(text)
                .gap_2()
                .child(problem(text, cx))
                .child(stay)
                .test_support()
        })
    }
}
