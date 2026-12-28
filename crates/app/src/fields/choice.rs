//! A list to choose one or several values from, for every field that has one.

use std::{collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, IntoElement, SharedString, Task, Window,
    assets::IconName,
    component::{
        ActiveTheme, Icon, IndexPath, h_flex,
        list::{ListDelegate, ListItem, ListState},
    },
    div,
    prelude::*,
    relative,
};
use jirst_core::{
    api::ApiError, ask::Questions, avatars::address_of, board::CardColour, goals::HomeKind,
};
use serde_json::{Value, json};

use crate::{
    agents::{AGENT, is_agent},
    edit::{ask, why},
    shell::thousands,
    theme::ActiveRoles,
    ui::{Priority, SpaceIcon, WorkType, card_colour, enter_bar, name, person, section},
};

/// How long after the last key Jira is asked.
const REST: Duration = Duration::from_millis(250);

/// What is in front of a name.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    Person,
    /// Its picture is in the value.
    Space,
    Priority(Priority),
    WorkType(WorkType),
    Colour(CardColour),
}

impl Look {
    pub fn draw(
        self,
        name: Option<&SharedString>,
        id: Option<&str>,
        cx: &App,
    ) -> Option<AnyElement> {
        Some(match self {
            Look::Plain | Look::Space => return None,
            Look::Person => person(name.cloned(), cx)
                .of(id.map(String::from))
                .into_any_element(),
            Look::Priority(it) => it.icon(cx).into_any_element(),
            Look::WorkType(it) => it.icon(cx).into_any_element(),
            Look::Colour(it) => {
                let square = div().size_3().flex_shrink_0().bg(card_colour(it, cx).1);
                square
                    .rounded(cx.theme().radius_tokens().sm)
                    .into_any_element()
            }
        })
    }
}

/// Something that can be chosen.
#[derive(Clone)]
pub struct Pick {
    pub id: String,
    pub name: SharedString,
    pub detail: Option<SharedString>,
    /// How many work items have it.
    pub count: Option<usize>,
    pub look: Look,
    /// Which heading it's under.
    pub section: usize,
    /// As Jira gives it.
    pub value: Value,
    /// It isn't there yet. Choosing it makes it.
    pub makes: Option<New>,
}

/// A goal or an Atlassian project to make.
#[derive(Clone)]
pub struct New {
    pub name: String,
    /// The id of the type of a goal. `None` for a project.
    pub goal_type: Option<String>,
}

impl New {
    fn word(&self) -> &'static str {
        match self.goal_type {
            Some(_) => HomeKind::Goal,
            None => HomeKind::Project,
        }
        .word_for()
    }
}

impl Pick {
    pub fn new(id: impl Into<String>, name: impl Into<SharedString>, value: Value) -> Pick {
        Pick {
            id: id.into(),
            name: name.into(),
            detail: None,
            count: None,
            look: Look::Plain,
            section: 0,
            value,
            makes: None,
        }
    }

    pub fn label(text: &str) -> Pick {
        Pick::new(text, text.to_string(), json!(text))
    }
}

/// Looks in the local copy.
pub type Search<T> = Rc<dyn Fn(&str, &App) -> Vec<T>>;
pub type Find = Arc<dyn Fn(&dyn Questions, &str) -> Result<Vec<Pick>, ApiError> + Send + Sync>;

/// Where more to choose from is.
#[derive(Clone)]
pub enum Source {
    /// Nowhere.
    Known,
    /// Jira gives all of them at once.
    Once(Find),
    /// Jira looks for what is typed.
    Typed(Find),
    /// The local copy looks for what is typed.
    Copy(Search<Pick>),
}

/// What a list offers.
pub struct Offer {
    /// What "nothing" is called. `None` when there has to be something, or for several.
    pub none: Option<SharedString>,
    /// What is in front of that.
    pub look: Look,
    pub several: bool,
    pub known: Vec<Pick>,
    /// None at all, or one for every section: the list gives them all the height of the first.
    pub headings: &'static [&'static str],
    pub source: Source,
    /// Someone can choose what isn't there yet.
    pub creates: bool,
}

#[derive(Clone)]
enum Row {
    Nothing(SharedString),
    Pick(Pick),
    /// Labels, with a space between them.
    New(String),
}

impl Row {
    fn id(&self) -> &str {
        match self {
            Row::Nothing(_) => "",
            Row::Pick(it) => &it.id,
            Row::New(text) => text,
        }
    }
}

pub struct Picks {
    offer: Offer,
    questions: Option<Arc<dyn Questions>>,
    pub chosen: Vec<Pick>,
    /// Chosen when the list opened. They come first, and stay there.
    first: Vec<Pick>,
    query: String,
    /// What Jira gave.
    heard: Vec<Pick>,
    /// Per heading.
    rows: Vec<Vec<Row>>,
    note: Option<SharedString>,
    selected: Option<IndexPath>,
    /// A new question takes the place of the last one, so an old answer never comes in.
    asking: Task<()>,
    is_asking: bool,
    /// What someone chose to make, until Jira has it.
    making: Option<New>,
    /// The site doesn't have what this looks for, so asking again is no use.
    is_off: bool,
}

impl Picks {
    pub fn new(
        offer: Offer,
        chosen: Vec<Pick>,
        questions: Option<Arc<dyn Questions>>,
        cx: &App,
    ) -> Picks {
        let mut picks = Picks {
            offer,
            questions,
            first: chosen.clone(),
            chosen,
            query: String::new(),
            heard: Vec::new(),
            rows: Vec::new(),
            note: None,
            selected: None,
            asking: Task::ready(()),
            is_asking: false,
            making: None,
            is_off: false,
        };
        picks.look(cx);
        picks
    }

    pub fn is_several(&self) -> bool {
        self.offer.several
    }

    /// What the field says without a value.
    pub fn empty(&self) -> SharedString {
        self.offer.none.clone().unwrap_or("None".into())
    }

    /// What the line below the list says.
    pub fn below(&self) -> Option<SharedString> {
        if let Some(new) = &self.making {
            return Some(format!("Creating the {}…", new.word()).into());
        }
        let has_rows = self.rows.iter().any(|it| !it.is_empty());
        let asking = (self.is_asking && has_rows).then(|| "Asking Jira…".into());
        asking.or(self.note.clone())
    }

    /// Whether someone went to another row than the one that a search selects by itself.
    pub fn has_moved(&self) -> bool {
        self.selected.is_some() && self.selected != self.best_row()
    }

    pub fn creates(&self) -> bool {
        self.offer.creates
    }

    /// The first row that makes something.
    pub fn first_new(&self) -> Option<IndexPath> {
        self.rows.iter().enumerate().find_map(|(section, rows)| {
            let is_new = |row: &Row| matches!(row, Row::Pick(it) if it.makes.is_some());
            let row = rows.iter().position(is_new)?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    /// Whether the site doesn't use Goals.
    pub fn is_off(&self) -> bool {
        self.is_off
    }

    /// What has to be made.
    pub fn making(&self) -> Option<&New> {
        self.making.as_ref()
    }

    /// What came of making it. A new one is chosen at once.
    pub fn made(&mut self, made: Result<Pick, ApiError>) {
        let word = self.making.take().map_or("goal", |new| new.word());
        match made {
            Ok(pick) if self.offer.several => self.chosen.push(pick),
            Ok(pick) => self.chosen = vec![pick],
            Err(ApiError::Offline) => {
                let text =
                    format!("Lost the connection. Search for the {word} before you try again");
                self.note = Some(text.into());
            }
            Err(error) => self.note = Some(why(&error).into()),
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Fills the rows with what fits the text.
    fn look(&mut self, cx: &App) {
        let query = self.query.to_lowercase();
        let fits = |pick: &Pick| {
            let detail = pick.detail.as_deref().unwrap_or_default();
            pick.name.to_lowercase().contains(&query) || detail.to_lowercase().contains(&query)
        };
        let offer = &self.offer;
        let found = match &offer.source {
            Source::Copy(find) => find(&self.query, cx),
            _ => Vec::new(),
        };
        let mut rows = vec![Vec::new(); offer.headings.len().max(1)];
        let mut seen = HashSet::new();
        let mut add = |pick: &Pick| {
            if seen.insert(pick.id.clone()) {
                rows[pick.section].push(Row::Pick(pick.clone()));
            }
        };
        let is_first = offer.several && offer.headings.is_empty();
        // Jira's list of everything says more about them than the work item does.
        let is_once = matches!(offer.source, Source::Once(_));
        let all = || {
            offer
                .known
                .iter()
                .chain(self.heard.iter().filter(|_| is_once))
        };
        let known = |it: &&Pick| all().chain(&found).any(|known| known.id == it.id);
        // Also what can't be chosen any more, such as an archived version. Without a row, nobody
        // could take it away.
        let own = self.first.iter().filter(|it| is_first || !known(it));
        let own = own.chain(self.chosen.iter().filter(|it| !known(it)));
        for pick in own.chain(&offer.known).filter(|it| fits(it)) {
            add(pick);
        }
        found.iter().for_each(&mut add);
        let has_it = self.has(&self.query);
        // Below what we know and above what Jira gives, so it never moves under the pointer.
        if offer.creates && !query.is_empty() && !has_it {
            rows[0].push(Row::New(self.query.clone()));
        }
        // Jira has looked for the text itself, also in what it doesn't tell.
        let is_typed = matches!(offer.source, Source::Typed(_));
        let mut late: Vec<&Pick> = self.heard.iter().collect();
        late.retain(|it| is_typed || fits(it));
        for pick in late {
            if seen.insert(pick.id.clone()) {
                rows[pick.section].push(Row::Pick(pick.clone()));
            }
        }
        // While someone searches, Enter shouldn't empty the field.
        let is_empty = rows.iter().all(Vec::is_empty);
        if let Some(none) = &offer.none
            && (query.is_empty() || is_empty && none.to_lowercase().starts_with(&query))
        {
            rows[0].insert(0, Row::Nothing(none.clone()));
        }
        self.rows = rows;
    }

    /// Whether this label is there already.
    fn has(&self, label: &str) -> bool {
        let known = self.offer.known.iter().chain(&self.chosen);
        known.chain(&self.heard).any(|it| it.id == label)
    }

    /// Asks Jira for more, if it has any.
    pub fn ask(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        if self.is_off {
            return;
        }
        let (find, rest) = match &self.offer.source {
            Source::Once(find) if self.heard.is_empty() && !self.is_asking => {
                (find.clone(), Duration::ZERO)
            }
            Source::Typed(find) if self.query.is_empty() => (find.clone(), Duration::ZERO),
            Source::Typed(find) => (find.clone(), REST),
            _ => return,
        };
        self.is_asking = true;
        let questions = self.questions.clone();
        let query = self.query.clone();
        self.asking = cx.spawn_in(window, async move |list, cx| {
            cx.background_executor().timer(rest).await;
            let asking = cx.update(|_, cx| ask(questions, move |it| find(it, &query), cx));
            let Ok(asking) = asking else { return };
            let answer = asking.await;
            let _ = list.update_in(cx, |list, window, cx| {
                let picks = list.delegate_mut();
                let was = picks.selected.and_then(|at| picks.row(at)).cloned();
                let has_moved = picks.has_moved();
                picks.answered(answer, cx);
                let first = (!picks.query.is_empty())
                    .then(|| picks.best_row())
                    .flatten();
                // The row that was selected can be somewhere else now.
                let at = was.and_then(|it| picks.place(it.id()));
                let at = at.filter(|_| has_moved || picks.exact_row().is_none());
                list.set_selected_index(at.or(first), window, cx);
                cx.notify();
            });
        });
    }

    fn answered(&mut self, answer: Result<Vec<Pick>, ApiError>, cx: &App) {
        self.is_asking = false;
        self.note = match &answer {
            Ok(_) => None,
            Err(ApiError::Offline) => {
                Some("No connection, so this is only what Jirst knows".into())
            }
            Err(error) => Some(why(error).into()),
        };
        self.is_off = self.note.as_ref().is_some_and(|it| {
            HomeKind::ALL
                .iter()
                .any(|kind| kind.not_used() == it.as_ref())
        });
        self.heard = answer.unwrap_or_default();
        // The new label turned out to exist.
        let made = self.query.clone();
        let is_there = self.heard.iter().any(|it| it.id == made);
        let place = self.place(&made);
        self.look(cx);
        if is_there && let Some(place) = place {
            // It stays where the row was, which someone can be about to press.
            let row = Row::Pick(Pick::label(&made));
            self.rows[0].retain(|it| it.id() != made);
            let at = place.row.min(self.rows[0].len());
            self.rows[0].insert(at, row);
        }
    }

    fn row(&self, at: IndexPath) -> Option<&Row> {
        self.rows.get(at.section)?.get(at.row)
    }

    fn place(&self, id: &str) -> Option<IndexPath> {
        self.rows.iter().enumerate().find_map(|(section, rows)| {
            let row = rows.iter().position(|it| it.id() == id)?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    /// The row with just the name that someone typed. "High" is also in "Highest".
    fn exact_row(&self) -> Option<IndexPath> {
        let query = self.query.trim().to_lowercase();
        let is_it = |row: &Row| matches!(row, Row::Pick(it) if it.name.to_lowercase() == query);
        self.rows.iter().enumerate().find_map(|(section, rows)| {
            let row = rows.iter().position(is_it)?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    /// What a search selects by itself.
    fn best_row(&self) -> Option<IndexPath> {
        if let Some(exact) = self.exact_row() {
            return Some(exact);
        }
        // Making something is only for who goes to it.
        let is_there = |row: &Row| !matches!(row, Row::Pick(it) if it.makes.is_some());
        let mut rows = self.rows.iter();
        let section = rows.position(|it| it.first().is_some_and(is_there))?;
        Some(IndexPath::default().section(section))
    }

    /// Where the value is that the field has now.
    fn current(&self) -> Option<IndexPath> {
        self.place(self.chosen.first().map_or("", |it| &it.id))
    }

    /// What is selected while nobody searches. Of several nothing: the check marks say which, and
    /// Enter alone then changes nothing.
    pub fn at_rest(&self) -> Option<IndexPath> {
        self.current().filter(|_| !self.offer.several)
    }

    /// Chooses what is selected. One of several goes off again the second time.
    fn choose(&mut self) {
        match self.selected.and_then(|at| self.row(at)).cloned() {
            None => {}
            Some(Row::Nothing(_)) => self.chosen.clear(),
            Some(Row::New(text)) => self.add_labels(&text),
            Some(Row::Pick(pick)) if pick.makes.is_some() => {
                // Twice would make two.
                self.making = self.making.take().or(pick.makes);
            }
            Some(Row::Pick(pick)) if self.offer.several => {
                match self.chosen.iter().position(|it| it.id == pick.id) {
                    Some(at) => drop(self.chosen.remove(at)),
                    None => self.chosen.push(pick),
                }
            }
            Some(Row::Pick(pick)) => self.chosen = vec![pick],
        }
    }

    /// Jira allows no space in a label, so each word is one.
    pub fn add_labels(&mut self, text: &str) {
        for label in text.split_whitespace() {
            if !self.is_chosen(label) {
                self.chosen.push(Pick::label(label));
            }
        }
    }

    fn is_chosen(&self, id: &str) -> bool {
        self.chosen.iter().any(|it| it.id == id)
    }

    /// That it's an agent. The email address of a person only when someone else in the list has the
    /// same name.
    fn detail(&self, pick: &Pick, cx: &App) -> Option<SharedString> {
        if pick.look == Look::Person && is_agent(&pick.id, cx) {
            return Some(AGENT.into());
        }
        let is_double = || {
            let picks = self.rows.iter().flatten().filter_map(|row| match row {
                Row::Pick(it) => Some(it),
                _ => None,
            });
            picks.filter(|it| it.name == pick.name).count() > 1
        };
        let detail = pick.detail.clone();
        detail.filter(|_| pick.look != Look::Person || is_double())
    }

    fn text(&self, row: &Row) -> SharedString {
        match row {
            Row::Nothing(name) => name.clone(),
            Row::Pick(it) => it.name.clone(),
            Row::New(text) => {
                let words: Vec<_> = text.split_whitespace().collect();
                let what = if words.len() > 1 { "labels" } else { "label" };
                let words: Vec<_> = words.iter().map(|it| format!("\"{it}\"")).collect();
                format!("Create {what} {}", words.join(", ")).into()
            }
        }
    }

    fn is_on(&self, row: &Row) -> bool {
        match row {
            Row::Nothing(_) => self.chosen.is_empty(),
            Row::Pick(it) => self.is_chosen(&it.id),
            Row::New(_) => false,
        }
    }
}

impl ListDelegate for Picks {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.rows.get(section).map_or(0, Vec::len)
    }

    fn render_section_header(
        &mut self,
        at: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let heading = self.offer.headings.get(at)?;
        Some(section(*heading, cx).px_2().pt_2().pb_1())
    }

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.into();
        if matches!(self.offer.source, Source::Typed(_)) {
            self.heard.clear();
        }
        self.look(cx);
        self.ask(window, cx);
        // The list selects its first row after this. That can be "None", and Enter or Tab would
        // then empty the field.
        cx.defer_in(window, |list, window, cx| {
            let picks = list.delegate();
            let at = match picks.query.is_empty() {
                true => picks.at_rest(),
                false => picks.best_row(),
            };
            list.set_selected_index(at, window, cx);
            cx.notify();
        });
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let row = self.row(at)?;
        let text = self.text(row);
        let plus = || {
            let icon = Icon::new(IconName::Plus).size_3p5();
            icon.text_color(cx.roles().text_muted).into_any_element()
        };
        let (look, detail) = match row {
            Row::Pick(it) if it.makes.is_some() => (Some(plus()), None),
            Row::Pick(it) => {
                // An empty field has no id, and nobody's picture.
                let who = (!it.id.is_empty()).then_some(&it.name);
                let look = match it.look {
                    Look::Space => {
                        let (name, address) = (it.name.clone(), address_of(&it.value));
                        let address = address.map(Into::into);
                        Some(SpaceIcon { name, address }.into_any_element())
                    }
                    look => look.draw(who, Some(&it.id), cx),
                };
                (look, self.detail(it, cx))
            }
            Row::New(_) => (Some(plus()), None),
            Row::Nothing(_) => (self.offer.look.draw(None, None, cx), None),
        };
        let count = match row {
            Row::Pick(it) => it.count,
            _ => None,
        };
        let line = h_flex()
            .relative()
            .w_full()
            .min_w_0()
            .min_h_6()
            .gap_2()
            .text_sm()
            .when(self.selected == Some(at), |line| line.child(enter_bar(cx)))
            .children(look)
            .child(div().min_w_0().child(name("name", text)))
            .children(detail.map(|detail_text| {
                // A long name leaves room for it.
                let detail = div().flex_grow(1.).flex_shrink_0().max_w(relative(0.5));
                let detail = detail.child(name("detail", detail_text));
                detail.text_xs().text_color(cx.roles().text_muted)
            }))
            .children(count.map(|count| {
                let count = div()
                    .ml_auto()
                    .flex_shrink_0()
                    .child(thousands(count as u64));
                count.text_xs().text_color(cx.roles().text_muted)
            }))
            // The one of `ListItem` goes off the row after a long name.
            .child(
                div()
                    .w_4()
                    .flex_shrink_0()
                    .when(count.is_none(), |check| check.ml_auto())
                    .when(self.is_on(row), |check| {
                        let icon = Icon::new(IconName::Check).size_4();
                        check.child(icon.text_color(cx.roles().text_muted))
                    }),
            );
        let item = ListItem::new(at).h_8().px_2().rounded(cx.theme().radius);
        let item = item.confirmed(self.is_on(row));
        Some(item.child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, cx: &App) -> Option<SharedString> {
        let row = self.row(at)?;
        let mut label = self.text(row).to_string();
        if let Row::Pick(it) = row
            && let Some(detail) = self.detail(it, cx)
        {
            label += &format!(", {detail}");
        }
        if self.is_on(row) {
            label += ", chosen";
        }
        Some(label.into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        if self.is_off {
            // The line below the list says why.
            return div();
        }
        let text = match self.is_asking {
            true => "Asking Jira…",
            false if self.offer.creates && self.query.is_empty() => "Type a label",
            false => "Nothing found",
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
        self.choose();
        // A click takes the keyboard out of the search, and the list stays open for the next one.
        if self.offer.several && !window.last_input_was_keyboard() {
            cx.defer_in(window, |list, window, cx| list.focus(window, cx));
        }
    }
}

impl Picks {
    /// The keyboard chooses what is selected.
    pub fn take(&mut self) -> bool {
        let is_there = self.selected.and_then(|at| self.row(at)).is_some();
        self.choose();
        is_there
    }

    /// Leaving chooses what is selected too, but never takes away one of several.
    pub fn take_new(&mut self) {
        let row = self.selected.and_then(|at| self.row(at));
        let makes = matches!(row, Some(Row::Pick(it)) if it.makes.is_some());
        if !makes && row.is_some_and(|row| !self.is_on(row)) {
            self.choose();
        }
    }

    /// Starts again with what is chosen now on top.
    pub fn reopen(&mut self, cx: &App) {
        self.first = self.chosen.clone();
        self.query.clear();
        self.look(cx);
    }
}
