//! The page "Search": words and filters, or CQL, with what they find below it.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, KeyDownEvent, Render, Role,
    SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    query::FieldFilter,
    wiki::find::{Filters, Search, Sort, UNDER},
};
use serde::{Deserialize, Serialize};

use super::{
    finder::FinderEvent,
    links::with_shell,
    results::{Answered, Results},
    screens::WikiScreen,
    search_filters::{FIELDS, FromCopy, with_titles, without_titles},
    side::Side,
};
use crate::{
    filter_bar::{FilterBar, FilterChanged},
    palette::Command,
    screens::Screen,
    shell::{LocalCopy, Shell},
    space::views::{Called, Chosen, Views},
    theme::ActiveRoles,
    ui::{chosen, name, notes_below, problem, search_icon, web_link},
    window_tabs::Away,
};

/// The setting with what someone looked for last. The Confluence copy can't have it, because
/// "Copy again" throws that away.
const LAST: &str = "app.wiki_search";
/// After the last key.
const TYPING: Duration = Duration::from_millis(80);
const WORDS_HELP: &str =
    "https://support.atlassian.com/confluence-cloud/docs/confluence-search-syntax/";
const CQL_HELP: &str =
    "https://developer.atlassian.com/cloud/confluence/advanced-searching-using-cql/";
const SEARCHES: Called = Called {
    button: "Searches",
    all: "Saved searches",
    name: "Name of this search",
    new: "Save this search",
    mine: "Only you see these, on this computer.",
};
const SORTS: [(Sort, &str); 3] = [
    (Sort::Best, "Best match"),
    (Sort::Changed, "Last changed"),
    (Sort::Created, "Last created"),
];

/// What is there again after a restart.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Last {
    filters: Filters,
    /// The CQL, when someone changed what the filters say.
    cql: Option<String>,
    is_cql: bool,
}

pub struct SearchPage {
    shell: WeakEntity<Shell>,
    jira: LocalCopy,
    filters: Filters,
    /// The CQL that someone made of them. It stays until a filter changes.
    written: Option<String>,
    is_cql: bool,
    words: Entity<InputState>,
    cql: Entity<InputState>,
    bar: Entity<FilterBar>,
    archived: Rc<Cell<bool>>,
    saved: Entity<Views<Search>>,
    results: Entity<Results>,
    typing: Task<()>,
    _following: [Subscription; 6],
}

/// Without the titles of pages, which this person can lose the right to see.
fn to_keep(mut search: Search) -> Search {
    if let Search::Filters(it) = &mut search {
        without_titles(it);
    }
    search
}

impl SearchPage {
    pub fn new(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> Entity<SearchPage> {
        let (jira, results) = (shell.copy.clone(), Results::new(shell, cx));
        let (finder, weak) = (shell.wiki.finder.clone(), cx.weak_entity());
        let last = jira.store.borrow().as_ref().and_then(|it| {
            let last = it.setting(LAST).ok().flatten()?;
            serde_json::from_str::<Last>(&last).ok()
        });
        let last = last.unwrap_or_default();
        cx.new(|cx| {
            let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search Confluence"));
            let cql = cx.new(|cx| InputState::new(window, cx).placeholder("Such as type = page"));
            let archived = Rc::new(Cell::new(last.filters.archived));
            let offers = FromCopy {
                finder: finder.clone(),
                jira: jira.clone(),
                archived: archived.clone(),
                among: None,
            };
            let bar = cx.new(|cx| FilterBar::new(Rc::new(offers), false, cx.focus_handle()));
            let saved = Views::<Search>::new("wiki-search", "site", jira.clone()).called(SEARCHES);
            let saved = cx.new(|_| saved);
            let typed = |this: &mut SearchPage,
                         _: &Entity<InputState>,
                         event: &InputEvent,
                         window: &mut Window,
                         cx: &mut Context<SearchPage>| match event {
                InputEvent::Change => {
                    this.typing = cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(TYPING).await;
                        let _ = this.update(cx, |this, cx| this.take_typed(cx));
                    });
                }
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.take_typed(cx),
                InputEvent::Focus => {}
            };
            let following = [
                cx.subscribe_in(&words, window, typed),
                cx.subscribe_in(&cql, window, typed),
                cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
                    let FilterChanged(filter) = event;
                    this.set_filter(filter.clone(), window, cx);
                }),
                cx.subscribe_in(&saved, window, |this, _, event, window, cx| {
                    let Chosen(search) = event;
                    this.show(search.clone(), window, cx);
                }),
                cx.subscribe(&results, |_, _, _: &Answered, cx| cx.notify()),
                cx.subscribe_in(&finder, window, |this, _, _: &FinderEvent, window, cx| {
                    // A page above can have another title, or be gone.
                    if this.filters.fields.iter().any(|it| it.field == UNDER) {
                        this.fill_bar(window, cx);
                    }
                    cx.notify();
                }),
            ];
            let mut page = SearchPage {
                shell: weak,
                jira,
                filters: last.filters,
                written: last.cql,
                is_cql: last.is_cql,
                words,
                cql,
                bar,
                archived,
                saved,
                results,
                typing: Task::ready(()),
                _following: following,
            };
            page.fill(window, cx);
            // Without saving it, because one that can't be read shouldn't be lost by looking.
            page.find(cx);
            page
        })
    }

    fn search(&self) -> Search {
        match &self.written {
            Some(cql) if self.is_cql => Search::Cql(cql.clone()),
            _ => Search::Filters(self.filters.clone()),
        }
    }

    pub fn results(&self) -> &Entity<Results> {
        &self.results
    }

    /// Has every control show the search.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        self.archived.set(self.filters.archived);
        let cql = self.written.clone().unwrap_or_else(|| self.filters.cql());
        let both = [(&self.words, self.filters.words.clone()), (&self.cql, cql)];
        for (input, text) in both {
            input.update(cx, |input, cx| {
                if input.value() != text {
                    input.set_value(text, window, cx);
                }
            });
        }
        self.fill_bar(window, cx);
    }

    fn fill_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let finder = self.results.read(cx).finder.clone();
        if let Some(known) = finder.read(cx).known() {
            with_titles(&mut self.filters, known);
        }
        let always = FIELDS.iter().map(|it| it.0.to_string()).collect();
        let fields = self.filters.fields.clone();
        self.bar
            .update(cx, |bar, cx| bar.show(always, fields, window, cx));
        cx.notify();
    }

    /// Looks for what the controls say.
    fn find(&mut self, cx: &mut Context<Self>) {
        let search = to_keep(self.search());
        self.results
            .update(cx, |results, cx| results.look_for(search.clone(), cx));
        self.saved.update(cx, |saved, cx| saved.set_now(search, cx));
        cx.notify();
    }

    /// The same, and remembers it.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.find(cx);
        let mut filters = self.filters.clone();
        without_titles(&mut filters);
        let last = Last {
            filters,
            cql: self.written.clone(),
            is_cql: self.is_cql,
        };
        if let Ok(last) = serde_json::to_string(&last)
            && let Some(store) = self.jira.store.borrow_mut().as_mut()
        {
            // Without it, only the next start is different.
            let _ = store.set_setting(LAST, &last);
        }
    }

    /// Shows another search.
    pub fn show(&mut self, search: Search, window: &mut Window, cx: &mut Context<Self>) {
        match search {
            Search::Filters(filters) => {
                self.filters = filters;
                (self.written, self.is_cql) = (None, false);
            }
            Search::Cql(cql) => {
                self.filters = Filters::default();
                (self.written, self.is_cql) = (Some(cql), true);
            }
        }
        self.bar.update(cx, |bar, cx| drop(bar.close(cx)));
        self.fill(window, cx);
        self.look(cx);
    }

    fn take_typed(&mut self, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        if self.is_cql {
            let cql = self.cql.read(cx).value().to_string();
            let now = self.written.clone();
            if now.unwrap_or_else(|| self.filters.cql()) == cql {
                return;
            }
            // Back to what the filters say is no change of them.
            self.written = Some(cql).filter(|it| *it != self.filters.cql());
        } else {
            let words = self.words.read(cx).value().to_string();
            if words == self.filters.words {
                return;
            }
            self.filters.words = words;
            self.written = None;
        }
        self.look(cx);
    }

    fn change(
        &mut self,
        change: impl FnOnce(&mut Filters),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Also the last letters, which still wait.
        self.filters.words = self.words.read(cx).value().to_string();
        change(&mut self.filters);
        self.written = None;
        self.fill(window, cx);
        self.look(cx);
    }

    fn set_filter(&mut self, filter: FieldFilter, window: &mut Window, cx: &mut Context<Self>) {
        let change = |filters: &mut Filters| {
            let fields = &mut filters.fields;
            match fields.iter_mut().find(|it| it.field == filter.field) {
                Some(old) => *old = filter,
                None => fields.push(filter),
            }
            fields.retain(|it| !it.test.is_empty());
        };
        self.change(change, window, cx);
    }

    fn set_cql(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_cql == on {
            return;
        }
        self.take_typed(cx);
        self.is_cql = on;
        self.fill(window, cx);
        self.look(cx);
        self.focus_field(window, cx);
    }

    /// Opens what it finds as a list to change several at once.
    fn manage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.take_typed(cx);
        let Ok(search) = serde_json::to_string(&to_keep(self.search())) else {
            return;
        };
        let shell = self.shell.clone();
        let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.go(Screen::Wiki(WikiScreen::ManageFound { search }), window, cx);
        };
        with_shell(&shell, go, window, cx);
    }

    pub fn focus_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        let field = if self.is_cql { &self.cql } else { &self.words };
        field.focus_handle(cx).focus(window, cx);
    }

    // How it looks.

    /// "Filters" and "CQL".
    fn modes(&self, cx: &mut Context<Self>) -> AnyElement {
        let mode = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let is_on = on == self.is_cql;
            let button = Button::new(id).ghost().small().label(label);
            chosen(button.aria_selected(is_on), is_on, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.set_cql(on, window, cx)))
        };
        h_flex()
            .id("search-modes")
            .role(Role::Group)
            .aria_label("How to search")
            .flex_shrink_0()
            .gap_0p5()
            .child(mode("mode-filters", "Filters", false, cx))
            .child(mode("mode-cql", "CQL", true, cx))
            .into_any_element()
    }

    fn field(&self, cx: &mut Context<Self>) -> AnyElement {
        let input = match self.is_cql {
            true => Input::new(&self.cql).aria_label("CQL"),
            false => Input::new(&self.words).aria_label("Search Confluence"),
        };
        div()
            .id("search-field")
            .flex_1()
            // A query is longer than a few words, so the buttons go below it in a narrow window.
            .min_w(px(if self.is_cql { 320. } else { 200. }))
            .when(!self.is_cql, |it| it.max_w(px(560.)))
            // The results are below it.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "down" && !key.modifiers.modified() {
                    let results = this.results.clone();
                    if results.update(cx, |it, cx| it.focus_first(window, cx)) {
                        cx.stop_propagation();
                    }
                }
            }))
            .child(input.cleanable(true).prefix(search_icon(cx)))
            .into_any_element()
    }

    fn filters_line(&self, cx: &mut Context<Self>) -> AnyElement {
        type Set = fn(&mut Filters, bool);
        let check = |id: &'static str,
                     label: &'static str,
                     is_on: bool,
                     set: Set,
                     cx: &mut Context<Self>| {
            let this = cx.weak_entity();
            Checkbox::new(id)
                .label(label)
                .checked(is_on)
                .on_change(move |is_on, window, cx| {
                    let is_on = *is_on;
                    let _ = this.update(cx, |this, cx| {
                        this.change(|it| set(it, is_on), window, cx);
                    });
                })
        };
        let titles = check(
            "titles-only",
            "Titles only",
            self.filters.titles_only,
            |it, on| it.titles_only = on,
            cx,
        );
        let archived = check(
            "with-archived",
            "Include archived spaces",
            self.filters.archived,
            |it, on| it.archived = on,
            cx,
        );
        h_flex()
            .flex_wrap()
            .gap_x_4()
            .gap_y_1()
            .text_sm()
            .child(div().min_w_0().child(self.bar.clone()))
            .child(titles)
            .child(archived)
            .into_any_element()
    }

    /// In the line of the count, which has room for it, so nothing moves when it comes.
    fn clear(&self, cx: &mut Context<Self>) -> Option<Button> {
        let has_filters = !self.is_cql && !self.filters.fields.is_empty();
        has_filters.then(|| {
            let clear = Button::new("clear-filters").ghost().small();
            let clear = clear.label("Clear filters").flex_shrink_0();
            clear.on_click(cx.listener(|this, _, window, cx| {
                this.change(|it| it.fields.clear(), window, cx);
                // The button is gone.
                this.focus_field(window, cx);
            }))
        })
    }

    fn cql_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let results = self.results.read(cx);
        let error = results.error.as_ref().filter(|_| self.written.is_some());
        let text = error.map(|error| {
            let cql = self.written.as_deref().unwrap_or_default();
            let before = cql.get(..error.at).unwrap_or(cql);
            let message = error.message.trim_end_matches('.');
            format!("{message}, at character {}", before.chars().count() + 1)
        });
        let line = h_flex().min_h_8().flex_wrap().gap_3().text_sm();
        line.map(|line| match text {
            Some(text) => line.child(
                div()
                    .id("cql-problem")
                    .role(Role::Alert)
                    .aria_label(text.clone())
                    .test_support()
                    .min_w_0()
                    .child(problem(text, cx)),
            ),
            None if self.written.is_some() => {
                let text = "The filters don't follow what you change here.";
                line.child(div().text_color(cx.roles().text_muted).child(text))
            }
            None => {
                let text = "This is what the filters say. You can change it.";
                line.child(div().text_color(cx.roles().text_muted).child(text))
            }
        })
        .child(web_link("cql-help", "What CQL can do", CQL_HELP))
        .into_any_element()
    }

    fn sort(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.filters.sort;
        let label = SORTS.iter().find(|it| it.0 == now).map_or("", |it| it.1);
        let this = cx.weak_entity();
        Button::new("sort-results")
            .ghost()
            .small()
            .label(label)
            .dropdown_caret(true)
            .accessibility_label(format!("Sort by: {label}"))
            .dropdown_menu(move |menu, _, _| {
                SORTS.iter().fold(menu, |menu, (sort, name)| {
                    let (this, sort) = (this.clone(), *sort);
                    let line = PopupMenuItem::new(*name).checked(sort == now);
                    menu.item(line.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change(|it| it.sort = sort, window, cx);
                        });
                    }))
                })
            })
            .into_any_element()
    }

    /// Before someone looks for anything.
    fn start(&self) -> AnyElement {
        let (text, help) = match self.is_cql {
            true => (
                "Write conditions with \"and\" and \"or\" between them, such as: type = page and \
                 label = \"plan\" and lastmodified > now(\"-4w\").",
                web_link("cql-start-help", "What CQL can do", CQL_HELP),
            ),
            false => (
                "Finds pages, posts, files, spaces and comments. Put words in quotes to find \
                 them next to each other, and write AND, OR and NOT in capitals.",
                web_link("search-help", "More about searching", WORDS_HELP),
            ),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child("Search Confluence"))
            .description(EmptyDescription::new().child(text));
        let empty = Empty::new().header(header);
        empty
            .content(EmptyContent::new().child(help))
            .into_any_element()
    }
}

impl Render for SearchPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.search().is_empty();
        let results = self.results.read(cx);
        let (count, notes) = (results.count(), results.notes(cx));
        let count = count.filter(|_| !is_empty).unwrap_or_default();
        let has_sort = !(self.is_cql && self.written.is_some());
        let head = h_flex()
            .flex_wrap()
            .gap_2()
            .child(self.field(cx))
            .child(self.modes(cx))
            .child(div().ml_auto().child(self.saved.clone()));
        let below = match self.is_cql {
            true => self.cql_line(cx),
            false => self.filters_line(cx),
        };
        let manage = (!is_empty).then(|| {
            Button::new("manage-found")
                .ghost()
                .small()
                .icon(IconName::ListChecks)
                .label("Manage these")
                .tooltip("Show them in a list to change several at once")
                .on_click(cx.listener(|this, _, window, cx| this.manage(window, cx)))
        });
        let line = h_flex()
            .flex_shrink_0()
            .h_8()
            .px_4()
            .gap_2()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(
                div()
                    .id("result-count")
                    .role(Role::Label)
                    .aria_label(count.clone())
                    .test_support()
                    .min_w_0()
                    .child(name("count", count)),
            )
            .children(self.clear(cx))
            .child(div().flex_1())
            .children(manage)
            .children(has_sort.then(|| self.sort(cx)));
        let body = match is_empty {
            true => self.start(),
            false => self.results.clone().into_any_element(),
        };
        v_flex()
            .id("wiki-search")
            .aria_label("Search")
            .test_support()
            .size_full()
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px_4()
                    .pt_1()
                    .gap_2()
                    .child(head)
                    .child(below),
            )
            .child(line)
            .child(div().flex_1().min_h_0().child(body))
            .children(notes_below(notes, cx).filter(|_| !is_empty))
    }
}

pub fn commands(shell: &Shell, _: &App) -> Vec<Command> {
    let command = |name: &'static str, icon, run| Command {
        name: SharedString::from(name),
        icon,
        keys: None,
        run,
    };
    // On the side of Jira, "Search" could be about work items.
    let search = match shell.screens.side() {
        Side::Jira => "Advanced search in Confluence",
        Side::Confluence => "Advanced search",
    };
    let labels = match shell.screens.side() {
        Side::Jira => "Browse labels in Confluence",
        Side::Confluence => "Browse labels",
    };
    vec![
        command(search, IconName::Search, |shell, window, cx| {
            shell.search_confluence(None, window, cx);
        }),
        command(labels, IconName::Tag, |shell, window, cx| {
            let space = shell.space_here(window, cx).map(|it| it.to_string());
            let screen = WikiScreen::Labels { space, label: None };
            shell.go(Screen::Wiki(screen), window, cx);
        }),
    ]
}

impl Shell {
    /// Opens the page "Search", with these words or with what someone looked for last.
    pub(crate) fn search_confluence(
        &mut self,
        words: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filters = words.map(|words| Filters {
            words,
            ..Filters::default()
        });
        self.open_search(filters, window, cx);
    }

    /// The same with filters.
    pub(crate) fn open_search(
        &mut self,
        filters: Option<Filters>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = Screen::Wiki(WikiScreen::Search);
        let is_here = self
            .screens
            .here
            .as_ref()
            .is_some_and(|it| it.screen == screen);
        if let Some(how) = self.asks_for_tab().filter(|_| !is_here) {
            let to = Away::at(self.spot_of(screen).0).with_wiki_search(filters);
            return self.open_tab(to, how, window, cx);
        }
        self.go(screen, window, cx);
        self.show_wiki_search(filters, window, cx);
    }

    /// Has the page "Search" that is open look for this.
    pub(crate) fn show_wiki_search(
        &mut self,
        filters: Option<Filters>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.screens.view().and_then(|it| it.downcast().ok());
        let Some(page): Option<Entity<SearchPage>> = view else {
            return;
        };
        page.update(cx, |page, cx| {
            if let Some(filters) = filters {
                page.show(Search::Filters(filters), window, cx);
            }
            page.focus_field(window, cx);
        });
    }

    /// The Confluence space of the page that someone reads.
    fn space_here(&self, window: &Window, cx: &App) -> Option<u64> {
        let page = self
            .read_page(window, cx)
            .filter(|_| self.screens.side() == Side::Confluence)?;
        let about = page.read(cx).about.as_ref()?;
        Some(about.content.space)
    }
}
