//! A list to choose a work item from, by its key, words or a pasted link.

use std::{collections::HashSet, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Pixels, SharedString,
    Task, Window,
    component::{
        ActiveTheme, IndexPath, h_flex,
        list::{List, ListDelegate, ListItem, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::Questions,
    edits::LinkEnd,
    facts::{Fact, Facts, Index},
    jql::Names,
    search::{self, Typed},
    site::SiteUrl,
    store::{Store, StoreError},
};
use serde_json::{Value, json};

use crate::{
    board::{
        BoardArea,
        card::{shown_key, summary, work_type},
    },
    edit::{REST, ask, note, why},
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::{WorkType, enter_bar, name},
};

/// How many it shows. Someone who doesn't find it in these types some more.
const MOST: usize = 50;

/// The work items that can be chosen, best first. The number is how many are wanted.
pub type Look = Rc<dyn Fn(&str, &Index, &Store, usize) -> Result<Vec<u64>, StoreError>>;
/// Whether one that isn't in the local copy can be chosen, by its id.
pub type Elsewhere = Rc<dyn Fn(u64) -> bool>;
pub type Choose = Rc<dyn Fn(LinkEnd, &mut Window, &mut App)>;

#[derive(Clone)]
struct Found {
    kind: WorkType,
    key: SharedString,
    summary: SharedString,
    end: LinkEnd,
}

pub struct ItemPicker {
    copy: LocalCopy,
    board_area: Entity<BoardArea>,
    site: SiteUrl,
    /// For a key that isn't here. `None` when only what is here can be chosen.
    questions: Option<Arc<dyn Questions>>,
    elsewhere: Option<Elsewhere>,
    look: Look,
    choose: Choose,
    query: String,
    found: Vec<Found>,
    /// Chosen just now, so they aren't offered twice.
    taken: HashSet<u64>,
    note: Option<SharedString>,
    selected: Option<IndexPath>,
    /// A new question takes the place of the last one, so an old answer never comes in.
    asking: Task<()>,
    is_asking: bool,
}

/// A work item the way Jira shows it in a link or as a parent.
pub fn shown(item: &Facts, names: &Names) -> Value {
    let mut fields = json!({"summary": summary(item).as_str()});
    for field in ["status", "priority", "issuetype"] {
        if let Some(it) = item.first(field) {
            fields[field] = json!({"id": &*it.id, "name": &*it.name});
        }
    }
    if let Some(status) = item.first("status") {
        let category = names.status_category(&status.id);
        fields["status"]["statusCategory"] = json!({"key": category});
    }
    json!({"id": item.id.to_string(), "key": &*item.key, "fields": fields})
}

impl Found {
    fn of(item: &Facts, names: &Names) -> Found {
        Found {
            kind: work_type(item, names),
            key: shown_key(&item.key),
            summary: match item.get("summary") {
                Some(Fact::Text(text)) => text.clone().into(),
                _ => "".into(),
            },
            end: LinkEnd {
                id: item.id,
                shown: shown(item, names),
            },
        }
    }
}

impl ItemPicker {
    /// With `elsewhere`, Jira is asked for a key that isn't in the local copy.
    pub fn list(
        shell: &Shell,
        look: Look,
        elsewhere: Option<Elsewhere>,
        choose: Choose,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<ListState<ItemPicker>> {
        let mut picker = ItemPicker {
            copy: shell.copy.clone(),
            board_area: shell.board_area.clone(),
            site: shell.session().credentials.site.clone(),
            questions: shell.editing.questions.clone(),
            elsewhere,
            look,
            choose,
            query: String::new(),
            found: Vec::new(),
            taken: HashSet::new(),
            note: None,
            selected: None,
            asking: Task::ready(()),
            is_asking: false,
        };
        picker.look(cx);
        cx.new(|cx| ListState::new(picker, window, cx).searchable(true))
    }

    /// Something else can be chosen from now on.
    pub fn starts_again(&mut self, cx: &App) {
        self.taken.clear();
        self.look(cx);
    }

    /// The text to search for, and the key when it is one.
    fn typed(&self) -> (String, Option<String>) {
        match search::read(&self.query, &self.site) {
            Typed::Key(key, _) => (key.clone(), Some(key)),
            _ => (self.query.trim().into(), None),
        }
    }

    fn look(&mut self, cx: &App) {
        let area = self.board_area.read(cx);
        let store = self.copy.store.borrow();
        let (Some((index, names)), Some(store)) = (area.index().zip(area.names()), store.as_ref())
        else {
            return self.found.clear();
        };
        let (text, _) = self.typed();
        let found = (self.look)(&text, index, store, MOST + self.taken.len());
        let found = found.unwrap_or_default().into_iter();
        let found = found.filter(|id| !self.taken.contains(id));
        let found = found.filter_map(|id| Some(Found::of(index.item(id)?, names)));
        self.found = found.take(MOST).collect();
    }

    /// Asks Jira for a key that isn't here.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.note = None;
        self.is_asking = false;
        self.asking = Task::ready(());
        let Some(key) = self.typed().1.filter(|_| self.elsewhere.is_some()) else {
            return;
        };
        let index = self.board_area.read(cx).index();
        if index.is_none_or(|index| index.by_key(&key).is_some()) {
            return;
        }
        self.is_asking = true;
        let questions = self.questions.clone();
        self.asking = cx.spawn_in(window, async move |list, cx| {
            cx.background_executor().timer(REST).await;
            let wanted = key.clone();
            let asking = cx.update(|_, cx| ask(questions, move |it| it.find_key(&wanted), cx));
            let Ok(asking) = asking else { return };
            let answer = asking.await;
            let _ = list.update_in(cx, |list, window, cx| {
                let picker = list.delegate_mut();
                picker.is_asking = false;
                match answer {
                    Ok(Some(id)) => picker.heard(id, key, cx),
                    Ok(None) => picker.note = Some(format!("Jira has no {key}").into()),
                    Err(error) => {
                        let text = format!("{key} isn't on this computer. {}", why(&error));
                        picker.note = Some(text.into());
                    }
                }
                if !picker.found.is_empty() {
                    // So Enter takes it.
                    list.set_selected_index(Some(IndexPath::new(0)), window, cx);
                }
                cx.notify();
            });
        });
    }

    fn heard(&mut self, id: u64, key: String, cx: &App) {
        let area = self.board_area.read(cx);
        // One that moved has another key here.
        let here = area.index().and_then(|index| index.item(id));
        if let Some(key) = here.map(|it| it.key.clone()) {
            let query = std::mem::replace(&mut self.query, key.to_string());
            self.look(cx);
            self.query = query;
            return;
        }
        let can_be = self.elsewhere.as_ref().is_some_and(|it| it(id));
        if self.taken.contains(&id) || !can_be {
            self.note = Some(format!("{key} is there already").into());
        } else {
            self.found.push(Found {
                kind: WorkType::Other,
                key: key.clone().into(),
                summary: "Not in the local copy".into(),
                end: LinkEnd {
                    id,
                    shown: json!({"id": id.to_string(), "key": key, "fields": {}}),
                },
            });
        }
    }
}

impl ListDelegate for ItemPicker {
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
        self.look(cx);
        self.ask(window, cx);
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let found = self.found.get(at.row)?;
        let key = div()
            .flex_shrink_0()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.roles().text_muted)
            .child(found.key.clone());
        let line = h_flex()
            .w_full()
            .relative()
            .min_h_6()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .min_w_0()
            .gap_2()
            .text_sm()
            .child(found.kind.icon(cx).flex_shrink_0())
            .child(key)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name("summary", found.summary.clone())),
            );
        let item = ListItem::new(at).h_8().px_2().rounded(cx.theme().radius);
        Some(item.child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, _: &App) -> Option<SharedString> {
        let found = self.found.get(at.row)?;
        Some(format!("{} {}", found.key, found.summary).into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let text = match (self.is_asking, self.query.trim().is_empty()) {
            // The line below says more.
            _ if self.note.is_some() => "",
            (true, _) => "Asking Jira…",
            (_, true) => "There is nothing to choose",
            _ => "Nothing found",
        };
        let line = div().py_3().px_2().text_sm();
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
        let chosen = self.selected.and_then(|at| self.found.get(at.row));
        let Some(end) = chosen.map(|it| it.end.clone()) else {
            return;
        };
        self.taken.insert(end.id);
        let (choose, list) = (self.choose.clone(), cx.weak_entity());
        window.defer(cx, move |window, cx| {
            choose(end, window, cx);
            // It can still be open, for the next one.
            let _ = list.update(cx, |list, cx| {
                let has_keyboard = list.focus_handle(cx).contains_focused(window, cx);
                list.set_query("", window, cx);
                list.delegate_mut().look(cx);
                if has_keyboard {
                    list.focus(window, cx);
                }
                cx.notify();
            });
        });
    }
}

pub fn draw(list: &Entity<ListState<ItemPicker>>, height: Pixels, cx: &App) -> AnyElement {
    let about = list.read(cx).delegate().note.clone();
    v_flex()
        .child(
            List::new(list)
                .search_placeholder("Search by key, words or link")
                .max_h(height)
                .p_1(),
        )
        .children(about.map(|text| note(text, cx)))
        .into_any_element()
}

/// Of a list in a menu.
pub const LOW: Pixels = px(320.);
