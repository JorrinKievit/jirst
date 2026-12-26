//! How someone looks at a plan: as a list or a timeline, which work, in which groups, and with
//! which columns.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use chrono::Weekday;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Render, Role, SharedString, Task,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputState},
        list::{List, ListEvent},
        popover::Popover,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    facts::Named,
    jql::Names,
    plan::{ByDependency, Estimate, Opened, Plan, PlanFilter, TEAM, progress},
    query::{Basic, Control, FieldFilter, FilterOn, Found, Test},
    rows::Column,
    timeline::{BarColour, Dependencies, TimelineView, Zoom},
};
use serde_json::Value;

use super::{
    PlanScreen, PlanView,
    new::label,
    several::ask_period,
    sources::{self, Choices},
};
use crate::{
    all_work::basic::InSpaces,
    board::card::shown_key,
    edit::many::{buttons, show_dialog},
    fields::{
        DateStyle,
        choice::{Look, Pick},
    },
    filter_bar::{Adding, Offers, add_button},
    shell::thousands,
    theme::ActiveRoles,
    ui::{chosen, name, problem, search_icon},
};

const PROGRESS: &str = "plan:progress";
const PROGRESS_ESTIMATE: &str = "plan:progress_estimate";
const ESTIMATE: &str = "plan:estimate";
pub(super) const INCOMING: &str = "plan:incoming";
pub(super) const OUTGOING: &str = "plan:outgoing";
const WARNINGS: &str = "plan:warnings";

/// The columns that only a plan has. That with teams is there when the site has no field for them.
const OWN: [(&str, &str); 7] = [
    (PROGRESS, "Progress"),
    (PROGRESS_ESTIMATE, "Progress by estimate"),
    (ESTIMATE, "Estimate"),
    (INCOMING, "Incoming dependencies"),
    (OUTGOING, "Outgoing dependencies"),
    (WARNINGS, "Warnings"),
    (TEAM, "Team"),
];

/// After the last key, before the rows follow.
const TYPING: Duration = Duration::from_millis(200);
/// The filters that always have a button.
const ALWAYS: [&str; 3] = ["assignee", "issuetype", "status"];

/// What a button in the toolbar has open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choosing {
    Group,
    Column,
}

/// The name of a column that only a plan has.
pub(super) fn own_column(id: &str) -> Option<&'static str> {
    OWN.iter().find(|it| it.0 == id).map(|it| it.1)
}

/// The field of the site with the team of a work item.
pub(super) fn team_field(names: &Names) -> Option<&str> {
    names.field_of_type("atlassian-team")
}

fn column(field: &str, width: Option<f32>) -> Column {
    Column {
        field: field.into(),
        width,
    }
}

impl PlanView {
    /// Without the rows that are closed, which nobody saves as a view.
    pub(super) fn to_save(&self) -> PlanView {
        let mut view = self.clone();
        view.timeline.rows.closed.clear();
        // The calendar and the program board are other parts of the plan.
        view.calendar = Default::default();
        view.program = Default::default();
        view
    }

    /// Those of the timeline and of the list are different ones.
    pub(super) fn columns(&self) -> &Vec<Column> {
        match self.list {
            true => &self.list_columns,
            false => &self.timeline.columns,
        }
    }

    pub(super) fn columns_mut(&mut self) -> &mut Vec<Column> {
        match self.list {
            true => &mut self.list_columns,
            false => &mut self.timeline.columns,
        }
    }

    fn is_filtered(&self) -> bool {
        let filter = &self.timeline.filter;
        !self.narrow.is_empty() || !filter.fields.is_empty() || !filter.text.trim().is_empty()
    }
}

/// The views that every plan has, as Jira's own. Names for groups, the columns of the list and which
/// warnings show aren't theirs, so those stay as they are.
pub(super) fn built_in(
    plan: &Plan,
    names: &Names,
    now: &PlanView,
) -> Vec<(&'static str, PlanView)> {
    let rules = plan.dates.rules(names);
    let team = team_field(names).unwrap_or(TEAM);
    let sprint = names.sprint_field().unwrap_or_default();
    let view = |columns: &[&str], zoom: Zoom, colour: BarColour| {
        let columns = columns.iter().filter(|it| !it.is_empty());
        let timeline = TimelineView {
            columns: columns.map(|it| column(it, None)).collect(),
            zoom,
            colour,
            ..TimelineView::default()
        };
        PlanView {
            timeline,
            warnings_off: now.warnings_off.clone(),
            groups: now.groups.clone(),
            list_columns: now.list_columns.clone(),
            ..PlanView::default()
        }
    };
    let (start, end) = (&*rules.start, &*rules.end);
    let basic = view(&[start, end, "status"], Zoom::Months, BarColour::Status);
    let columns = [INCOMING, OUTGOING, "priority", start, end, team];
    let mut dependencies = view(&columns, Zoom::Quarters, BarColour::Status);
    dependencies.narrow.dependencies = Some(ByDependency::Any);
    let columns = [PROGRESS, start, end, "fixVersions", "components"];
    let by_team = BarColour::Field(TEAM.into(), Default::default());
    let mut top = view(&columns, Zoom::Quarters, by_team);
    top.levels = (None, 0);
    top.timeline.rows.group = Some("project".into());
    let columns = ["priority", sprint, ESTIMATE, team, "fixVersions"];
    let mut capacity = view(&columns, Zoom::Months, BarColour::Status);
    capacity.levels = (Some(0), 0);
    capacity.narrow.future_sprints = true;
    capacity.timeline.rows.group = Some(TEAM.into());
    capacity.capacity = true;
    vec![
        ("Basic", basic),
        ("Dependencies", dependencies),
        ("Top level", top),
        ("Sprint capacity", capacity),
    ]
}

/// The text in the columns that aren't fields, of the columns that show.
pub(super) fn cells(
    columns: &[Column],
    (opened, plan, names): (&Opened, &Plan, &Names),
    links: &Dependencies,
    wrong: &HashMap<u64, SharedString>,
) -> HashMap<String, HashMap<u64, SharedString>> {
    let has = |id: &str| columns.iter().any(|it| it.field == id);
    let count = |it: usize| thousands(it as u64);
    let unit = match plan.estimate {
        Estimate::Points => "",
        Estimate::Days => "d",
        Estimate::Hours => "h",
    };
    let estimate = |it: f64| format!("{}{unit}", (it * 100.).round() / 100.);
    let mut all = HashMap::new();
    let mut put = |id: &str, cells: HashMap<u64, SharedString>| {
        all.insert(id.to_string(), cells);
    };
    if has(PROGRESS) || has(PROGRESS_ESTIMATE) {
        let progress = progress(opened);
        let of_items = progress.iter().map(|(id, it)| {
            let text = format!("{} of {}", count(it.done), count(it.all));
            (*id, text.into())
        });
        put(PROGRESS, of_items.collect());
        let of_estimates = progress.iter().map(|(id, it)| {
            let done = match it.estimate {
                0. => String::new(),
                all => format!("{} of {}", estimate(it.estimate_done), estimate(all)),
            };
            let without = match it.without {
                0 => String::new(),
                without => format!("{} without an estimate", count(without)),
            };
            let parts = [done, without].into_iter().filter(|it| !it.is_empty());
            (*id, parts.collect::<Vec<_>>().join(", ").into())
        });
        put(PROGRESS_ESTIMATE, of_estimates.collect());
    }
    if has(ESTIMATE) {
        let own = opened.estimates.iter();
        let own = own.filter_map(|(id, it)| Some((*id, estimate(it.own?).into())));
        put(ESTIMATE, own.collect());
    }
    for (id, is_incoming) in [(INCOMING, true), (OUTGOING, false)] {
        if !has(id) {
            continue;
        }
        let mut keys = HashMap::<u64, Vec<String>>::new();
        for link in links.inside.iter().chain(&links.outside) {
            let (item, other) = match is_incoming {
                true => (link.to, link.from),
                false => (link.from, link.to),
            };
            let key = opened.index.item(other).map(|it| shown_key(&it.key));
            let key = key.map_or("Not copied".into(), |it| it.to_string());
            let keys = keys.entry(item).or_default();
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        let keys = keys.into_iter();
        put(
            id,
            keys.map(|(id, it)| (id, it.join(", ").into())).collect(),
        );
    }
    if has(WARNINGS) {
        let lines = wrong.iter();
        let lines = lines.map(|(id, it)| (*id, it.replace('\n', ", ").into()));
        put(WARNINGS, lines.collect());
    }
    let team = team_field(names).unwrap_or(TEAM);
    if has(team) {
        // The field knows those of Jira, and can change them.
        let teams = opened.teams(plan, names).into_iter();
        let teams = teams.filter(|(_, it)| team == TEAM || it.id.starts_with("plan:"));
        put(
            team,
            teams
                .map(|(id, it)| (id, it.name.to_string().into()))
                .collect(),
        );
    }
    all
}

/// What there is to choose in a plan: the fields, and what only a plan has.
struct WithOwn {
    offers: Rc<InSpaces>,
    own: Vec<(&'static str, &'static str)>,
}

impl Offers for WithOwn {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        let own = self.own.iter().map(|(id, name)| FilterOn {
            id: (*id).into(),
            name: (*name).into(),
            control: Control::Choices,
        });
        let mut all: Vec<FilterOn> = own.chain(self.offers.fields(cx)).collect();
        all.sort_by_cached_key(|it| it.name.to_lowercase());
        all
    }

    fn field(&self, id: &str, cx: &App) -> FilterOn {
        self.offers.field(id, cx)
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        self.offers.options(field, test, cx)
    }

    fn look(&self, field: &str, id: &str, cx: &App) -> Look {
        self.offers.look(field, id, cx)
    }

    fn me(&self, cx: &App) -> String {
        self.offers.me(cx)
    }

    fn week_start(&self, cx: &App) -> Weekday {
        self.offers.week_start(cx)
    }
}

/// Every value of a field in the plan, by name.
fn values(opened: &Opened, field: &str) -> Vec<Named> {
    let items = opened.items.iter().filter_map(|id| opened.index.item(*id));
    by_name(items.flat_map(|it| it.items(field)).cloned())
}

fn by_name(all: impl Iterator<Item = Named>) -> Vec<Named> {
    let mut seen = HashSet::new();
    let mut all: Vec<Named> = all.filter(|it| seen.insert(it.id.clone())).collect();
    all.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
    all
}

/// The headings of the list behind "In the plan".
const IN_THE_PLAN: &[&str] = &["Levels", "Releases", "Teams", "Dependencies", "Other"];

/// The ids of what is on, as [`PlanScreen::to_narrow`] writes them. Dates aren't in that list.
fn narrowed(filter: &PlanFilter) -> Vec<String> {
    let levels = filter.levels.iter().map(|it| format!("0:{it}"));
    let versions = filter.versions.iter().map(|it| format!("1:{it}"));
    let teams = filter.teams.iter().map(|it| format!("2:{it}"));
    let links = filter.dependencies.map(|it| match it {
        ByDependency::Any => "3:any".to_string(),
        ByDependency::Late => "3:late".into(),
        ByDependency::Of(id) => format!("3:{id}"),
    });
    let other = [
        (filter.warnings, "4:warnings"),
        (filter.future_sprints, "4:future"),
        (!filter.only.is_empty(), "4:only"),
    ];
    let other = other.into_iter().filter(|it| it.0).map(|it| it.1.into());
    levels
        .chain(versions)
        .chain(teams)
        .chain(links)
        .chain(other)
        .collect()
}

/// Says how many kinds of filters are on, not how many choices.
fn narrow_label(filter: &PlanFilter) -> String {
    let ids = narrowed(filter);
    let mut kinds: Vec<&str> = ids
        .iter()
        .map(|it| if it.starts_with('4') { it } else { &it[..1] })
        .collect();
    kinds.dedup();
    match kinds.len() + usize::from(filter.dates.is_some()) {
        0 => "In the plan".into(),
        on => format!("In the plan: {on}"),
    }
}

impl PlanScreen {
    pub(crate) fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.words.focus_handle(cx).focus(window, cx);
        self.words
            .update(cx, |words, cx| words.select_all(window, cx));
    }

    pub(crate) fn add_a_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(Choosing::Column, true, window, cx);
    }

    pub(super) fn after_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let _ = this.update(cx, Self::take_words);
        });
    }

    pub(super) fn take_words(&mut self, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        let words = self.words.read(cx).value().trim().to_string();
        if self.view.timeline.filter.text != words {
            self.view.timeline.filter.text = words;
            self.view_changed(cx);
        }
    }

    pub(super) fn set_filter(
        &mut self,
        filter: FieldFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields = &mut self.view.timeline.filter.fields;
        match fields.iter_mut().find(|it| it.field == filter.field) {
            Some(old) => *old = filter,
            None => fields.push(filter),
        }
        fields.retain(|it| !it.test.is_empty());
        self.show_controls(window, cx);
        self.view_changed(cx);
    }

    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view.timeline.filter = Basic::default();
        self.view.narrow = PlanFilter::default();
        self.show_controls(window, cx);
        self.view_changed(cx);
        // The button that did this is gone.
        self.words.focus_handle(cx).focus(window, cx);
    }

    /// Puts what the view says in the fields and buttons.
    pub(super) fn show_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        self.is_old_filter = false;
        let Basic { text, fields, .. } = self.view.timeline.filter.clone();
        self.words.update(cx, |words, cx| {
            if words.value().trim() != text.trim() {
                words.set_value(text, window, cx);
            }
        });
        let always = ALWAYS.map(String::from).to_vec();
        self.bar
            .update(cx, |bar, cx| bar.show(always, fields, window, cx));
    }

    /// Someone chose another view.
    pub(super) fn show_view(
        &mut self,
        view: PlanView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.view = PlanView {
            calendar: self.view.calendar.clone(),
            program: self.view.program.clone(),
            ..view
        };
        self.show_controls(window, cx);
        self.view_changed(cx);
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
        let names = self.area.read(cx).names();
        let team = names.and_then(team_field).map(String::from);
        let offers = self.offers.clone();
        let adding = match what {
            Choosing::Group => {
                // Nearly every text is different.
                let texts = offers.fields(cx).into_iter();
                let texts = texts.filter(|it| {
                    let is_team = Some(&it.id) == team.as_ref();
                    is_team || matches!(it.control, Control::Text | Control::LongText)
                });
                let without: Vec<String> = texts.map(|it| it.id).collect();
                let own = vec![(TEAM, "Team")];
                let offers = WithOwn { offers, own };
                Adding::new(&offers, &without, Self::group_by, window, cx)
            }
            Choosing::Column => {
                let shown = self.view.columns().iter().map(|it| it.field.clone());
                // Those are in the first column.
                let first = ["summary", "issuetype"].map(String::from);
                let without: Vec<String> = shown.chain(first).collect();
                let mut own = OWN.to_vec();
                own.retain(|it| it.0 != TEAM || team.is_none());
                let offers = WithOwn { offers, own };
                Adding::new(&offers, &without, Self::add_column, window, cx)
            }
        };
        self.choosing = Some((what, adding));
    }

    fn group_by(&mut self, field: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_list(window, cx);
        // The groups of another field are open.
        self.view.timeline.rows.group = Some(field);
        self.view_changed(cx);
    }

    /// The keyboard was in the list, and would be nowhere without it.
    fn close_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = None;
        self.table.focus_handle(cx).focus(window, cx);
    }

    fn add_column(&mut self, field: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_list(window, cx);
        self.view.columns_mut().push(column(&field, None));
        self.view_changed(cx);
    }

    fn open_list(&self, what: Choosing) -> Option<&Adding> {
        let open = self.choosing.as_ref()?;
        (open.0 == what).then_some(&open.1)
    }

    // On the screen.

    /// With bars or without. The tab has the name "Timeline" already.
    pub(super) fn ways_to_look(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_list = self.view.list;
        let all = [("Bars", false), ("List", true)].map(|(name, list)| {
            let button = Button::new(SharedString::from(format!("show-as-{name}")))
                .ghost()
                .small()
                .label(name)
                .aria_selected(list == is_list)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.view.list = list;
                    this.view_changed(cx);
                }));
            chosen(button, list == is_list, cx)
        });
        h_flex()
            .id("show-as")
            .role(Role::Group)
            .aria_label("Show as")
            .gap_0p5()
            .children(all)
    }

    pub(super) fn group_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let group = self.view.timeline.rows.group.clone();
        let names = self.area.read(cx).names();
        let label = match group.as_deref() {
            Some(TEAM) => "Group: Team".into(),
            Some(field) => {
                let name = names.map(|it| it.field_name(field).to_string());
                format!("Group: {}", name.unwrap_or_else(|| field.into()))
            }
            None => "Group".into(),
        };
        let button = Button::new("plan-group")
            .ghost()
            .small()
            .max_w(px(220.))
            .icon(IconName::ListTree)
            .dropdown_caret(true)
            .accessibility_label(label.clone())
            .child(name("group-name", label));
        let button = chosen(button, group.is_some(), cx);
        let act = |this: &mut Self, is_open: bool, window: &mut Window, cx: &mut Context<Self>| {
            this.choose(Choosing::Group, is_open, window, cx);
        };
        let button = add_button(button, self.open_list(Choosing::Group), act, cx);
        let can_name = matches!(group.as_deref(), Some("labels" | "components"));
        let naming = can_name.then(|| {
            Button::new("name-groups")
                .ghost()
                .xsmall()
                .icon(IconName::Pencil)
                .tooltip("Put several in one group")
                .accessibility_label("Put several in one group")
                .on_click(cx.listener(|this, _, window, cx| this.name_groups(window, cx)))
        });
        let clear = group.map(|_| {
            Button::new("no-group")
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip("Stop grouping")
                .accessibility_label("Stop grouping")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.view.timeline.rows.group = None;
                    this.view_changed(cx);
                    // This button is gone.
                    this.close_list(window, cx);
                }))
        });
        // Both lists of fields have the same id inside this.
        h_flex()
            .id("group-by")
            .child(button)
            .children(naming)
            .children(clear)
    }

    pub(super) fn columns_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new("plan-columns")
            .ghost()
            .small()
            .icon(IconName::Columns2)
            .label("Add column");
        let act = |this: &mut Self, is_open: bool, window: &mut Window, cx: &mut Context<Self>| {
            this.choose(Choosing::Column, is_open, window, cx);
        };
        div()
            .id("columns")
            .child(add_button(
                button,
                self.open_list(Choosing::Column),
                act,
                cx,
            ))
            .into_any_element()
    }

    /// Searching and filtering, and how much is left.
    pub(super) fn filter_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.opened.as_ref()?;
        let words = Input::new(&self.words)
            .id("plan-search")
            .cleanable(true)
            .prefix(search_icon(cx))
            .aria_label("Search this plan");
        let clear = self.view.is_filtered().then(|| {
            let clear = Button::new("clear-all")
                .link()
                .small()
                .label("Clear filters");
            clear.on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
        });
        let (shown, all) = self.counts;
        let count = |it: usize| thousands(it as u64);
        let text = match (self.view.is_filtered(), all) {
            (true, 1) => format!("{} of 1 work item", count(shown)),
            (true, _) => format!("{} of {} work items", count(shown), count(all)),
            (false, 1) => "1 work item".into(),
            (false, _) => format!("{} work items", count(all)),
        };
        let line = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pb_2()
            .gap_2()
            .text_sm()
            .child(div().flex_shrink_0().w(px(200.)).child(words))
            .child(self.bar.clone())
            .child(self.in_the_plan_button(cx))
            .children(clear)
            .child(
                div()
                    .id("count")
                    .ml_auto()
                    .flex_shrink_0()
                    .aria_label(text.clone())
                    .text_color(cx.roles().text_muted)
                    .child(text)
                    .test_support(),
            );
        Some(line.into_any_element())
    }

    /// Everything that only a plan can filter on, by heading. The place in [`IN_THE_PLAN`] and what
    /// it is make the id.
    fn to_narrow(&self, cx: &App) -> Vec<Pick> {
        let Some((opened, plan)) = self.opened.as_ref().zip(self.plan.as_ref()) else {
            return Vec::new();
        };
        let now = &self.view.narrow;
        let pick = |section: usize, id: &str, name: String| Pick {
            section,
            ..Pick::new(format!("{section}:{id}"), name, Value::Null)
        };
        let levels = self.level_names(cx).into_iter();
        let mut all: Vec<Pick> = levels
            .map(|(level, name)| pick(0, &level.to_string(), name))
            .collect();
        let teams = self.area.read(cx).names();
        let teams = teams.map(|names| opened.teams(plan, names));
        let teams = by_name(teams.unwrap_or_default().into_values());
        let versions = values(opened, "fixVersions");
        for (section, of, none) in [(1, versions, "No version"), (2, teams, "No team")] {
            all.extend(
                of.iter()
                    .map(|it| pick(section, &it.id, it.name.to_string())),
            );
            all.push(pick(section, "", none.into()));
        }
        all.push(pick(3, "any", "With a dependency".into()));
        all.push(pick(3, "late", "With a late dependency".into()));
        // The row that the keyboard is at, or the one that is on.
        let of = match now.dependencies {
            Some(ByDependency::Of(id)) => Some(id),
            _ => self.table.read(cx).current(cx),
        };
        if let Some(it) = of.and_then(|id| opened.index.item(id)) {
            let name = format!("Dependencies of {}", shown_key(&it.key));
            all.push(pick(3, &it.id.to_string(), name));
        }
        all.push(pick(4, "warnings", "With a warning".into()));
        all.push(pick(4, "future", "In a future sprint".into()));
        if !now.only.is_empty() {
            all.push(pick(4, "only", format!("Only these {}", now.only.len())));
        }
        all
    }

    fn open_narrow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = narrowed(&self.view.narrow);
        let list = sources::with_headings(self.to_narrow(cx), &now, IN_THE_PLAN, window, cx);
        // Taken away, they are still in the list and can come back.
        let only = self.view.narrow.only.clone();
        let choosing = cx.subscribe(&list, move |this, list, event, cx| {
            if matches!(event, ListEvent::Confirm(_)) {
                this.narrow(&list, &only, cx);
            }
        });
        list.focus_handle(cx).focus(window, cx);
        // Until it closes the button says this, or what is beside it would move.
        self.narrowing = Some((list, narrow_label(&self.view.narrow), choosing));
        cx.notify();
    }

    /// Someone chose something in that list, or took it away. `only` are the work items of "Only
    /// these".
    fn narrow(&mut self, list: &Choices, only: &[u64], cx: &mut Context<Self>) {
        let mut ids = sources::ids(list, cx);
        // Only one way to look at dependencies is on at a time.
        let links = ids.iter().filter(|it| it.starts_with("3:")).cloned();
        let links: Vec<String> = links.collect();
        if links.len() > 1 {
            let before = narrowed(&self.view.narrow);
            ids.retain(|it| !(links.contains(it) && before.contains(it)));
            list.update(cx, |list, cx| {
                let chosen = &mut list.delegate_mut().chosen;
                chosen.retain(|it| ids.iter().any(|id| **id == *it.id));
                cx.notify();
            });
        }
        let filter = &mut self.view.narrow;
        *filter = PlanFilter {
            dates: filter.dates,
            ..PlanFilter::default()
        };
        for id in &ids {
            match id.split_once(':') {
                Some(("0", level)) => filter.levels.extend(level.parse::<i8>().ok()),
                Some(("1", version)) => filter.versions.push(version.into()),
                Some(("2", team)) => filter.teams.push(team.into()),
                Some(("3", "any")) => filter.dependencies = Some(ByDependency::Any),
                Some(("3", "late")) => filter.dependencies = Some(ByDependency::Late),
                Some(("3", item)) => {
                    filter.dependencies = item.parse().ok().map(ByDependency::Of);
                }
                Some((_, "warnings")) => filter.warnings = true,
                Some((_, "future")) => filter.future_sprints = true,
                _ => filter.only = only.to_vec(),
            }
        }
        self.view_changed(cx);
    }

    /// What a plan can filter on besides fields. The list stays open for the next choice.
    fn in_the_plan_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = &self.view.narrow;
        let open = self.narrowing.as_ref();
        let label = open.map_or_else(|| narrow_label(now), |it| it.1.clone());
        let button = Button::new("plan-filter").ghost().dropdown_caret(true);
        let button = button.track_focus(&self.narrows);
        let button = chosen(button.label(label), !now.is_empty(), cx);
        let popover = Popover::new("in-the-plan")
            .p_0()
            .open(open.is_some())
            .on_open_change(cx.listener(|this, is_open: &bool, window, cx| {
                match is_open {
                    true => this.open_narrow(window, cx),
                    false => this.narrowing = None,
                }
                cx.notify();
            }))
            .trigger(button);
        let Some((list, ..)) = open else {
            return popover.into_any_element();
        };
        let (list, this) = (list.clone(), cx.weak_entity());
        let line = cx.roles().line;
        let dates = match now.dates {
            Some((first, last)) => {
                let style = DateStyle::of_system();
                format!("Dates: {} to {}", style.write(first), style.write(last))
            }
            None => "Dates…".into(),
        };
        let (has_dates, is_whole) = (now.dates.is_some(), self.view.full_hierarchy);
        popover
            .track_focus(&list.focus_handle(cx))
            .content(move |_, _, cx| {
                let days = {
                    let this = this.clone();
                    let days = Button::new("plan-dates").ghost().small();
                    let days = chosen(days.label(dates.clone()), has_dates, cx);
                    days.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.narrowing = None;
                            // The dialog gives the keyboard back to what has it now.
                            this.narrows.focus(window, cx);
                            ask_period(this, window, cx);
                        });
                    })
                };
                let this = this.clone();
                let whole = Switch::new("full-hierarchy")
                    .label("Show full hierarchy")
                    .checked(is_whole)
                    .on_change(move |is_on, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.view.full_hierarchy = *is_on;
                            this.view_changed(cx);
                        });
                    });
                v_flex()
                    .w(px(296.))
                    .child(
                        List::new(&list)
                            .search_placeholder("Search levels, versions and teams")
                            .w_full()
                            .max_h(px(360.))
                            .p_1(),
                    )
                    .child(
                        v_flex()
                            .items_start()
                            .gap_2()
                            .px_1()
                            .py_2()
                            .border_t_1()
                            .border_color(line)
                            .child(days)
                            .child(h_flex().px_2().child(whole)),
                    )
            })
            .into_any_element()
    }

    /// The views of Jirst itself filter too, so it may be a filter that nobody chose.
    pub(super) fn why_nothing(&self) -> &'static str {
        let narrow = &self.view.narrow;
        let is_only =
            |it: PlanFilter| self.view.timeline.filter == Basic::default() && *narrow == it;
        let of = |change: fn(&mut PlanFilter)| {
            let mut it = PlanFilter::default();
            change(&mut it);
            it
        };
        match () {
            () if is_only(of(|it| it.future_sprints = true)) => "No work is in a future sprint.",
            () if is_only(of(|it| it.dependencies = Some(ByDependency::Any))) => {
                "No work has a dependency of a type that shows."
            }
            () if is_only(of(|it| it.warnings = true)) => "No work has a warning.",
            () => "Clear a filter to see more.",
        }
    }

    /// Instead of rows, when the filters leave nothing.
    pub(super) fn no_match(&self, cx: &mut Context<Self>) -> Option<Button> {
        (self.view.is_filtered() && self.shown.is_empty()).then(|| {
            let clear = Button::new("clear-filters").label("Clear filters");
            clear.on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
        })
    }

    fn name_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((opened, field)) = self
            .opened
            .as_ref()
            .zip(self.view.timeline.rows.group.clone())
        else {
            return;
        };
        let values = values(opened, &field).into_iter();
        let values = values.map(|it| {
            let id = format!("{field}:{}", it.id);
            Pick::new(id, it.name.to_string(), Value::Null)
        });
        let values: Vec<Pick> = values.collect();
        let start = format!("{field}:");
        let now = self.view.groups.iter().filter_map(|(name, of)| {
            let of = of.iter().filter(|it| it.starts_with(&start));
            let of: Vec<String> = of.cloned().collect();
            (!of.is_empty()).then(|| (name.clone(), of))
        });
        let mut now: Vec<(String, Vec<String>)> = now.collect();
        if now.is_empty() {
            now.push((String::new(), Vec::new()));
        }
        let plan = cx.entity();
        let form = cx.new(|cx| {
            let mut form = GroupsForm {
                plan,
                start,
                values,
                groups: Vec::new(),
                next: 0,
                problem: None,
            };
            for (name, of) in now {
                form.add(name, &of, window, cx);
            }
            form
        });
        let title = match &*field {
            "labels" => "Groups of labels",
            _ => "Groups of components",
        };
        let first = form.read(cx).filled_in(cx);
        let is_changed = move |form: &GroupsForm, cx: &App| form.filled_in(cx) != first;
        let lose = "Discard these groups?";
        show_dialog(title, lose, &form, is_changed, GroupsForm::send, window, cx);
        if let Some((_, name, _)) = form.read(cx).groups.first() {
            name.focus_handle(cx).focus(window, cx);
        }
    }
}

/// Names for several labels or components.
struct GroupsForm {
    plan: Entity<PlanScreen>,
    /// What every value in it starts with.
    start: String,
    values: Vec<Pick>,
    /// Each with a number that tells it apart.
    groups: Vec<(usize, Entity<InputState>, Choices)>,
    next: usize,
    problem: Option<&'static str>,
}

impl GroupsForm {
    fn add(&mut self, name: String, of: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            let input = InputState::new(window, cx).placeholder("Such as Front end");
            input.default_value(name)
        });
        let list = sources::several(self.values.clone(), of, window, cx);
        self.groups.push((self.next, name, list));
        self.next += 1;
        cx.notify();
    }

    /// One that nobody filled in is no group.
    fn filled_in(&self, cx: &App) -> Vec<(String, Vec<String>)> {
        let groups = self.groups.iter().map(|(_, name, list)| {
            let name = name.read(cx).value().trim().to_string();
            (name, sources::ids(list, cx))
        });
        let groups = groups.filter(|(name, of)| !name.is_empty() || !of.is_empty());
        groups.collect()
    }

    fn remove(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.groups.iter().position(|it| it.0 == number);
        self.groups.retain(|it| it.0 != number);
        if self.groups.is_empty() {
            self.add(String::new(), &[], window, cx);
        }
        // The button that did this is gone.
        let next = at.unwrap_or(0).min(self.groups.len() - 1);
        self.groups[next].1.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let groups = self.filled_in(cx);
        let mut seen = HashSet::new();
        self.problem = match () {
            () if groups.iter().any(|it| it.0.is_empty()) => Some("Give every group a name"),
            () if groups.iter().any(|it| it.1.is_empty()) => {
                Some("Choose at least one for every group")
            }
            () if !groups.iter().all(|it| seen.insert(&it.0)) => {
                Some("Two groups have the same name")
            }
            () => None,
        };
        cx.notify();
        if self.problem.is_some() {
            return;
        }
        let start = self.start.clone();
        window.close_dialog(cx);
        self.plan.update(cx, |plan, cx| {
            let all = &mut plan.view.groups;
            all.values_mut()
                .for_each(|of| of.retain(|it| !it.starts_with(&start)));
            for (name, of) in groups {
                all.entry(name).or_default().extend(of);
            }
            all.retain(|_, of| !of.is_empty());
            plan.view_changed(cx);
        });
    }
}

impl Render for GroupsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = cx.roles().line_input;
        let groups = self
            .groups
            .iter()
            .enumerate()
            .map(|(at, (number, name, list))| {
                let (at, number) = (at + 1, *number);
                let title = name.read(cx).value().trim().to_string();
                let title = match title.is_empty() {
                    true => format!("Remove group {at}"),
                    false => format!("Remove group {title}"),
                };
                let remove = Button::new(("remove-group", number))
                    .ghost()
                    .icon(IconName::X)
                    .tooltip("Remove this group")
                    .accessibility_label(title)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.remove(number, window, cx)),
                    );
                let input = Input::new(name)
                    .id(("group-name", number))
                    .aria_label(format!("Name of group {at}"));
                let list = List::new(list).search_placeholder("Search").size_full();
                v_flex()
                    .gap_1()
                    .child(label("Name"))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(div().flex_1().child(input))
                            .child(remove),
                    )
                    .child(
                        div()
                            .h(px(160.))
                            .border_1()
                            .border_color(line)
                            .rounded_md()
                            .child(list.p_1()),
                    )
            });
        let groups: Vec<_> = groups.collect();
        let add = Button::new("add-group")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label("Add group")
            .on_click(cx.listener(|this, _, window, cx| this.add(String::new(), &[], window, cx)));
        let send = Button::new("save-groups")
            .label("Save")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let problem = self.problem.map(|text| {
            let line = problem(text, cx).id("groups-problem").role(Role::Alert);
            line.aria_label(text).test_support()
        });
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .id("groups")
                    .max_h(px(440.))
                    .overflow_y_scroll()
                    .gap_4()
                    .children(groups),
            )
            .child(h_flex().child(add))
            .children(problem)
            .child(buttons(send))
    }
}
