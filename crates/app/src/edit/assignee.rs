//! The list of people to choose from, for the assignee and for a person in a form.

use std::{collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, Pixels, SharedString, Task, Window,
    assets::IconName,
    component::{
        ActiveTheme, IndexPath, Sizable, h_flex,
        list::{List, ListDelegate, ListItem, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{Among, Questions},
    edits::Person,
};

use super::{What, ask, note, why};
use crate::{
    agents::{AGENT, agents, is_agent},
    board::card::is_new_key,
    shell::Shell,
    theme::ActiveRoles,
    ui::{enter_bar, name, person},
};

/// How long after the last key Jira is asked.
pub(crate) const REST: Duration = Duration::from_millis(250);

pub(super) type Choose = Rc<dyn Fn(Option<Person>, &mut Window, &mut App)>;

/// Who to choose from. Those we know come at once, and those of Jira below them, so nothing moves
/// under the pointer.
pub struct People {
    questions: Option<Arc<dyn Questions>>,
    key: String,
    /// The key of the space, for a work item that Jira doesn't have yet.
    space: Option<String>,
    /// The first one is the person who is signed in.
    known: Vec<Person>,
    /// The id of who it is now.
    current: Option<String>,
    pub(crate) query: String,
    /// `None` is for nobody.
    found: Vec<Option<Person>>,
    note: Option<SharedString>,
    selected: Option<IndexPath>,
    choose: Choose,
    /// For those who can see the work item, instead of who can be its assignee: the ids of those
    /// who aren't a choice.
    without: Option<HashSet<String>>,
    /// A new question takes the place of the last one, so an old answer never comes in.
    asking: Task<()>,
    /// Whether Jira still has to answer.
    is_asking: bool,
}

impl People {
    pub(super) fn list(
        shell: &Shell,
        key: String,
        current: Option<String>,
        without: Option<HashSet<String>>,
        choose: Choose,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<ListState<People>> {
        let mut known = vec![shell.me()];
        let new = is_new_key(&key).then(|| {
            let store = shell.copy.store.borrow();
            Some(store.as_ref()?.work_item(&key).ok()??.space_key)
        });
        let new = new.flatten();
        let space = key.rsplit_once('-').map_or("", |(space, _)| space);
        let space = new.as_deref().unwrap_or(space);
        known.extend(shell.board_area.read(cx).people_in(space));
        // An agent has no use for a notification.
        let without = without.map(|mut without| {
            without.extend(agents(cx));
            without
        });
        let mut seen = without.clone().unwrap_or_default();
        known.retain(|it| seen.insert(it.id.clone()));
        let mut people = People {
            questions: shell.editing.questions.clone(),
            key,
            space: new,
            known,
            current,
            query: String::new(),
            found: Vec::new(),
            note: None,
            selected: None,
            choose,
            without,
            asking: Task::ready(()),
            is_asking: false,
        };
        people.look();
        cx.new(|cx| {
            let mut list = ListState::new(people, window, cx).searchable(true);
            list.delegate_mut().ask(window, cx);
            list
        })
    }

    /// Finds the people we know.
    fn look(&mut self) {
        let query = self.query.to_lowercase();
        let fits = |person: &&Person| {
            let email = person.email.as_deref().unwrap_or_default();
            person.name.to_lowercase().contains(&query) || email.to_lowercase().contains(&query)
        };
        let known = self.known.iter().filter(fits).cloned().map(Some);
        self.found = known.collect();
        if self.without.is_some() {
            return;
        }
        // Enter takes the first one, and someone called Ed means more than "unassigned".
        match query.is_empty() {
            true => self.found.insert(0, None),
            false if "unassigned".starts_with(&query) => self.found.push(None),
            false => {}
        }
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.is_asking = true;
        let (questions, query) = (self.questions.clone(), self.query.clone());
        let (key, space) = (self.key.clone(), self.space.clone());
        let is_assignee = self.without.is_none();
        self.asking = cx.spawn_in(window, async move |list, cx| {
            cx.background_executor().timer(REST).await;
            let text = query.clone();
            let asking = cx.update(|_, cx| {
                ask(
                    questions,
                    move |it| {
                        let among = space.as_deref().map_or(Among::Item(&key), Among::Space);
                        match is_assignee {
                            true => it.assignable(among, &text),
                            false => it.mentionable(among, &text),
                        }
                    },
                    cx,
                )
            });
            let Ok(asking) = asking else { return };
            let answer = asking.await;
            let _ = list.update_in(cx, |list, window, cx| {
                let people = list.delegate_mut();
                let was_empty = people.found.is_empty();
                people.answered(&query, answer);
                if was_empty && !people.found.is_empty() {
                    list.set_selected_index(Some(IndexPath::default()), window, cx);
                }
                cx.notify();
            });
        });
    }

    pub(super) fn answered(&mut self, query: &str, answer: Result<Vec<Person>, ApiError>) {
        if query != self.query {
            return;
        }
        self.is_asking = false;
        self.note = match &answer {
            Ok(_) => None,
            Err(ApiError::Offline) => {
                Some("No connection, so these are only the people Jirst knows".into())
            }
            Err(error) => Some(why(error).into()),
        };
        let without = self.without.as_ref();
        let mut people = answer.unwrap_or_default();
        people.retain(|it| without.is_none_or(|without| !without.contains(&it.id)));
        for person in people {
            let mut found = self.found.iter_mut().flatten();
            match found.find(|it| it.id == person.id) {
                // The local copy doesn't have these.
                Some(known) => known.email = person.email.or(known.email.take()),
                None => self.found.push(Some(person)),
            }
        }
    }

    /// What the list is for.
    pub(super) fn label(&self) -> &'static str {
        match self.without {
            Some(_) => "Add watchers",
            None => "Assign",
        }
    }

    /// That it is an agent, or the email address when there is someone else in the list with the
    /// same name.
    fn hint(&self, person: &Person, cx: &App) -> Option<SharedString> {
        if is_agent(&person.id, cx) {
            return Some(AGENT.into());
        }
        let mut others = self.found.iter().flatten();
        let is_double = others.any(|it| it.name == person.name && it.id != person.id);
        let email = person.email.clone().filter(|_| is_double);
        email.map(SharedString::from)
    }

    fn is_current(&self, person: &Option<Person>) -> bool {
        self.current.as_deref() == person.as_ref().map(|it| it.id.as_str())
    }
}

impl ListDelegate for People {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.found.len()
    }

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        if self.query.is_empty() {
            // The list selects its first row now, and that one is for nobody.
            cx.defer_in(window, |list, window, cx| {
                if list.delegate().query.is_empty() {
                    list.set_selected_index(None, window, cx);
                    cx.notify();
                }
            });
        }
        self.look();
        self.ask(window, cx);
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let who = self.found.get(at.row)?;
        let text = who.as_ref().map(|it| SharedString::from(it.name.clone()));
        let email = who.as_ref().and_then(|it| self.hint(it, cx));
        let line = h_flex()
            .w_full()
            .relative()
            .min_h_6()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .min_w_0()
            .gap_2()
            .text_sm()
            .child(person(text.clone(), cx).of(who.as_ref().map(|it| it.id.clone())))
            .child(
                div()
                    .min_w_0()
                    .child(name("name", text.unwrap_or("Unassigned".into()))),
            )
            .children(email.map(|email| {
                let email = div().flex_1().min_w_0().child(name("email", email));
                email.text_xs().text_color(cx.roles().text_muted)
            }));
        let item = ListItem::new(at).h_8().px_2().rounded(cx.theme().radius);
        let item = item.confirmed(self.is_current(who));
        Some(item.check_icon(IconName::Check).child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, cx: &App) -> Option<SharedString> {
        let who = self.found.get(at.row)?;
        let mut label = match who {
            Some(it) => match self.hint(it, cx) {
                Some(hint) => format!("{}, {hint}", it.name),
                None => it.name.clone(),
            },
            None => "Unassigned".into(),
        };
        if self.is_current(who) {
            label += ", chosen";
        }
        Some(label.into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let line = div().py_3().px_2().text_sm();
        let text = match self.is_asking {
            true => "Asking Jira…",
            false => "Nobody found",
        };
        line.text_color(cx.roles().text_muted).child(text)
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
        let who = self.selected.and_then(|at| self.found.get(at.row));
        let Some(who) = who.cloned() else { return };
        let choose = self.choose.clone();
        // The menu closes, and this list with it.
        window.defer(cx, move |window, cx| choose(who, window, cx));
    }
}

/// With `room`, it is a page of the palette instead of a menu. One above a button keeps its height,
/// so the search field stays in place when there are fewer results.
pub(crate) fn menu(
    list: &Entity<ListState<People>>,
    room: Option<Pixels>,
    is_above: bool,
    cx: &App,
) -> AnyElement {
    let about = list.read(cx).delegate().note.clone();
    v_flex()
        .child(
            List::new(list)
                .search_placeholder("Search people")
                .max_h(room.unwrap_or(px(320.)))
                .when(room.is_some(), |list| list.large())
                .when(is_above, |list| list.h(px(320.)))
                .p_1(),
        )
        .children(about.map(|text| note(text, cx)))
        .into_any_element()
}

impl Shell {
    /// Opens the list of people who can be the assignee.
    pub fn choose_assignee(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.assignee_list(item, window, cx) else {
            return;
        };
        // The line below the list is drawn here.
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        self.float(What::Assignee(list), window, cx);
    }

    /// The people who can be the assignee. Choosing one closes what floats.
    pub(crate) fn assignee_list(
        &self,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ListState<People>>> {
        let now = self.item(item)?;
        let current = Person::of(&now.fields["assignee"]).map(|it| it.id);
        let shell = cx.weak_entity();
        let choose: Choose = Rc::new(move |who, window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.close_floating(window, cx);
                shell.assign(item, who, cx);
            });
        });
        Some(People::list(
            self, now.key, current, None, choose, window, cx,
        ))
    }
}
