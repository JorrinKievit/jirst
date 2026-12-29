//! Making a work item on the board itself: below the last card of a column, or between two cards.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Role, SharedString, Subscription,
    Task, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    deferred, div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, FormField, SprintChoice},
    backlog::ListKind,
    board::{Backlog, BoardKind, BoardSettings, Card, Column, Sprint, Swimlanes},
    edits::{self, Change, NewItem, Person, StatusRef, Step, Transition, new_id},
    facts::{Facts, Named},
    forms::{Form, Purpose},
    jql::{self, Names, quote},
    model::RefKind,
    query::Test,
    store::{Store, StoreError},
};
use serde_json::{Map, Value, json};

use super::{BoardArea, BoardEvent, card, moves::cell};
use crate::{
    create::{Start, first_status, form_here, is_apart, last_type},
    shell::Shell,
    theme::{ActiveRoles, raised_shadow},
    ui::{too_long, wrong},
};

/// How long the pointer rests between two cards before the "+" comes.
const REST_BETWEEN: Duration = Duration::from_millis(300);
/// The room between two cards.
const GAP: f32 = 6.;
/// Of the "+" between two cards.
const PLUS: f32 = 20.;
/// Of the row below the last card.
pub(super) const ROW: f32 = 32.;
/// A status, and whether that is another one than a new work item starts in.
type Goes = (StatusRef, bool);

/// How many work items are asked where a new one could go.
const SAMPLES: usize = 200;

/// Where on the board someone makes a work item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    /// On the backlog, and then without a lane.
    pub(super) list: Option<ListKind>,
    /// The id of the swimlane. Empty without swimlanes.
    lane: String,
    /// The name of the column or list.
    column: String,
    /// The card it comes above. Without one it goes to the end.
    pub(super) before: Option<u64>,
}

impl Spot {
    pub(super) fn in_list(list: ListKind, name: String, before: Option<u64>) -> Spot {
        Spot {
            list: Some(list),
            lane: String::new(),
            column: name,
            before,
        }
    }
}

/// What someone typed there.
#[derive(Clone)]
pub struct NewCard {
    spot: Spot,
    space: String,
    /// `None` when Jirst doesn't know which there are.
    work_type: Option<Named>,
    summary: String,
}

/// The open field on the board. There is one.
pub(super) struct Adding {
    pub spot: Spot,
    summary: Entity<InputState>,
    space: String,
    types: Vec<Named>,
    /// The id.
    work_type: String,
    /// It has to come into view when it is drawn.
    to_view: Rc<Cell<bool>>,
    _typing: Subscription,
}

impl Adding {
    /// Jira gave a new work item its real id, and this can be next to it or in its lane.
    pub fn is_real(&mut self, was: u64, id: u64) {
        if self.spot.before == Some(was) {
            self.spot.before = Some(id);
        }
        // ponytail: until the board is worked out again, about 100 ms, no lane has this id, and
        // Enter makes one without the epic. Rename the lanes too when that turns out to happen.
        if self.spot.lane == was.to_string() {
            self.spot.lane = id.to_string();
        }
    }
}

/// What the board knows about making work items on it.
#[derive(Default)]
pub(super) struct Creating {
    /// The spaces of this board where this person can.
    pub spaces: Vec<Named>,
    pub adding: Option<Adding>,
    /// The card that the pointer rests above.
    plus: Option<u64>,
    /// Someone uses the keyboard on the board.
    pub by_key: bool,
    resting: Option<Task<()>>,
}

/// Of these spaces, the ones where this person may create something, as far as we know.
pub(super) fn spaces_to_create(store: &Store, spaces: &[String]) -> Result<Vec<Named>, StoreError> {
    let all = store.references(RefKind::Space)?;
    let mut found = Vec::new();
    for space in all.iter().filter(|it| spaces.contains(&it.id)) {
        if store.may(&space.id)?.is_none_or(|may| may.create) {
            found.push(Named {
                id: space.id.as_str().into(),
                name: space.name.as_str().into(),
            });
        }
    }
    Ok(found)
}

/// The status a new work item gets to be in this column, and whether that is another one than it
/// starts in. `None` when it can't go there. `seen` are the moves of others from where it starts.
fn status_in(column: &Column, form: &Form, seen: &[Vec<Transition>]) -> Option<(StatusRef, bool)> {
    let first = first_status(&form.statuses)?;
    if column.statuses.contains(&first.id) {
        return Some((first.clone(), false));
    }
    let goes = |status: &String| {
        let mut all = seen.iter().flatten();
        all.any(|it| it.to.id == *status && !it.looped && !it.has_form)
    };
    let mut statuses = column.statuses.iter();
    let status = statuses.find_map(|id| {
        let status = form.statuses.iter().find(|it| it.id == *id)?;
        (seen.is_empty() || goes(id)).then_some(status)
    });
    status.map(|it| (it.clone(), true))
}

/// A work item as the parent of another one.
fn parent_json(it: &Facts) -> Value {
    let kind = it.first("issuetype").map(|it| &*it.id);
    let shown = json!({"summary": card::summary(it).as_str(), "issuetype": {"id": kind}});
    json!({"id": it.id.to_string(), "key": it.key, "fields": shown})
}

/// A sprint as the value of its field.
fn sprint_json(sprint: &Sprint, settings: &BoardSettings) -> Value {
    let sprint = SprintChoice {
        id: sprint.id,
        name: sprint.name.clone(),
        active: sprint.active,
        board: String::new(),
        board_id: match sprint.board {
            0 => settings.id.parse().unwrap_or_default(),
            board => board,
        },
    };
    sprint.json()
}

/// The statuses that a new work item can have in a list of the backlog. Without any it keeps the
/// one it starts in.
fn column_of(settings: &BoardSettings, list: ListKind, name: &str) -> Column {
    let statuses = match (list, &settings.backlog) {
        (ListKind::Backlog, Backlog::Statuses(statuses)) => statuses.clone(),
        (ListKind::Column, _) => {
            let first = settings.columns.first();
            first.map(|it| it.statuses.clone()).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    Column {
        name: name.into(),
        statuses,
        min: None,
        max: None,
    }
}

/// What a new work item needs to match the filters of a board, and this query before those.
fn fill_in(
    query: Option<&String>,
    settings: &BoardSettings,
    names: &Names,
    form: &[FormField],
    me: &Person,
    fields: &mut Map<String, Value>,
) {
    let queries = query.into_iter().chain(&settings.filter);
    for query in queries.chain(&settings.sub_filter) {
        let Ok(query) = jql::parse(query) else {
            continue;
        };
        for (field, value) in jql::fill_in(&query, names, form, me) {
            fields.entry(field).or_insert(value);
        }
    }
}

impl BoardArea {
    /// What a new epic needs to be on this board.
    pub(crate) fn wanted_by_filter(
        &self,
        space: &str,
        kind: Option<&Named>,
        me: &Person,
    ) -> Map<String, Value> {
        let mut fields = Map::new();
        let store = self.copy.store.borrow();
        let form = kind.zip(store.as_ref()).and_then(|(kind, store)| {
            let form = store.form(space, &kind.id, Purpose::Create);
            form.ok()?
        });
        let settings = self.open.as_ref().and_then(|open| open.settings.as_ref());
        if let (Some(form), Some(settings), Some(names)) = (form, settings, &self.names) {
            fill_in(None, settings, names, &form.fields, me, &mut fields);
        }
        fields
    }

    /// What a new work item needs to be in this list, and to match the filters on one parent and
    /// one version.
    fn start_in_list(&self, list: ListKind, space: &str, fields: &mut Map<String, Value>) {
        let (Some(open), Some(names)) = (&self.open, &self.names) else {
            return;
        };
        let Some(settings) = &open.settings else {
            return;
        };
        if let Some(field) = names.sprint_field() {
            // The filter of a board can say another one.
            fields.remove(field);
            let sprint = open.sprint(list);
            fields.extend(sprint.map(|it| (field.to_string(), sprint_json(it, settings))));
        }
        let filters = &open.view.filters;
        if let [Some(parent)] = filters.parents.as_slice()
            && let Some(parent) = parent
                .parse()
                .ok()
                .and_then(|id| self.index.as_ref()?.item(id))
        {
            fields.insert("parent".into(), parent_json(parent));
        }
        let version = filters.more.iter().find(|it| it.field == "fixVersions");
        if let Some(Test::Any(choices)) = version.map(|it| &it.test)
            && let [Some(version)] = choices.as_slice()
            && let [id] = version.ids.as_slice()
            // On a board with several spaces it can be a version of another one.
            && names.versions_of(space).any(|(it, _)| *it == **id)
        {
            let version = json!([{"id": &**id, "name": version.name}]);
            fields.insert("fixVersions".into(), version);
        }
    }

    /// On a team-managed board without sprints, a work item is on the board or in the backlog.
    fn on_board(&self, spot: &Spot) -> Option<Step> {
        let settings = self.open.as_ref()?.settings.as_ref()?;
        let is_team = matches!(settings.kind, BoardKind::Team { .. });
        if !is_team || settings.kind.has_sprints() {
            return None;
        }
        let on = match spot.list? {
            ListKind::Board => true,
            ListKind::Backlog => false,
            _ => return None,
        };
        let change = Change::OnBoard {
            board: settings.id.clone(),
            on,
        };
        Some(Step {
            item: 0,
            change,
            after: Vec::new(),
        })
    }

    /// The status that a new work item gets to be in this list, and whether that is another one
    /// than it starts in. With it the step that keeps it there.
    pub(crate) fn status_in_list(
        &self,
        list: ListKind,
        space: &str,
        kind: &str,
        form: &Form,
    ) -> (Option<(StatusRef, bool)>, Option<Step>) {
        let first = first_status(&form.statuses);
        let settings = self.open.as_ref().and_then(|open| open.settings.as_ref());
        let status = settings.zip(first).and_then(|(settings, first)| {
            let seen = self.moves_of_others(space, kind, &first.id);
            status_in(&column_of(settings, list, ""), form, &seen)
        });
        let status = status.or_else(|| Some((first?.clone(), false)));
        let on_board = self.on_board(&Spot::in_list(list, String::new(), None));
        (status, on_board)
    }

    /// The open board and the field of the estimates on its backlog.
    pub(crate) fn estimate_on_page(&self) -> Option<(String, String)> {
        let field = self.page()?.estimate.clone()?;
        Some((self.open.as_ref()?.id.clone(), field))
    }

    /// The sprint of this list, as the value of its field.
    pub(crate) fn sprint_of_list(&self, list: ListKind) -> Option<Value> {
        let open = self.open.as_ref()?;
        Some(sprint_json(open.sprint(list)?, open.settings.as_ref()?))
    }

    fn lane_at(&self, id: &str) -> Option<usize> {
        self.board()?.lanes.iter().position(|it| it.id == id)
    }

    fn column_at(&self, name: &str) -> Option<usize> {
        let mut columns = self.board()?.columns.iter();
        columns.position(|it| it.name == name)
    }

    fn spot(&self, lane: usize, column: usize, before: Option<u64>) -> Option<Spot> {
        let board = self.board()?;
        Some(Spot {
            list: None,
            // A board without cards has no lanes.
            lane: board
                .lanes
                .get(lane)
                .map(|it| it.id.clone())
                .unwrap_or_default(),
            column: board.columns.get(column)?.name.clone(),
            before,
        })
    }

    /// Whether what someone makes in this lane is a sub-task of the work item it is about.
    fn makes_subtasks(&self, lane: &str) -> bool {
        let by = self.open.as_ref().map(|open| open.view.swimlanes);
        by == Some(Swimlanes::Stories) && !lane.is_empty()
    }

    /// The spaces to choose from here.
    fn spaces_at(&self, lane: &str) -> Vec<Named> {
        let mut all = self.creating.spaces.clone();
        let by = self.open.as_ref().map(|open| open.view.swimlanes);
        if by == Some(Swimlanes::Space) && !lane.is_empty() {
            all.retain(|it| *it.id == *lane);
        }
        if self.makes_subtasks(lane)
            && let Some(own) = self.lane_at(lane).and_then(|at| self.space_of_lane(at))
        {
            all.retain(|it| it.id == own.id);
        }
        all
    }

    fn space_of_lane(&self, lane: usize) -> Option<&Named> {
        let item = self.board()?.lanes.get(lane)?.item?;
        self.index.as_ref()?.item(item)?.first("project")
    }

    /// The space of the card above, because that is most often the right one.
    fn space_near(&self, spot: &Spot) -> Option<&Named> {
        if let Some(kind) = spot.list {
            let mut lists = self.page()?.lists.iter();
            let list = lists.find(|it| it.kind == kind)?;
            let near = spot.before.or_else(|| Some(list.rows.last()?.id))?;
            return self.index.as_ref()?.item(near)?.first("project");
        }
        let (lane, column) = (self.lane_at(&spot.lane)?, self.column_at(&spot.column)?);
        let cards = cell(self.board()?, lane, column);
        let near = spot.before.or_else(|| Some(cards.last()?.id))?;
        self.index.as_ref()?.item(near)?.first("project")
    }

    /// The work types to choose from, and the one that was used last. `None` when Jirst doesn't
    /// know them.
    fn types_at(&self, space: &str, lane: &str) -> Option<(Vec<Named>, String)> {
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let mut types = store.create_types(space).ok()??;
        let subtasks = self.makes_subtasks(lane);
        let names = self.names.as_ref()?;
        let by = self.open.as_ref().map(|open| open.view.swimlanes);
        // On the backlog a new one gets the parent that someone filters on.
        let in_parent = self.page().and(self.open.as_ref());
        let in_parent = in_parent.map(|open| open.view.filters.parents.as_slice());
        let in_epic =
            by == Some(Swimlanes::Epic) && !lane.is_empty() || matches!(in_parent, Some([Some(_)]));
        types.retain(|it| {
            let kind = names.work_type(&it.id);
            // An epic isn't in another one.
            kind.is_some_and(|it| it.is_subtask) == subtasks
                && !(in_epic && kind.is_some_and(|it| it.is_epic))
        });
        let last = store.setting(&last_type(space)).ok().flatten();
        let last = last.filter(|last| types.iter().any(|it| *it.id == **last));
        let first = last.or_else(|| Some(types.first()?.id.to_string()))?;
        Some((types, first))
    }

    /// Whether this board has this space, and this person can create something there.
    pub(crate) fn can_create_in(&self, space: &str) -> bool {
        self.creating.spaces.iter().any(|it| *it.id == *space)
    }

    /// Whether this is the open board.
    pub(crate) fn has_open(&self, board: &str) -> bool {
        self.open.as_ref().is_some_and(|open| open.id == board)
    }

    /// Where on the backlog the dialog makes one: below the chosen row, or at the top of the
    /// backlog without one, and then in the space `home`.
    fn spot_of_dialog(&self, home: Option<String>) -> Option<(NewCard, Option<edits::Place>)> {
        let page = self.page()?;
        let chosen = self.open.as_ref()?.selection.last();
        let chosen = chosen.and_then(|id| {
            let mut rows = page
                .lists
                .iter()
                .flat_map(|list| list.rows.iter().map(move |row| (list, row)));
            // A sub-task is with its parent.
            let (list, row) = rows.find(|(_, it)| it.id == id || it.subtasks.contains(&id))?;
            Some((list, Some(row.id), edits::Place::After as fn(u64) -> _))
        });
        let of_chosen = chosen.and_then(|(_, row, _)| {
            let project = self.index.as_ref()?.item(row?)?.first("project")?;
            Some(project.id.to_string())
        });
        let (list, near, place) = chosen.or_else(|| {
            let list = page.lists.iter().find(|it| it.kind == ListKind::Backlog)?;
            let first = list.rows.first().map(|it| it.id);
            Some((list, first, edits::Place::Before as fn(u64) -> _))
        })?;
        let mut spaces = of_chosen.into_iter().chain(home);
        let space = spaces.find(|it| self.can_create_in(it));
        let space = space.or_else(|| Some(self.creating.spaces.first()?.id.to_string()))?;
        let work_type = self.types_at(&space, "").and_then(|(types, last)| {
            let mut types = types.into_iter();
            types.find(|it| *it.id == *last)
        });
        let new = NewCard {
            spot: Spot::in_list(list.kind, list.name.clone(), None),
            space,
            work_type,
            summary: String::new(),
        };
        // Without an order of its own, the filter decides where it goes.
        Some((new, near.filter(|_| page.is_ranked).map(place)))
    }

    /// Opens the field there. What is typed already goes along.
    pub(super) fn start_new(&mut self, spot: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.creating.plus = None;
        let spaces = self.spaces_at(&spot.lane);
        let near = self.space_near(&spot).map(|it| it.id.clone());
        let near = near.filter(|near| spaces.iter().any(|it| it.id == *near));
        let Some(space) = near.or_else(|| Some(spaces.first()?.id.clone())) else {
            return;
        };
        let Some((types, work_type)) = self.types_at(&space, &spot.lane) else {
            // The dialog asks Jira.
            return cx.emit(BoardEvent::Create(NewCard {
                spot,
                space: space.to_string(),
                work_type: None,
                summary: self.new_summary(cx).unwrap_or_default(),
            }));
        };
        let summary = match self.creating.adding.take() {
            Some(adding) => adding.summary,
            None => {
                let hint = "What needs to be done?";
                cx.new(|cx| InputState::new(window, cx).placeholder(hint))
            }
        };
        let typing = cx.subscribe(&summary, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.send_new(cx),
            // It can be too long now.
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        summary.focus_handle(cx).focus(window, cx);
        self.creating.adding = Some(Adding {
            spot,
            summary,
            space: space.to_string(),
            types,
            work_type,
            to_view: Rc::new(Cell::new(true)),
            _typing: typing,
        });
        self.lay_out_backlog();
        cx.notify();
    }

    /// Opens the field in "To do", above a card or at the end.
    #[cfg(test)]
    pub(crate) fn type_at(
        &mut self,
        lane: &str,
        before: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (lane, column) = (lane.into(), "To do".into());
        let spot = Spot {
            list: None,
            lane,
            column,
            before,
        };
        self.start_new(spot, window, cx);
    }

    pub(super) fn close_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating.adding.take().is_some() {
            self.lay_out_backlog();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// What is typed on the board now.
    pub(crate) fn new_summary(&self, cx: &App) -> Option<String> {
        let adding = self.creating.adding.as_ref()?;
        Some(adding.summary.read(cx).value().to_string())
    }

    fn send_new(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &self.creating.adding else {
            return;
        };
        let summary = adding.summary.read(cx).value().trim().to_string();
        if summary.is_empty() {
            return;
        }
        let mut types = adding.types.iter();
        cx.emit(BoardEvent::Create(NewCard {
            spot: adding.spot.clone(),
            space: adding.space.clone(),
            work_type: types.find(|it| *it.id == *adding.work_type).cloned(),
            summary,
        }));
    }

    /// It is made, so there is room for the next one.
    fn new_is_made(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(adding) = &self.creating.adding {
            let clear = |it: &mut InputState, cx: &mut Context<InputState>| {
                it.set_value("", window, cx);
            };
            adding.summary.update(cx, clear);
            adding.to_view.set(true);
            cx.notify();
        }
    }

    /// Whether the field is open here. When the card it was above is gone, it is at the end.
    fn is_adding(&self, lane: usize, column: usize, before: Option<u64>) -> bool {
        let Some(adding) = &self.creating.adding else {
            return false;
        };
        let spot = &adding.spot;
        let is_here = self.lane_at(&spot.lane).unwrap_or_default() == lane
            && self.column_at(&spot.column) == Some(column);
        let is_there = |id: &u64| {
            let board = self.board();
            board.is_some_and(|it| cell(it, lane, column).iter().any(|card| card.id == *id))
        };
        is_here && spot.before.filter(is_there) == before
    }

    /// What is below the last card. In a swimlane the button shows when the pointer is in `group`.
    pub(super) fn new_row(
        &self,
        lane: usize,
        column: usize,
        group: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.creating.spaces.is_empty() {
            return div().into_any_element();
        }
        if self.is_adding(lane, column, None) {
            return self.new_form(cx).unwrap_or(div().into_any_element());
        }
        let Some(spot) = self.spot(lane, column, None) else {
            return div().into_any_element();
        };
        if self.spaces_at(&spot.lane).is_empty() {
            return div().into_any_element();
        }
        let muted = cx.roles().text_muted;
        let lane = self.board().and_then(|it| it.lanes.get(lane));
        // With the keyboard, the lane of the selected card shows them all.
        let selected = self.open.as_ref().and_then(|open| open.selection.last());
        let is_here = |card: &Card| {
            let mut below = card.subtasks.iter();
            Some(card.id) == selected || below.any(|it| Some(*it) == selected)
        };
        let shows = self.creating.by_key
            && lane.is_some_and(|lane| lane.cells.iter().flatten().any(is_here));
        let lane = lane.filter(|_| group.is_some());
        let label = match lane {
            Some(lane) => format!("Create a work item in {}, {}", spot.column, lane.title),
            None => format!("Create a work item in {}", spot.column),
        };
        let button = Button::new("new-card")
            .ghost()
            .w_full()
            .h(px(ROW))
            .px_2()
            .accessibility_label(label)
            .child(
                // The kit centres what is in a button.
                h_flex()
                    .w_full()
                    .gap_1p5()
                    .text_color(muted)
                    .child(Icon::new(IconName::Plus).size_3p5())
                    .child("Create"),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_new(spot.clone(), window, cx);
            }));
        let row = div().id(("new-in", column)).child(button);
        let row = row.when_some(group.filter(|_| !shows), |row, group| {
            row.invisible().group_hover(group, |row| row.visible())
        });
        row.into_any_element()
    }

    /// Between a card and the next one: a "+" when the pointer rests there, or the field.
    pub(super) fn new_between(
        &self,
        lane: usize,
        column: usize,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let board = self.board()?;
        let next = cell(board, lane, column).get(at + 1)?.id;
        if self.is_adding(lane, column, Some(next)) {
            return Some(
                div()
                    .pb(px(GAP))
                    .child(self.new_form(cx)?)
                    .into_any_element(),
            );
        }
        // Without an order of its own, the filter decides where the new one goes.
        if !board.is_ranked || self.creating.spaces.is_empty() || self.is_dragging() {
            return None;
        }
        let spot = self.spot(lane, column, Some(next))?;
        if self.spaces_at(&spot.lane).is_empty() {
            return None;
        }
        self.plus(next, spot, false, cx)
    }

    /// The line with a "+" between two of them, for the room that it is drawn in. It is at the top
    /// of that with `is_above`, and otherwise at the bottom.
    pub(super) fn plus(
        &self,
        next: u64,
        spot: Spot,
        is_above: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shows = self.creating.plus == Some(next);
        let strip = div()
            .id(("between", next))
            .absolute()
            .left_0()
            .right_0()
            .on_hover(cx.listener(move |this, inside, _, cx| this.rest_above(next, *inside, cx)));
        if !shows {
            let strip = match is_above {
                true => strip.top_0(),
                false => strip.bottom_0(),
            };
            return Some(strip.h(px(GAP)).into_any_element());
        }
        let roles = cx.roles();
        let line = || {
            div()
                .flex_1()
                .h(px(2.))
                .rounded_full()
                .bg(roles.accent_text)
        };
        let plus = div()
            .size(px(PLUS))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(roles.accent)
            .text_color(roles.on_accent)
            .child(Icon::new(IconName::Plus).size_3p5());
        let strip = strip
            .role(Role::Button)
            .aria_label("Create a work item here")
            .tooltip(|window, cx| Tooltip::new("Create a work item here").build(window, cx))
            .test_support()
            .occlude()
            .cursor_pointer()
            .map(|strip| match is_above {
                true => strip.top(px(-PLUS / 2.)),
                false => strip.bottom(px((GAP - PLUS) / 2.)),
            })
            .h(px(PLUS))
            .flex()
            .items_center()
            .child(line())
            .child(plus)
            .child(line())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_new(spot.clone(), window, cx);
            }));
        // Over the next card, which is drawn later.
        Some(deferred(strip).into_any_element())
    }

    /// The "+" goes when the pointer has something else to do.
    pub(super) fn hide_plus(&mut self) {
        self.creating.plus = None;
        self.creating.resting = None;
    }

    fn rest_above(&mut self, card: u64, inside: bool, cx: &mut Context<Self>) {
        self.creating.resting = None;
        if !inside {
            if self.creating.plus.take_if(|it| *it == card).is_some() {
                cx.notify();
            }
            return;
        }
        if self.creating.plus == Some(card) {
            return;
        }
        self.creating.resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST_BETWEEN).await;
            let _ = this.update(cx, |this, cx| {
                this.creating.plus = Some(card);
                cx.notify();
            });
        }));
    }

    pub(super) fn new_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let adding = self.creating.adding.as_ref()?;
        let names = self.names.as_ref()?;
        let spaces = self.spaces_at(&adding.spot.lane);
        let area = cx.entity();
        // A choice, and then back to typing.
        let choose = move |act: fn(&mut BoardArea, &str), id: String| {
            let area = area.clone();
            move |_: &_, window: &mut Window, cx: &mut App| {
                area.update(cx, |this, cx| {
                    act(this, &id);
                    if let Some(adding) = &this.creating.adding {
                        adding.summary.focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                });
            }
        };
        let list = |id: &'static str, what: &str, all: Vec<(Named, Option<Icon>)>, now: &str| {
            let chosen = all.iter().find(|(it, _)| *it.id == *now);
            let name = chosen.map_or(String::new(), |(it, _)| it.name.to_string());
            let icon = chosen.and_then(|(_, icon)| icon.clone());
            let button = Button::new(id)
                .ghost()
                .small()
                .min_w_0()
                .flex_shrink(1.)
                .dropdown_caret(true)
                .accessibility_label(format!("{what}: {name}"))
                .children(icon)
                .child(div().min_w_0().truncate().child(name));
            (button, all, now.to_string())
        };
        let types = adding.types.iter().map(|it| {
            let icon = card::work_type_of(&it.id, names).icon(cx);
            (it.clone(), Some(icon))
        });
        let set_type: fn(&mut BoardArea, &str) = |this, id| {
            if let Some(adding) = &mut this.creating.adding {
                adding.work_type = id.into();
            }
        };
        let set_space: fn(&mut BoardArea, &str) = |this, id| this.new_goes_to(id);
        let lists = [
            Some((
                list("new-type", "Work type", types.collect(), &adding.work_type),
                set_type,
            )),
            (spaces.len() > 1).then(|| {
                let spaces = spaces.into_iter().map(|it| (it, None)).collect();
                (list("new-space", "Space", spaces, &adding.space), set_space)
            }),
        ];
        let lists = lists
            .into_iter()
            .flatten()
            .map(|((button, all, now), act)| {
                let choose = choose.clone();
                button.dropdown_menu(move |menu, _, _| {
                    all.iter().fold(menu, |menu, (it, _)| {
                        let item = PopupMenuItem::new(it.name.to_string()).checked(*it.id == *now);
                        menu.item(item.on_click(choose(act, it.id.to_string())))
                    })
                })
            });
        let lists: Vec<_> = lists.collect();
        let input = Input::new(&adding.summary)
            .id("new-summary")
            .w_full()
            .aria_label("Summary");
        let too_long = too_long(&adding.summary.read(cx).value(), cx);
        let input = match too_long {
            // The keyboard is in it for as long as it is open.
            Some(_) => wrong(input, true, cx).w_full().into_any_element(),
            None => input.into_any_element(),
        };
        let foot = h_flex()
            .gap_1()
            .children(lists)
            .child(div().flex_1())
            .children(too_long)
            .child(
                Button::new("close-new")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip("Close")
                    .accessibility_label("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close_new(window, cx))),
            )
            .child(
                Button::new("add-new")
                    .small()
                    .icon(IconName::Check)
                    .tooltip("Create")
                    .accessibility_label("Create")
                    .on_click(cx.listener(|this, _, _, cx| this.send_new(cx))),
            );
        let (to_view, area) = (adding.to_view.clone(), cx.weak_entity());
        let form = v_flex()
            .id("new-card-form")
            .role(Role::Form)
            .aria_label(format!("New work item in {}", adding.spot.column))
            .test_support()
            // A row of a list is as wide as what is in it.
            .w_full()
            .p_1p5()
            .gap_1p5()
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .shadow(raised_shadow(cx))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_new(window, cx);
            }))
            .child(input)
            .child(foot)
            .on_prepaint(move |bounds, window, _| {
                if to_view.replace(false) {
                    let area = area.clone();
                    // The list is busy now.
                    window.on_next_frame(move |_, cx| {
                        let _ = area.update(cx, |this, cx| {
                            this.scroll_to_new(f32::from(bounds.bottom()), cx);
                        });
                    });
                }
            });
        Some(form.into_any_element())
    }

    /// Scrolls until the field, which ends at `bottom`, is on the screen.
    fn scroll_to_new(&self, bottom: f32, cx: &mut Context<Self>) {
        let (Some(open), Some(adding)) = (&self.open, &self.creating.adding) else {
            return;
        };
        if self.is_backlog {
            return self.scroll_rows_to(bottom, cx);
        }
        let list = match open.view.swimlanes {
            Swimlanes::None => {
                let column = self.column_at(&adding.spot.column);
                column.and_then(|at| Some(&open.columns.get(at)?.list))
            }
            _ => Some(&open.lanes.list),
        };
        let Some(list) = list else { return };
        let below = bottom + GAP - f32::from(list.viewport_bounds().bottom());
        if below > 0. {
            list.scroll_by(px(below));
            cx.notify();
        }
    }

    fn new_goes_to(&mut self, space: &str) {
        let Some(adding) = &self.creating.adding else {
            return;
        };
        let now = adding.work_type.clone();
        let mut types = adding.types.iter();
        let name = types.find(|it| *it.id == *now).map(|it| it.name.clone());
        let found = self.types_at(space, &adding.spot.lane);
        // Without types the dialog asks Jira for them.
        let (types, first) = found.unwrap_or_default();
        // Every team-managed space has its own "Task".
        let same = types.iter().find(|it| Some(&it.name) == name.as_ref());
        let work_type = same.map_or(first, |it| it.id.to_string());
        if let Some(adding) = &mut self.creating.adding {
            adding.space = space.into();
            adding.types = types;
            adding.work_type = work_type;
        }
    }

    /// What a new work item needs to be in this lane, and to match the filters of the board.
    fn starts_with(
        &self,
        spot: &Spot,
        space: &str,
        form: &[FormField],
        me: &Person,
    ) -> Map<String, Value> {
        let lane = &*spot.lane;
        let mut fields = Map::new();
        let (Some(open), Some(names)) = (&self.open, &self.names) else {
            return fields;
        };
        let Some(settings) = &open.settings else {
            return fields;
        };
        let by = open.view.swimlanes;
        let lane = self.board().and_then(|it| {
            let mut lanes = it.lanes.iter();
            lanes.find(|it| it.id == lane && !lane.is_empty())
        });
        if let Some(lane) = lane {
            let title = &lane.title;
            match by {
                Swimlanes::Assignee => {
                    let who = json!({"accountId": lane.id, "displayName": title});
                    fields.insert("assignee".into(), who);
                }
                Swimlanes::Priority => {
                    let priority = json!({"id": lane.id, "name": title});
                    fields.insert("priority".into(), priority);
                }
                Swimlanes::Epic | Swimlanes::Stories => {
                    let index = self.index.as_ref();
                    let item = lane.item.and_then(|it| index?.item(it));
                    fields.extend(item.map(|it| ("parent".to_string(), parent_json(it))));
                }
                Swimlanes::None | Swimlanes::Queries | Swimlanes::Space | Swimlanes::Field => {}
            }
        }
        let query = lane.and_then(|it| match by {
            // The id of such a lane is its query.
            Swimlanes::Queries => Some(it.id.clone()),
            // And of this one the values in it.
            Swimlanes::Field => {
                let field = quote(&open.view.group_field);
                let all = it.id.split('\n');
                let all = all.map(|id| format!("{field} = {}", quote(id)));
                Some(all.collect::<Vec<_>>().join(" AND "))
            }
            _ => None,
        });
        fill_in(query.as_ref(), settings, names, form, me, &mut fields);
        if let Some(list) = spot.list {
            self.start_in_list(list, space, &mut fields);
            return fields;
        }
        let mut sprints = settings.active_sprints();
        // With several, nobody knows which.
        if let (Some(sprint), None) = (sprints.next(), sprints.next())
            && let Some(field) = names.sprint_field()
            && !self.makes_subtasks(lane.map_or("", |it| &it.id))
        {
            fields.insert(field.into(), sprint_json(sprint, settings));
        }
        fields
    }

    /// The moves of work items of this space and type that are where a new one starts. Those on
    /// the board first, because sync keeps their moves.
    // ponytail: looks at SAMPLES of them, so on a site where few moves are known it can miss one,
    // and then Jira says afterwards that a new one can't go there.
    fn moves_of_others(&self, space: &str, kind: &str, status: &str) -> Vec<Vec<Transition>> {
        let (Some(index), Some(open)) = (&self.index, &self.open) else {
            return Vec::new();
        };
        let store = self.copy.store.borrow();
        let Some(store) = store.as_ref() else {
            return Vec::new();
        };
        let cards = open.cards.iter().flatten().filter_map(|id| index.item(*id));
        let is = |it: &jirst_core::facts::Facts, field: &str, id: &str| {
            it.first(field).is_some_and(|it| *it.id == *id)
        };
        let alike = cards.chain(index.iter()).filter(|it| {
            is(it, "project", space) && is(it, "issuetype", kind) && is(it, "status", status)
        });
        let moves = alike.filter(|it| !edits::is_new(it.id)).take(SAMPLES);
        let moves = moves.filter_map(|it| store.transitions(it.id).ok()?);
        moves.take(5).collect()
    }
}

/// Whether something is required that these fields don't have, so only the dialog will do.
pub(crate) fn needs_more(form: &[FormField], fields: &Map<String, Value>) -> bool {
    form.iter().any(|field| {
        field.required
            && field.default.is_none()
            && !is_apart(field)
            && field.kind != FieldKind::Sprint
            && fields.get(&field.id).is_none_or(Value::is_null)
    })
}

impl Shell {
    /// Makes a work item with these fields, and what follows it. `None` when it can't be saved,
    /// and then a message says why.
    pub(crate) fn make_new(
        &mut self,
        space: &str,
        kind: &Named,
        fields: Map<String, Value>,
        (status, chosen): (StatusRef, bool),
        then: Vec<Step>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let known = self.spaces().iter().find(|it| it.id == space)?;
        let item = NewItem {
            space: json!({"id": known.id, "key": known.json["key"], "name": known.name}),
            work_type: self.work_type_json(kind, cx),
            fields,
            status,
            chosen,
        };
        let id = new_id();
        if let Err(reason) = self.add_new(id, item, then, cx) {
            self.say(format!("Jirst couldn't save this: {reason}"), cx);
            return None;
        }
        self.used_type(space, kind, cx);
        Some(id)
    }

    /// What a new work item in this spot starts with. With it the form, when that is known, and the
    /// status that it gets there.
    fn start_at(
        &self,
        new: NewCard,
        place: Option<edits::Place>,
        cx: &App,
    ) -> Option<(Start, Option<Form>, Option<Goes>)> {
        let NewCard {
            spot,
            space,
            work_type,
            summary,
        } = new;
        let me = self.me();
        let (form, all_statuses) = {
            let store = self.copy.store.borrow();
            let store = store.as_ref()?;
            let form = work_type
                .as_ref()
                .and_then(|kind| form_here(store, &space, &kind.id));
            (form, store.references(RefKind::Status).unwrap_or_default())
        };
        let on_form = form.as_ref().map_or(&[][..], |it| it.fields.as_slice());
        let area = self.board_area.read(cx);
        let settings = area.open.as_ref()?.settings.as_ref()?;
        let column = match spot.list {
            Some(list) => column_of(settings, list, &spot.column),
            None => {
                let mut columns = settings.columns.iter();
                columns.find(|it| it.name == spot.column)?.clone()
            }
        };
        let mut fields = area.starts_with(&spot, &space, on_form, &me);
        // An epic isn't in another one. Someone can choose the filter after the work type.
        let kind = work_type.as_ref().zip(area.names.as_ref());
        let kind = kind.and_then(|(kind, names)| names.work_type(&kind.id));
        if spot.list.is_some() && kind.is_some_and(|it| it.is_epic) {
            fields.remove("parent");
        }
        if !summary.is_empty() {
            fields.insert("summary".into(), json!(summary));
        }
        let place = place.and_then(|place| {
            let (_, change) = area.rank_changes(&[0], place).pop()?;
            Some(Step {
                item: 0,
                change,
                after: Vec::new(),
            })
        });
        let status = form.as_ref().and_then(|form| {
            let kind = work_type.as_ref()?;
            let first = first_status(&form.statuses)?;
            let seen = area.moves_of_others(&space, &kind.id, &first.id);
            status_in(&column, form, &seen)
        });
        // The dialog leaves it out when the form doesn't have this status.
        let in_column = || {
            column.statuses.iter().find_map(|id| {
                let status = all_statuses.iter().find(|it| it.id == *id)?;
                StatusRef::of(&status.json)
            })
        };
        let start = Start {
            space: Some(space),
            work_type: work_type.map(|it| it.id.to_string()),
            fields,
            status: match form {
                Some(_) => status.clone().filter(|it| it.1).map(|it| it.0),
                None => in_column(),
            },
            then: place.into_iter().chain(area.on_board(&spot)).collect(),
            // A list of a backlog can hold every status.
            backlog: spot.list.map(|_| settings.id.clone()),
            column: spot.list.is_none().then_some(spot.column),
            page: None,
        };
        Some((start, form, status))
    }

    /// Opens the dialog for a new work item. On a backlog it comes below the chosen row, or at the
    /// top without one, as in Jira.
    pub(crate) fn create_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_backlog = self.screens.is_backlog() && self.creating.is_none();
        let spot = on_backlog.then(|| {
            self.board_area
                .read(cx)
                .spot_of_dialog(self.space_of_board())
        });
        let start = spot.flatten().and_then(|(new, place)| {
            let (start, ..) = self.start_at(new, place, cx)?;
            Some(start)
        });
        self.create(start.unwrap_or_default(), window, cx);
    }

    /// Makes what someone typed on the board, or opens the dialog when it needs more than that.
    pub(crate) fn create_on_board(
        &mut self,
        new: NewCard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let NewCard {
            spot,
            space,
            work_type,
            ..
        } = new.clone();
        let place = spot.before.map(edits::Place::Before);
        let Some((start, form, status)) = self.start_at(new, place, cx) else {
            return;
        };
        let on_form = form.as_ref().map_or(&[][..], |it| it.fields.as_slice());
        let needs_more = needs_more(on_form, &start.fields);
        let (Some(form), Some(kind), false) = (&form, &work_type, needs_more) else {
            return match self.create(start, window, cx) {
                true => {
                    let area = self.board_area.clone();
                    // The keyboard is in the dialog.
                    area.update(cx, |area, cx| {
                        area.creating.adding = None;
                        area.lay_out_backlog();
                        cx.notify();
                    });
                }
                false => self.say("Finish or discard this new work item first".into(), cx),
            };
        };
        let Start {
            mut fields,
            mut then,
            ..
        } = start;
        then.extend(self.sprint_after(&fields, form, cx));
        fields.retain(|id, _| on_form.iter().any(|it| it.id == *id));
        let first = || first_status(&form.statuses).map(|it| (it.clone(), false));
        let Some((status, chosen)) = status.or_else(first) else {
            return;
        };
        let Some(id) = self.make_new(&space, kind, fields, (status, chosen), then, cx) else {
            return;
        };
        let area = self.board_area.clone();
        area.update(cx, |area, cx| area.new_is_made(window, cx));
        // A card where someone expects it says enough.
        let elsewhere = match spot.list {
            Some(list) => self.not_in_list(id, list, &spot.column, cx),
            None => self.not_where_made(id, &spot.column, cx),
        };
        if let Some(more) = elsewhere {
            self.say_created(id, Some(more), cx);
        }
    }
}
