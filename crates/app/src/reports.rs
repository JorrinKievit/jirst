//! The Reports tab of a board: the list of reports, and a screen for each of them.
//!
//! A new report implements [`ReportView`] in a file of its own and gets a line in [`BUILT`]. The
//! list and the palette show only what is in there.

pub(crate) mod ages;
pub(crate) mod burndown;
mod burnup;
mod control;
pub(crate) mod created;
mod cycle;
mod epic;
mod flow;
mod forecast;
pub(crate) mod frame;
mod group_by;
mod known;
mod list;
pub(crate) mod over_time;
pub(crate) mod pie;
mod refine;
pub(crate) mod source;
pub(crate) mod sprint;
#[cfg(test)]
pub(crate) mod tests;
mod time_tracking;
mod velocity;
mod version;
mod workload;

use gpui_kit::{
    AnyView, App, AppContext, Context, SharedString, WeakEntity, Window, assets::IconName,
};
use jirst_core::{
    board::{BoardKind, BoardSettings},
    edits,
    jql::Names,
    model::RefKind,
    site::SiteUrl,
};
use serde::{Deserialize, Serialize};

use crate::{
    all_work::Search,
    screens::{Screen, Tab},
    shell::Shell,
};
use epic::{Epics, Progress};
use frame::Frame;
pub use frame::{Chart, history_text};
pub use known::{Known, Scope, Source, Trouble};
use over_time::Over;
use version::Versions;

pub const REPORTS: Tab = Tab {
    name: "Reports",
    shown: |board, on| board.is_some() && !on.off(&["jsw.classic.reports", "jsw.agility.reports"]),
    screen: |board, _| Screen::Reports {
        board: board.map(|board| board.id.clone()).unwrap_or_default(),
        report: None,
        about: None,
    },
};

/// Every report that Jirst has or gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Report {
    Burndown,
    Burnup,
    Sprint,
    Velocity,
    Flow,
    Control,
    Cycle,
    Epic,
    Version,
    /// In the browser.
    Deployments,
    EpicBurndown,
    ReleaseBurndown,
    AverageAge,
    CreatedResolved,
    Pie,
    RecentlyCreated,
    ResolutionTime,
    GroupBy,
    TimeSince,
    TimeTracking,
    UserWorkload,
    VersionWorkload,
    WorkloadPie,
}

/// What a report opens with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subject {
    /// Its id.
    Sprint(u64),
    Epic(u64),
    Version(String),
    /// What someone chose elsewhere, as the report stores it.
    Choices(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Agile,
    Forecast,
    WorkItems,
}

impl Group {
    const ALL: [Group; 3] = [Group::Agile, Group::Forecast, Group::WorkItems];

    fn name(self) -> &'static str {
        match self {
            Group::Agile => "Agile",
            Group::Forecast => "Forecast",
            Group::WorkItems => "Work items",
        }
    }
}

type Make = fn(&Shell, &str, Option<&Subject>, &mut Window, &mut Context<Shell>) -> AnyView;

/// The reports that are there. A later one adds its line here.
const BUILT: &[(Report, Make)] = &[
    (Report::Burndown, Frame::<burndown::Burndown>::view),
    (Report::Burnup, Frame::<burnup::Burnup>::view),
    (Report::Sprint, Frame::<sprint::SprintReport>::view),
    (Report::Velocity, Frame::<velocity::Velocity>::view),
    (Report::Epic, Frame::<Progress<Epics>>::view),
    (Report::Version, Frame::<Progress<Versions>>::view),
    (
        Report::EpicBurndown,
        Frame::<forecast::Burndown<Epics>>::view,
    ),
    (
        Report::ReleaseBurndown,
        Frame::<forecast::Burndown<Versions>>::view,
    ),
    (Report::Flow, Frame::<flow::Flow>::view),
    (Report::Control, Frame::<control::ControlChart>::view),
    (Report::Cycle, Frame::<cycle::CycleTime>::view),
    (Report::AverageAge, Frame::<Over<ages::AverageAge>>::view),
    (
        Report::CreatedResolved,
        Frame::<Over<created::CreatedResolved>>::view,
    ),
    (Report::Pie, Frame::<pie::Pie>::view),
    (
        Report::RecentlyCreated,
        Frame::<Over<created::RecentlyCreated>>::view,
    ),
    (
        Report::ResolutionTime,
        Frame::<Over<ages::ResolutionTime>>::view,
    ),
    (Report::GroupBy, Frame::<group_by::GroupBy>::view),
    (Report::TimeSince, Frame::<Over<created::TimeSince>>::view),
    (
        Report::TimeTracking,
        Frame::<time_tracking::TimeTracking>::view,
    ),
    (Report::UserWorkload, Frame::<workload::UserWorkload>::view),
    (
        Report::VersionWorkload,
        Frame::<workload::VersionWorkload>::view,
    ),
    (Report::WorkloadPie, Frame::<pie::WorkloadPie>::view),
];

impl Report {
    /// In the order of the list.
    const ALL: [Report; 23] = [
        Report::Burndown,
        Report::Burnup,
        Report::Sprint,
        Report::Velocity,
        Report::Flow,
        Report::Control,
        Report::Cycle,
        Report::Epic,
        Report::Version,
        Report::Deployments,
        Report::EpicBurndown,
        Report::ReleaseBurndown,
        Report::AverageAge,
        Report::CreatedResolved,
        Report::Pie,
        Report::RecentlyCreated,
        Report::ResolutionTime,
        Report::GroupBy,
        Report::TimeSince,
        Report::TimeTracking,
        Report::UserWorkload,
        Report::VersionWorkload,
        Report::WorkloadPie,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Report::Burndown => "Burndown chart",
            Report::Burnup => "Burnup chart",
            Report::Sprint => "Sprint report",
            Report::Velocity => "Velocity chart",
            Report::Flow => "Cumulative flow diagram",
            Report::Control => "Control chart",
            Report::Cycle => "Cycle time report",
            Report::Epic => "Epic report",
            Report::Version => "Version report",
            Report::Deployments => "Deployment frequency",
            Report::EpicBurndown => "Epic burndown",
            Report::ReleaseBurndown => "Release burndown",
            Report::AverageAge => "Average age report",
            Report::CreatedResolved => "Created vs. resolved report",
            Report::Pie => "Pie chart report",
            Report::RecentlyCreated => "Recently created report",
            Report::ResolutionTime => "Resolution time report",
            Report::GroupBy => "Single level group by report",
            Report::TimeSince => "Time since report",
            Report::TimeTracking => "Time tracking report",
            Report::UserWorkload => "User workload report",
            Report::VersionWorkload => "Version workload report",
            Report::WorkloadPie => "Workload pie chart report",
        }
    }

    /// What it is for.
    fn about(self) -> &'static str {
        match self {
            Report::Burndown => "The work that is left in a sprint, and whether it will be done.",
            Report::Burnup => "The completed work in a sprint next to all the work in it.",
            Report::Sprint => "What was completed in a sprint, what wasn't, and what changed.",
            Report::Velocity => "How much work the team planned and completed per sprint.",
            Report::Flow => "How many work items were in each column, day by day.",
            Report::Control => "How long work items take, and how much that differs.",
            Report::Cycle => "How long work takes from in progress to done, week by week.",
            Report::Epic => "How far an epic is, and how its size changed.",
            Report::Version => "How far a version is, and when it can go out.",
            Report::Deployments => "How often the team deploys. Opens in your browser.",
            Report::EpicBurndown => "How many sprints an epic still needs.",
            Report::ReleaseBurndown => "How many sprints a version still needs.",
            Report::AverageAge => "How old the open work items are.",
            Report::CreatedResolved => "New work items next to resolved ones.",
            Report::Pie => "Work items divided by a field.",
            Report::RecentlyCreated => "How many work items came in, and how many are resolved.",
            Report::ResolutionTime => "How long it takes to resolve work items.",
            Report::GroupBy => "Work items grouped by a field.",
            Report::TimeSince => "How many work items have a date in each period.",
            Report::TimeTracking => "Estimated time next to the time that was logged.",
            Report::UserWorkload => "How much time is left per person.",
            Report::VersionWorkload => "How much time is left in a version, per person.",
            Report::WorkloadPie => "The time of work items divided by a field.",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Report::Burndown | Report::EpicBurndown | Report::ReleaseBurndown => {
                IconName::TrendingDown
            }
            Report::Burnup | Report::Epic | Report::Version => IconName::TrendingUp,
            Report::Sprint | Report::GroupBy | Report::TimeTracking => IconName::List,
            Report::Pie | Report::WorkloadPie => IconName::ChartPie,
            Report::Deployments => IconName::ExternalLink,
            _ => IconName::ChartColumn,
        }
    }

    fn group(self) -> Group {
        match self {
            Report::EpicBurndown | Report::ReleaseBurndown => Group::Forecast,
            Report::Burndown
            | Report::Burnup
            | Report::Sprint
            | Report::Velocity
            | Report::Flow
            | Report::Control
            | Report::Cycle
            | Report::Epic
            | Report::Version
            | Report::Deployments => Group::Agile,
            _ => Group::WorkItems,
        }
    }

    fn is_built(self) -> bool {
        self == Report::Deployments || BUILT.iter().any(|(report, _)| *report == self)
    }

    /// Whether it is only about time that people log.
    fn is_about_time(self) -> bool {
        matches!(
            self,
            Report::TimeTracking
                | Report::UserWorkload
                | Report::VersionWorkload
                | Report::WorkloadPie
        )
    }

    /// Whether boards of this kind have it, as in Jira.
    pub(crate) fn is_for(self, kind: BoardKind) -> bool {
        let is_team = matches!(kind, BoardKind::Team { .. });
        match self {
            Report::Burndown | Report::Burnup | Report::Velocity => kind.has_sprints(),
            Report::Sprint
            | Report::Epic
            | Report::Version
            | Report::EpicBurndown
            | Report::ReleaseBurndown => kind == BoardKind::Scrum,
            Report::Control => !is_team,
            Report::Cycle | Report::Deployments => is_team,
            _ => true,
        }
    }
}

/// A report in the list of a board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    pub report: Report,
    /// What the board needs before it says anything.
    pub needs: Option<&'static str>,
}

/// The reports of a board. `has_closed`: whether one of its sprints is completed. `tracks_time`:
/// whether people log time on this site.
pub fn reports(settings: &BoardSettings, has_closed: bool, tracks_time: bool) -> Vec<Listed> {
    let has_started = has_closed || settings.active_sprints().next().is_some();
    let all = Report::ALL.into_iter();
    let all = all.filter(|report| report.is_built() && report.is_for(settings.kind));
    let all = all.filter(|report| tracks_time || !report.is_about_time());
    let all = all.map(|report| Listed {
        report,
        needs: match report {
            Report::Burndown | Report::Burnup | Report::Sprint if !has_started => {
                Some("Needs a sprint that has started")
            }
            Report::Velocity if !has_closed => Some("Needs a completed sprint"),
            _ => None,
        },
    });
    all.collect()
}

/// The list of reports, or one of them.
pub fn view(
    shell: &Shell,
    board: &str,
    report: Option<Report>,
    about: Option<&Subject>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyView {
    let made = report.and_then(|report| BUILT.iter().find(|(it, _)| *it == report));
    match made {
        Some((_, make)) => make(shell, board, about, window, cx),
        // Also for a report of a newer Jirst, that was open last.
        None => {
            let this = cx.weak_entity();
            cx.new(|cx| list::List::new(this, shell, board, cx)).into()
        }
    }
}

/// Where Jira has a report of a team-managed board. `name` is the `urlName` that Jira's API gives it,
/// from `GET /rest/agile/1.0/board/{id}/reports`.
fn address(site: &SiteUrl, names: &Names, board: &str, name: &str) -> Option<String> {
    let (_, json) = names.thing(RefKind::Board, board)?;
    let space = json["location"]["projectKey"].as_str()?;
    Some(format!(
        "{site}/jira/software/projects/{space}/boards/{board}/reports/{name}"
    ))
}

fn report_url(known: &Known, name: &str) -> Option<String> {
    address(&known.site, &known.names, &known.settings.id, name)
}

/// Where a point, bar or row leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opens {
    Items(Vec<u64>),
    /// What a query finds, in "All work".
    Search(String),
    /// The report about this sprint, which has its work items.
    Sprint(u64),
    /// The same as the point of the chart that this row is about. Looked up when someone opens it.
    Point,
}

impl Opens {
    pub fn is_nothing(&self) -> bool {
        matches!(self, Opens::Items(items) if items.is_empty())
    }
}

/// "1 work item" with "has", or "12 work items" with "have".
fn counted(count: usize) -> (String, &'static str) {
    let verb = if count == 1 { "has" } else { "have" };
    (crate::releases::work_items(count), verb)
}

/// Opens another screen after this event, because the shell can be reading this one now.
fn go(shell: &WeakEntity<Shell>, to: Screen, window: &mut Window, cx: &mut App) {
    let shell = shell.clone();
    window.defer(cx, move |window, cx| {
        let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
    });
}

impl Shell {
    /// The way to a report about an epic or version, when the open board has it.
    pub(crate) fn report_about(&self, report: Report, about: Subject) -> Option<Screen> {
        let store = self.copy.store.borrow();
        let board = self.current_board()?;
        let settings = store.as_ref()?.board_settings(board).ok()??;
        report.is_for(settings.kind).then(|| Screen::Reports {
            board: board.into(),
            report: Some(report),
            about: Some(about),
        })
    }

    /// The reports of the open board that can be opened, for the palette.
    pub(crate) fn reports_here(&self) -> Vec<(SharedString, Screen)> {
        let store = self.copy.store.borrow();
        let find = || {
            let (store, board) = (store.as_ref()?, self.current_board()?);
            let settings = store.board_settings(board).ok()??;
            let has_closed = store.closed_sprints(board).is_ok_and(|it| !it.is_empty());
            let here = self.screens.here.as_ref().map(|it| &it.screen);
            let tracks_time = store.tracks_time().unwrap_or(true);
            let all = reports(&settings, has_closed, tracks_time).into_iter();
            // That one isn't a screen, and its line in the list opens the browser.
            let all = all.filter(|it| it.report != Report::Deployments);
            let all = all.filter(|it| it.needs.is_none()).map(|it| {
                let screen = Screen::Reports {
                    board: board.into(),
                    report: Some(it.report),
                    about: None,
                };
                (SharedString::from(it.report.name()), screen)
            });
            Some(all.filter(|(_, it)| Some(it) != here).collect())
        };
        find().unwrap_or_default()
    }

    /// Shows a work item in the panel, or several of them in "All work".
    pub(crate) fn open_items(
        &mut self,
        items: &[u64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match items {
            [] => {}
            [item] => self.open_item(*item, window, cx),
            _ => self.list_items(items, window, cx),
        }
    }

    /// Shows these work items in "All work".
    pub(crate) fn list_items(
        &mut self,
        items: &[u64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self.board_area.read(cx).index();
        // Jira's keys. One that Jirst just made has none that a query can find.
        let keys = items.iter().map(|item| self.id_now(*item));
        let keys = keys.filter(|item| !edits::is_new(*item));
        let keys = keys.filter_map(|item| Some(index?.item(item)?.key.to_string()));
        let keys: Vec<String> = keys.collect();
        if keys.is_empty() {
            return;
        }
        let search = Search {
            jql: format!("key IN ({})", keys.join(", ")),
            base: None,
        };
        self.search_for(search, window, cx);
    }
}
