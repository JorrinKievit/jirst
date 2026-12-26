//! The gadgets that come with Jira.

/// What a gadget can be set up with. Each is a part of [`Setup`](super::Setup).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    Source,
    Board,
    Sprint,
    /// None of them means all.
    Spaces,
    Field,
    SecondField,
    /// How many rows.
    Number,
    Columns,
    Period,
    Days,
    AddUp,
    Trend,
    Versions,
    DateField,
    Statuses,
    WhichTime,
    Text,
    /// Whose activity. None of them means everyone.
    People,
    /// Finished work counts too.
    Resolved,
    Totals,
    BubbleSize,
    Scale,
    Order,
    /// How many work items a filter finds.
    Counts,
    /// Who works on the sprint.
    Assignees,
}

/// The names and texts are ours, because Jira gives its own in the language of the account.
#[derive(Debug, PartialEq, Eq)]
pub struct GadgetKind {
    pub id: &'static str,
    /// Together they are the address, such as `com.atlassian.jira.gadgets:pie-chart-gadget`.
    pub plugin: &'static str,
    pub name: &'static str,
    /// What it is for.
    pub about: &'static str,
    pub asks: &'static [Asks],
    /// The ones it can't do without.
    pub needs: &'static [Asks],
}

const fn kind(
    (plugin, id): (&'static str, &'static str),
    name: &'static str,
    about: &'static str,
    needs: &'static [Asks],
    asks: &'static [Asks],
) -> GadgetKind {
    GadgetKind {
        id,
        plugin,
        name,
        about,
        asks,
        needs,
    }
}

const JIRA: &str = "com.atlassian.jira.gadgets";
const CHARTING: &str = "com.atlassian.jira.ext.charting";
const SOFTWARE: &str = "com.pyxis.greenhopper.jira";

use Asks::*;

/// Every gadget of Jira itself, but those for administrators and about service spaces.
pub static KINDS: [GadgetKind; 31] = [
    kind(
        (JIRA, "assigned-to-me-gadget"),
        "Assigned to me",
        "Open work items that are assigned to you",
        &[],
        &[Number, Columns],
    ),
    kind(
        (JIRA, "in-progress-gadget"),
        "Work in progress",
        "Work items in progress that are assigned to you",
        &[],
        &[Number, Columns],
    ),
    kind(
        (JIRA, "voted-gadget"),
        "Voted work items",
        "Work items that you voted for",
        &[],
        &[Number, Columns, Resolved],
    ),
    kind(
        (JIRA, "watched-gadget"),
        "Watched work items",
        "Work items that you watch",
        &[],
        &[Number, Columns, Resolved],
    ),
    kind(
        (JIRA, "filter-results-gadget"),
        "Filter results",
        "The work items that a filter finds",
        &[Source],
        &[Source, Number, Columns],
    ),
    kind(
        (JIRA, "favourite-filters-gadget"),
        "Starred filters",
        "Your starred filters, with how many work items they find",
        &[],
        &[Counts],
    ),
    kind(
        (JIRA, "quicklinks-gadget"),
        "Quick links",
        "Lists that are always useful, such as your open work",
        &[],
        &[],
    ),
    kind(
        (JIRA, "project-gadget"),
        "Spaces",
        "Spaces with their lead, board and versions",
        &[],
        &[Spaces],
    ),
    kind(
        (JIRA, "introduction-dashboard-item"),
        "Introduction",
        "A text that you write",
        &[Text],
        &[Text],
    ),
    kind(
        (
            "com.atlassian.streams.streams-jira-plugin",
            "activitystream-gadget",
        ),
        "Activity stream",
        "What happened lately, and who did it",
        &[],
        &[Source, People, Number],
    ),
    kind(
        (JIRA, "labels-gadget"),
        "Labels",
        "The labels of a space, larger when they are used more",
        &[Spaces],
        &[Spaces, Field],
    ),
    kind(
        (JIRA, "road-map-gadget"),
        "Road map",
        "Versions that are due soon, with their progress",
        &[],
        &[Spaces, Days, Number],
    ),
    kind(
        ("com.atlassian.jira.ext.calendar", "issuescalendar-gadget"),
        "Calendar",
        "A month with work items and versions on the day they are due",
        &[Source],
        &[Source, DateField, Versions],
    ),
    kind(
        (JIRA, "stats-gadget"),
        "Work item statistics",
        "How many work items there are per value of a field",
        &[Source, Field],
        &[Source, Field, Order, Resolved],
    ),
    kind(
        (JIRA, "two-dimensional-stats-gadget"),
        "Two-dimensional statistics",
        "Work items counted by two fields, in a table",
        &[Source, Field, SecondField],
        &[Source, Field, SecondField, Number, Totals],
    ),
    kind(
        (JIRA, "pie-chart-gadget"),
        "Pie chart",
        "How work items are divided over the values of a field",
        &[Source, Field],
        &[Source, Field],
    ),
    kind(
        (JIRA, "heat-map-gadget"),
        "Heat map",
        "The values of a field, larger and stronger when they are used more",
        &[Source, Field],
        &[Source, Field],
    ),
    kind(
        (CHARTING, "workloadpie-gadget"),
        "Workload pie chart",
        "How much time work items take, per person or another field",
        &[Source, Field],
        &[Source, Field, WhichTime],
    ),
    kind(
        (JIRA, "created-vs-resolved-issues-chart-gadget"),
        "Created vs. resolved chart",
        "How many work items were created, and how many resolved",
        &[Source],
        &[Source, Period, Days, AddUp, Trend, Versions],
    ),
    kind(
        (JIRA, "recently-created-chart-gadget"),
        "Recently created chart",
        "How many work items were created, and how many of those are resolved",
        &[Source],
        &[Source, Period, Days],
    ),
    kind(
        (JIRA, "resolution-time-gadget"),
        "Resolution time",
        "How many days it took to resolve work items",
        &[Source],
        &[Source, Period, Days],
    ),
    kind(
        (JIRA, "average-age-chart-gadget"),
        "Average age chart",
        "How many days open work items have been open",
        &[Source],
        &[Source, Period, Days],
    ),
    kind(
        (JIRA, "time-since-chart-gadget"),
        "Time since chart",
        "How many work items have a date in each period",
        &[Source],
        &[Source, Period, Days, DateField, AddUp],
    ),
    kind(
        (CHARTING, "timeinstatus-gadget"),
        "Average time in status",
        "How many days resolved work items were in each status",
        &[Source],
        &[Source, Period, Days, Statuses],
    ),
    kind(
        (CHARTING, "numberoftimesinstatus-gadget"),
        "Average number of times in status",
        "How often resolved work items came into each status",
        &[Source],
        &[Source, Period, Days, Statuses],
    ),
    kind(
        (CHARTING, "firstresponse-gadget"),
        "Time to first response",
        "How many hours it took until someone answered",
        &[Source],
        &[Source, Period, Days],
    ),
    kind(
        (JIRA, "bubble-chart-dashboard-item"),
        "Bubble chart",
        "Open work items by how long they are open and how much is said about them",
        &[Source],
        &[Source, BubbleSize, Scale],
    ),
    kind(
        (SOFTWARE, "greenhopper-gadget-sprint-burndown"),
        "Sprint burndown",
        "The work that is left in a sprint",
        &[Board],
        &[Board, Sprint],
    ),
    kind(
        (SOFTWARE, "greenhopper-gadget-sprint-days-remaining"),
        "Days left in sprint",
        "How many working days a sprint has left",
        &[Board],
        &[Board, Sprint],
    ),
    kind(
        (SOFTWARE, "greenhopper-gadget-sprint-health"),
        "Sprint health",
        "How far a sprint is, and what needs attention",
        &[Board],
        &[Board, Sprint, Assignees],
    ),
    kind(
        (
            "com.atlassian.jira.atlassian-wallboard-plugin",
            "spacer-gadget",
        ),
        "Wallboard spacer",
        "An empty place on a wallboard",
        &[],
        &[],
    ),
];
