//! The timeline of a board or a business space: the rows of a [`List`] with a bar for each.

use std::collections::HashSet;

use chrono::{NaiveDate, Utc};
use gpui_kit::{
    AnyElement, Context, Entity, IntoElement, Subscription, Window,
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::*,
};
use jirst_core::{
    board::{Answer, Answers, BoardKind, BoardSettings, Sprint, items_of},
    edits::Step,
    jql::{Names, parse},
    model::{RefKind, Reference},
    query::{Choice, FieldFilter, Test},
    rows::Column,
    spans::{DateRules, From, spans, sprint_days, start_field},
    store::Store,
    sync::OpenBoard,
    timeline::{By, DoneParents, TimelineView, Work, dependencies, linked, work},
};

use super::{List, ListView, WORK};
use crate::{
    board::{board_url, card::shown_key},
    create::Start,
    timeline::{OnTop, State, Timeline, TimelineData, TimelineEvent},
    ui::{Note, chosen},
};

/// The setting with how wide the rows are beside the bars, on every timeline.
pub(crate) const WIDTH: &str = "app.timeline_width";
/// The rows, until someone chooses.
pub(crate) const SPLIT: f32 = 481.;
/// How many of what can't be moved a message names.
const NAMED: usize = 5;

/// What a list has more when it is a timeline.
pub(super) struct Time {
    pub chart: Entity<Timeline>,
    /// Of the board, unless it is about a space.
    settings: Option<BoardSettings>,
    answers: Answers,
    /// They have to be read again.
    pub is_stale: bool,
    /// Why Jira can't open the board.
    failed: Option<String>,
    /// What sync was told.
    watched: Option<OpenBoard>,
    /// Everything it is about, and what of that has a row.
    scope: Vec<u64>,
    pub work: Work,
    /// How many of those without a parent someone would see otherwise.
    pub parentless: usize,
    pub has_start: bool,
    fixed: HashSet<String>,
    _listening: Subscription,
}

/// Without a sprint that has dates, those "from their sprint" would leave out every bar. A new space
/// only has one without.
fn by_of(settings: &BoardSettings, store: Option<&Store>) -> By {
    // The board itself only tells about those that aren't closed.
    let has_closed = || {
        let all = store.and_then(|it| it.references(RefKind::Sprint).ok());
        let is_here = |it: &Reference| {
            let board = [&it.json["originBoardId"], &it.json["boardId"]];
            let board = board.into_iter().find_map(|it| it.as_u64());
            board.is_some_and(|board| board.to_string() == settings.id)
        };
        let is_closed = |it: &Reference| it.json["state"] == "closed";
        all.is_some_and(|all| all.iter().any(|it| is_closed(it) && is_here(it)))
    };
    let has_dates = |it: &Sprint| it.start.is_some() && it.end.is_some();
    let has_some = || settings.sprints.iter().any(has_dates) || has_closed();
    match settings.kind.has_sprints() && has_some() {
        true => By::Sprints,
        false => By::Dates,
    }
}

/// How a timeline starts.
pub(super) fn first_view() -> ListView {
    let columns = [(WORK, 310.), ("status", 140.), ("assignee", 80.)];
    let columns = columns.map(|(field, width)| Column {
        field: field.into(),
        width: Some(width),
    });
    ListView {
        time: Some(TimelineView {
            by: By::Dates,
            ..TimelineView::default()
        }),
        by_is_guess: true,
        columns: columns.to_vec(),
        ..ListView::default()
    }
}

fn count(of: usize, one: &str, more: &str) -> String {
    match of {
        1 => format!("1 {one}"),
        of => format!("{} {more}", crate::shell::thousands(of as u64)),
    }
}

/// What to say after a parent moved. `None` when that is only what everyone saw.
fn moved(key: &str, own: bool, children: usize, stays: &[String]) -> Option<String> {
    let what = match (own, children) {
        (_, 0) => String::new(),
        (true, of) => format!("{key} and {} moved", count(of, "child item", "child items")),
        (false, of) => format!("{} of {key} moved", count(of, "child item", "child items")),
    };
    if stays.is_empty() {
        return (children > 0).then_some(what);
    }
    let named = stays.iter().take(NAMED).cloned().collect::<Vec<_>>();
    let mut named = named.join(", ");
    if stays.len() > NAMED {
        named = format!("{named} and {} more", stays.len() - NAMED);
    }
    let what = if what.is_empty() {
        what
    } else {
        format!("{what}. ")
    };
    Some(format!("{what}You can't change the dates of {named}"))
}

/// The versions of these spaces that have a day.
pub(crate) fn versions_on_top(
    spaces: &HashSet<String>,
    names: &Names,
    today: NaiveDate,
) -> Vec<OnTop> {
    let versions = spaces.iter().flat_map(|space| names.versions_of(space));
    let versions = versions.filter(|(_, json)| json["archived"] != true);
    let versions = versions.filter_map(|(id, json)| {
        let day = names.version_dates(id).1?;
        Some(OnTop {
            id: format!("version-{id}"),
            field: "fixVersions".into(),
            values: vec![id.into()],
            name: json["name"].as_str().unwrap_or_default().into(),
            about: json["description"].as_str().unwrap_or_default().into(),
            first: None,
            last: day,
            state: match names.is_released(id) {
                true => State::Released,
                false if day < today => State::Overdue,
                false => State::Unreleased,
            },
        })
    });
    let mut versions: Vec<OnTop> = versions.collect();
    versions.sort_by(|a, b| (a.last, &a.id).cmp(&(b.last, &b.id)));
    versions
}

/// Those of these spaces in which this person can't change dates, and those in which they can't
/// link, also of `others`, the other ends of links. Jira refuses dates from someone who may not schedule.
pub(crate) fn refused_spaces(
    spaces: &HashSet<String>,
    others: &[u64],
    index: &jirst_core::facts::Index,
    store: Option<&Store>,
) -> (HashSet<String>, HashSet<String>) {
    let (mut fixed, mut unlinkable) = (HashSet::new(), HashSet::new());
    for space in spaces {
        let Some(may) = store.and_then(|it| it.may(space).ok()?) else {
            continue;
        };
        if !may.edit || !may.schedule {
            fixed.insert(space.clone());
        }
    }
    let space_of = |id: &u64| Some(index.item(*id)?.first("project")?.id.to_string());
    let linkable = others.iter().filter_map(space_of);
    for space in linkable.chain(spaces.iter().cloned()) {
        let may = store.and_then(|it| it.may(&space).ok()?);
        if may.is_some_and(|may| !may.link) {
            unlinkable.insert(space);
        }
    }
    (fixed, unlinkable)
}

impl List {
    /// Puts a timeline beside the rows.
    pub(super) fn add_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let split = {
            let store = self.copy.store.borrow();
            let width = store.as_ref().and_then(|it| it.setting(WIDTH).ok()?);
            width.and_then(|it| it.parse().ok()).unwrap_or(SPLIT)
        };
        self.table
            .update(cx, |table, _| table.show_scrollbar(false));
        let (shell, area) = (self.shell.clone(), self.area.clone());
        let (table, view) = (self.table.clone(), self.time_view());
        let chart = cx.new(|cx| Timeline::new(shell, area, table, view, split, window, cx));
        let listening = cx.subscribe_in(&chart, window, Self::on_chart);
        self.time = Some(Time {
            chart,
            settings: None,
            answers: Answers::default(),
            is_stale: true,
            failed: None,
            watched: None,
            scope: Vec::new(),
            work: Work {
                items: Vec::new(),
                no_parents: false,
                parentless: Vec::new(),
            },
            parentless: 0,
            has_start: true,
            fixed: HashSet::new(),
            _listening: listening,
        });
    }

    /// The timeline beside the rows, if there is one.
    pub fn chart(&self) -> Option<&Entity<Timeline>> {
        Some(&self.time.as_ref()?.chart)
    }

    /// The view as the timeline knows it.
    fn time_view(&self) -> TimelineView {
        TimelineView {
            rows: self.view.rows.clone(),
            ..self.view.time.clone().unwrap_or_default()
        }
    }

    /// Sync has other settings or answers for this board, or didn't get them.
    pub fn board_news(&mut self, board: &str, failed: Option<&str>, cx: &mut Context<Self>) {
        if let Some(time) = &mut self.time
            && self.board.as_deref() == Some(board)
        {
            time.is_stale = true;
            time.failed = failed.map(String::from);
            cx.notify();
        }
    }

    /// It is open again, so sync has to know what it needs.
    pub(super) fn watch_again(&mut self) {
        if let Some(time) = &mut self.time {
            (time.watched, time.is_stale) = (None, true);
        }
    }

    fn read_board(&mut self, cx: &mut Context<Self>) {
        let Some(time) = self.time.as_mut().filter(|time| time.is_stale) else {
            return;
        };
        time.is_stale = false;
        if let (Some(store), Some(board)) = (self.copy.store.borrow().as_ref(), &self.board) {
            time.settings = store.board_settings(board).ok().flatten();
            time.answers = store.board_answers(board).unwrap_or_default();
        }
        if self.view.by_is_guess
            && let (Some(settings), Some(view)) = (&time.settings, &mut self.view.time)
        {
            view.by = by_of(settings, self.copy.store.borrow().as_ref());
            self.tell_views(cx);
        }
    }

    /// Has sync keep the board fresh, with the answers it has and those it needs.
    /// `is_unknown` when nothing here could say what is on the board, also with the answers of Jira.
    fn watch(&mut self, spaces: &HashSet<String>, is_unknown: bool, cx: &mut Context<Self>) {
        let (Some(time), Some(board)) = (&mut self.time, &self.board) else {
            return;
        };
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return;
        };
        let now = Utc::now();
        // Sync forgets answers that nobody asks for, and the board needs them again.
        let mut asks: Vec<String> = time.answers.queries().cloned().collect();
        if let Some(settings) = &time.settings {
            // Without answers, that is what was just found out.
            let asks_jira = match asks.is_empty() {
                true => is_unknown,
                false => items_of(settings, index, names, &Answers::default(), now).is_err(),
            };
            if asks_jira {
                asks.push(String::new());
            }
            let chosen = settings.custom_filters.iter();
            let chosen = chosen.filter(|it| self.view.custom.contains(&it.id));
            let hard = chosen.filter(|it| {
                let query = parse(&it.jql);
                query.is_ok_and(|query| query.bind(names, index, now).is_err())
            });
            asks.extend(hard.map(|it| it.jql.clone()));
        }
        asks.sort();
        asks.dedup();
        let mut spaces: Vec<String> = spaces.iter().cloned().collect();
        spaces.sort();
        let watch = OpenBoard {
            id: board.clone(),
            asks,
            spaces,
        };
        if time.watched.as_ref() != Some(&watch) {
            time.watched = Some(watch.clone());
            self.area.update(cx, |area, cx| area.watch(watch, cx));
        }
    }

    /// Works out what the timeline is about, and shows the dates. `false` while nothing can say
    /// that.
    pub(super) fn read_time(&mut self, cx: &mut Context<Self>) -> bool {
        self.read_board(cx);
        let Some(time) = &self.time else { return true };
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return false;
        };
        let now = Utc::now();
        let mut trouble = None;
        let scope = match (&self.board, &time.settings) {
            (None, _) => {
                let here = index.iter().filter(|it| super::in_space(it, &self.space));
                here.map(|it| it.id).collect()
            }
            (Some(_), None) => {
                trouble = Some(match &time.failed {
                    Some(why) => ("Jira can't open this board", why.clone()),
                    None => (
                        "Getting this board from Jira",
                        "This takes a moment.".into(),
                    ),
                });
                Vec::new()
            }
            (Some(_), Some(settings)) => {
                match items_of(settings, index, names, &time.answers, now) {
                    Ok(items) => items,
                    Err(not_local) => {
                        let part = match &*not_local.part {
                            "" => "Jirst can't read this filter itself.".into(),
                            part => format!("Jirst can't answer {part} itself."),
                        };
                        trouble = Some(match time.answers.get("") {
                            Some(Answer::Refused { message }) => {
                                ("Jira doesn't accept this board's filter", message.clone())
                            }
                            _ if area.is_offline() => (
                                "Jira has to answer this board's filter, and there is no connection",
                                part,
                            ),
                            _ => ("Waiting for Jira to answer this board's filter", part),
                        });
                        Vec::new()
                    }
                }
            }
        };
        let view = self.time_view();
        let work = work(&scope, &view, self.is_business, index, names, now);

        let start = start_field(&names.fields());
        let usual = vec![From::Own, From::Children];
        let rules = DateRules {
            start: start.clone().unwrap_or_default(),
            end: "duedate".into(),
            parents: usual.clone(),
            others: match view.by {
                By::Sprints => vec![From::Sprint],
                By::Dates => usual,
            },
        };
        let mut dates = spans(&scope, &rules, index, names, names.zone());
        let kinds = view.kinds(names);
        // The dates of what is somewhere else only say whether a link is late. Among the others,
        // they would move along with a parent that is here.
        let others = linked(&scope, &kinds, index);
        dates.extend(spans(&others, &rules, index, names, names.zone()));
        let same_sprint = view.by == By::Sprints;
        let links = dependencies(&scope, &kinds, &dates, same_sprint, index, names);
        let elsewhere = others
            .iter()
            .filter_map(|id| Some((*id, dates.remove(id)?)))
            .collect();
        let sprints = self.sprints(names.sprints(), time.settings.as_ref());
        let of_board: Vec<Sprint> = sprints.iter().map(|(sprint, _)| sprint.clone()).collect();
        let sprint_days = sprint_days(&of_board, names.zone());

        let of = scope
            .iter()
            .filter_map(|id| index.item(*id)?.first("project"));
        let mut spaces: HashSet<String> = HashSet::new();
        for space in of {
            if !spaces.contains(&*space.id) {
                spaces.insert(space.id.to_string());
            }
        }
        if !self.space.is_empty() {
            spaces.insert(self.space.clone());
        }
        let today = now.with_timezone(&names.zone()).date_naive();
        let versions = versions_on_top(&spaces, names, today);
        let (fixed, unlinkable) = {
            let store = self.copy.store.borrow();
            refused_spaces(&spaces, &others, index, store.as_ref())
        };

        let mut choices: Vec<Option<Choice>> = Vec::new();
        for space in &spaces {
            choices.push(Some(Choice {
                name: space.clone(),
                ids: vec![space.clone()],
            }));
        }
        *self.offers.spaces.borrow_mut() = Some(FieldFilter {
            field: "project".into(),
            test: Test::Any(choices),
        });

        let data = TimelineData {
            spans: dates,
            elsewhere,
            rules: Some(rules),
            sprints,
            sprint_days,
            versions,
            scope: scope.clone(),
            fixed: fixed.clone(),
            unlinkable,
            links,
            ..TimelineData::default()
        };
        let chart = time.chart.clone();
        if let Some(time) = &mut self.time {
            (time.scope, time.work, time.fixed) = (scope, work, fixed);
            time.has_start = start.is_some();
        }
        chart.update(cx, |chart, cx| chart.show(view, data, cx));
        self.watch(&spaces, trouble.is_some(), cx);
        if let Some((title, text)) = trouble {
            self.trouble = Some((title, text.into()));
            return false;
        }
        true
    }

    /// Those of the board, and whether they are closed.
    fn sprints(
        &self,
        known: Vec<(Sprint, bool)>,
        settings: Option<&BoardSettings>,
    ) -> Vec<(Sprint, bool)> {
        let Some(settings) = settings else {
            return Vec::new();
        };
        let is_open = |id: u64| settings.sprints.iter().any(|it| it.id == id);
        let mut all = known;
        all.retain(|(it, _)| is_open(it.id) || it.board.to_string() == settings.id);
        for sprint in &settings.sprints {
            if !all.iter().any(|(it, _)| it.id == sprint.id) {
                all.push((sprint.clone(), false));
            }
        }
        all
    }

    /// Leaves out what the chosen filters of the board don't have.
    pub(super) fn narrow(
        &mut self,
        mut found: Option<HashSet<u64>>,
        cx: &mut Context<Self>,
    ) -> Option<Option<HashSet<u64>>> {
        let Some(time) = &self.time else {
            return Some(found);
        };
        let area = self.area.read(cx);
        let (index, names) = (area.index()?, area.names()?);
        let custom = time.settings.iter().flat_map(|it| &it.custom_filters);
        for filter in custom.filter(|it| self.view.custom.contains(&it.id)) {
            let query = parse(&filter.jql).ok();
            let bound = query
                .as_ref()
                .and_then(|query| query.bind(names, index, Utc::now()).ok());
            let ids: HashSet<u64> = match (bound, time.answers.get(&filter.jql)) {
                (Some(bound), _) => {
                    let scope = time.scope.iter().filter_map(|id| index.item(*id));
                    scope
                        .filter(|it| bound.matches(it))
                        .map(|it| it.id)
                        .collect()
                }
                (None, Some(Answer::Ids { ids, .. })) => ids.iter().copied().collect(),
                (None, Some(Answer::Refused { message })) => {
                    let title = "Jira doesn't accept this filter of the board";
                    self.trouble = Some((title, message.clone().into()));
                    return None;
                }
                (None, None) => {
                    let title = "Waiting for Jira to answer this filter of the board";
                    self.trouble = Some((title, filter.name.clone().into()));
                    return None;
                }
            };
            found = Some(match found {
                Some(found) => &found & &ids,
                None => ids,
            });
        }
        Some(found)
    }

    fn on_chart(
        &mut self,
        _: &Entity<Timeline>,
        event: &TimelineEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TimelineEvent::View(view) => {
                let was = self.time_view();
                self.view.by_is_guess &= view.by == was.by;
                let same_rows = TimelineView {
                    zoom: was.zoom,
                    sprints: was.sprints,
                    versions: was.versions,
                    progress: was.progress,
                    colour: was.colour.clone(),
                    links: was.links,
                    counts: was.counts,
                    link_types: was.link_types.clone(),
                    ..(**view).clone()
                };
                self.view.rows = view.rows.clone();
                self.view.time = Some((**view).clone());
                if same_rows != was {
                    return self.changed(cx);
                }
                self.save(cx);
                let links = |it: &TimelineView| (it.links, it.link_types.clone());
                if was.colour != view.colour || links(&was) != links(view) {
                    self.read_time(cx);
                }
                if was.progress != view.progress {
                    self.show_rows(cx);
                }
            }
            // Only a plan has teams.
            TimelineEvent::Capacity(_) => {}
            TimelineEvent::Split(width) => {
                if let Some(store) = self.copy.store.borrow_mut().as_mut() {
                    // Without it, only the next start is different.
                    let _ = store.set_setting(WIDTH, &width.round().to_string());
                }
            }
            TimelineEvent::Change { item, steps } => self.save_dates(*item, steps.clone(), cx),
            TimelineEvent::Link(step) => {
                let (shell, steps) = (self.shell.clone(), vec![(**step).clone()]);
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| shell.move_dates(steps, None, cx));
                });
            }
            TimelineEvent::Unlink { item, link } => {
                let (shell, item, link) = (self.shell.clone(), *item, link.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.ask_unlink(item, &link, window, cx));
                });
            }
        }
    }

    /// Saves what someone moved, except what they can't change.
    fn save_dates(&mut self, item: u64, mut steps: Vec<Step>, cx: &mut Context<Self>) {
        let Some(time) = &self.time else { return };
        let area = self.area.read(cx);
        let Some(index) = area.index() else { return };
        let mut stays = Vec::new();
        steps.retain(|step| {
            let facts = index.item(step.item);
            let space = facts.and_then(|it| it.first("project"));
            let is_fixed = space.is_some_and(|it| time.fixed.contains(&*it.id));
            if let Some(facts) = facts.filter(|_| is_fixed) {
                let key = shown_key(&facts.key).to_string();
                if !stays.contains(&key) {
                    stays.push(key);
                }
            }
            !is_fixed
        });
        let moving: HashSet<u64> = steps.iter().map(|step| step.item).collect();
        let own = moving.contains(&item);
        let key = index.item(item).map(|it| shown_key(&it.key).to_string());
        let children = moving.len() - usize::from(own);
        let text = moved(&key.unwrap_or_default(), own, children, &stays);
        let (shell, this) = (self.shell.clone(), cx.weak_entity());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.move_dates(steps, text, cx));
            let _ = this.update(cx, |this, cx| {
                // Nothing was saved, so the bar goes back.
                if this.area.read(cx).version() == this.version {
                    this.read_time(cx);
                }
            });
        });
    }

    fn one_list(&mut self, cx: &mut Context<Self>) {
        self.view.rows.nested = false;
        self.changed(cx);
    }

    fn one_list_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        let button = Button::new(id).label("Show one list");
        button.on_click(cx.listener(|this, _, _, cx| this.one_list(cx)))
    }

    /// Why a timeline without a filter has no rows, and what to do about it.
    pub(super) fn empty_time(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<(&'static str, String, Option<Button>)> {
        let time = self.time.as_ref()?;
        let view = self.view.time.as_ref()?;
        if time.scope.is_empty() {
            let create = self.may_create(cx).then(|| {
                let space = self.space.clone();
                let create = Button::new("create-first").label("Create");
                create.on_click(cx.listener(move |this, _, window, cx| {
                    let (shell, space) = (this.shell.clone(), Some(space.clone()));
                    window.defer(cx, move |window, cx| {
                        let start = Start {
                            space,
                            ..Start::default()
                        };
                        let _ = shell.update(cx, |shell, cx| shell.create(start, window, cx));
                    });
                }))
            });
            let text = "What you plan here gets a bar.".into();
            return Some(("No work items yet", text, create));
        }
        if time.work.parentless.is_empty() && view.done_parents != DoneParents::Always {
            let text = "Finished parents are hidden.".into();
            let show = Button::new("show-parents").label("Show them");
            let show = show.on_click(cx.listener(|this, _, _, cx| {
                if let Some(view) = &mut this.view.time {
                    view.done_parents = DoneParents::Always;
                }
                this.changed(cx);
            }));
            return Some(("Everything here is finished", text, Some(show)));
        }
        let title = match view.top_level {
            None | Some(1) => "No epics on this board",
            _ => "Nothing at the highest level on this board",
        };
        let text = "Its work items have no parent, so they aren't here.".into();
        Some((title, text, Some(self.one_list_button("one-list", cx))))
    }

    /// What someone has to know about what isn't on the timeline.
    pub(super) fn time_notes(&self, cx: &mut Context<Self>) -> Vec<Note> {
        let Some(time) = &self.time else {
            return Vec::new();
        };
        let mut notes = Vec::new();
        let mut add = |text: String, button: Button| {
            notes.push(Note {
                text: text.into(),
                detail: Default::default(),
                is_problem: false,
                button: Some(button.link().xsmall()),
            });
        };
        if time.work.no_parents {
            let text = "The filter of this board may leave out epics".into();
            add(text, self.one_list_button("flat-epics", cx));
        } else if time.parentless > 0 {
            let some = count(time.parentless, "work item", "work items");
            let text = match time.parentless {
                1 => format!("{some} has no parent, so it isn't here"),
                _ => format!("{some} have no parent, so they aren't here"),
            };
            add(text, self.one_list_button("flat-parentless", cx));
        }
        if !time.has_start {
            let url = self.shell.upgrade().map(|shell| {
                let site = &shell.read(cx).session().credentials.site;
                match &self.board {
                    Some(board) => board_url(site, board),
                    None => format!("{site}/jira/core/projects/{}/timeline", self.key),
                }
            });
            let open = Button::new("no-start").label("Open in browser");
            let open = open.on_click(move |_, _, cx| {
                if let Some(url) = &url {
                    cx.open_url(url);
                }
            });
            add("This space has no start date".into(), open);
        }
        notes
    }

    /// The menu with how to see the timeline.
    pub(super) fn time_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let time = self.time.as_ref()?;
        let kind = time.settings.as_ref().map(|it| it.kind);
        let can_follow = kind.is_some_and(BoardKind::has_sprints);
        let is_business = self.is_business;
        let button = time.chart.update(cx, |chart, cx| {
            chart
                .settings_button(can_follow, is_business, cx)
                .into_any_element()
        });
        Some(button)
    }

    /// Makes a picture of the timeline.
    pub(super) fn export_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        self.time.as_ref()?;
        let is_empty = self.shown.is_empty();
        let button = Button::new("export")
            .ghost()
            .small()
            .icon(IconName::Download)
            .disabled(is_empty)
            .when(is_empty, |it| {
                it.tooltip("There are no work items to export")
            })
            .label("Export");
        Some(button.on_click(cx.listener(|this, _, window, cx| {
            let Some(time) = &this.time else { return };
            let names = this.area.read(cx).names();
            let board = this.board.as_deref().zip(names);
            let board = board.and_then(|(id, names)| names.thing(RefKind::Board, id));
            let name = board.map_or_else(|| this.key.clone(), |(name, _)| name.into());
            let chart = time.chart.clone();
            chart.update(cx, |chart, cx| chart.ask_export(name, window, cx));
        })))
    }

    /// The filters that the board has itself.
    pub(super) fn board_filters(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.time.as_ref()?.settings.as_ref()?;
        if settings.custom_filters.is_empty() {
            return None;
        }
        let all = settings.custom_filters.iter();
        let all: Vec<(u64, String)> = all.map(|it| (it.id, it.name.clone())).collect();
        let on = self.view.custom.clone();
        let label = match on.len() {
            0 => "Board filters".into(),
            count => format!("Board filters: {count}"),
        };
        let button = Button::new("board-filters")
            .ghost()
            .small()
            .dropdown_caret(true)
            .label(label);
        let this = cx.weak_entity();
        let button = chosen(button, !on.is_empty(), cx).dropdown_menu(move |menu, _, _| {
            all.iter().fold(menu, |menu, (id, name)| {
                let (this, id) = (this.clone(), *id);
                let entry = PopupMenuItem::new(name.clone()).checked(on.contains(&id));
                menu.item(entry.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let on = &mut this.view.custom;
                        match on.iter().position(|it| *it == id) {
                            Some(at) => drop(on.remove(at)),
                            None => on.push(id),
                        }
                        this.changed(cx);
                    });
                }))
            })
        });
        Some(button.into_any_element())
    }

    /// The level that a new row at the top gets on a timeline. `None` when any will do.
    pub(super) fn top_level(&self) -> Option<i64> {
        let view = self.view.time.as_ref()?;
        let has_levels = self.view.rows.nested && !self.is_business;
        has_levels.then(|| i64::from(view.top_level.unwrap_or(1)))
    }

    /// What keeps an answer of Jira inside the list.
    pub(super) fn limit(&self) -> String {
        if self.board.is_none() || self.time.is_none() {
            return format!("project = {} AND ", self.space);
        }
        let spaces = self.offers.spaces.borrow();
        let mut ids: Vec<String> = match spaces.as_ref().map(|it| &it.test) {
            Some(Test::Any(all)) => {
                let all = all.iter().flatten();
                all.flat_map(|it| it.ids.clone()).collect()
            }
            _ => Vec::new(),
        };
        ids.sort();
        match ids.is_empty() {
            true => String::new(),
            false => format!("project in ({}) AND ", ids.join(", ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::moved;

    #[test]
    fn says_what_moved() {
        assert_eq!(moved("AB-1", true, 0, &[]), None);
        let text = moved("AB-1", true, 12, &[]);
        assert_eq!(text.unwrap(), "AB-1 and 12 child items moved");
        let text = moved("AB-1", false, 1, &[]);
        assert_eq!(text.unwrap(), "1 child item of AB-1 moved");
        let stays: Vec<String> = (2..9).map(|it| format!("AB-{it}")).collect();
        let text = moved("AB-1", true, 1, &stays);
        let all = "AB-1 and 1 child item moved. \
                   You can't change the dates of AB-2, AB-3, AB-4, AB-5, AB-6 and 2 more";
        assert_eq!(text.unwrap(), all);
    }
}
