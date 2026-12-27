use super::{
    BarEarlier, BarLater, EndEarlier, EndLater, Group, OpenBar, Place, ScrollEarlier, ScrollLater,
    Shortcut, ShowToday, ZoomMonths, ZoomPeriod, ZoomQuarters, ZoomWeeks, ZoomYears,
};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Timeline",
    shortcuts: &[
        Shortcut {
            name: "Go to today",
            side: Some(Side::Jira),
            place: Place::OnTimeline,
            keys: &["t"],
            action: || Box::new(ShowToday),
        },
        Shortcut {
            name: "Weeks",
            side: Some(Side::Jira),
            place: Place::OnTimeline,
            keys: &["w"],
            action: || Box::new(ZoomWeeks),
        },
        Shortcut {
            name: "Months",
            side: Some(Side::Jira),
            place: Place::OnTimeline,
            keys: &["m"],
            action: || Box::new(ZoomMonths),
        },
        Shortcut {
            name: "Quarters",
            side: Some(Side::Jira),
            place: Place::OnTimeline,
            keys: &["q"],
            action: || Box::new(ZoomQuarters),
        },
        Shortcut {
            name: "Years",
            side: Some(Side::Jira),
            place: Place::OnTimeline,
            keys: &["y"],
            action: || Box::new(ZoomYears),
        },
        Shortcut {
            name: "Choose a period",
            side: Some(Side::Jira),
            place: Place::OnTimeline,
            keys: &["x"],
            action: || Box::new(ZoomPeriod),
        },
        Shortcut {
            name: "Move the bar a day earlier",
            side: Some(Side::Jira),
            place: Place::Timeline,
            keys: &["shift-left"],
            action: || Box::new(BarEarlier),
        },
        Shortcut {
            name: "Move the bar a day later",
            side: Some(Side::Jira),
            place: Place::Timeline,
            keys: &["shift-right"],
            action: || Box::new(BarLater),
        },
        Shortcut {
            name: "End a day earlier",
            side: Some(Side::Jira),
            place: Place::Timeline,
            keys: &["alt-left"],
            action: || Box::new(EndEarlier),
        },
        Shortcut {
            name: "End a day later",
            side: Some(Side::Jira),
            place: Place::Timeline,
            keys: &["alt-right"],
            action: || Box::new(EndLater),
        },
        Shortcut {
            name: "Scroll to earlier days",
            side: Some(Side::Jira),
            place: Place::Bars,
            keys: &["left"],
            action: || Box::new(ScrollEarlier),
        },
        Shortcut {
            name: "Scroll to later days",
            side: Some(Side::Jira),
            place: Place::Bars,
            keys: &["right"],
            action: || Box::new(ScrollLater),
        },
        Shortcut {
            name: "Open the work item of the bar",
            side: Some(Side::Jira),
            place: Place::Bars,
            keys: &["enter"],
            action: || Box::new(OpenBar),
        },
    ],
};
