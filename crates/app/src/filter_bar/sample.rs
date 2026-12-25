//! A made-up site for the gallery and the tests.

use std::rc::Rc;

use chrono::Weekday;
use gpui_kit::{
    App, Context, Entity, IntoElement, Render, SharedString, Subscription, Window,
    component::v_flex, div, prelude::*, px,
};
use jirst_core::{
    jql::write,
    query::{Basic, Choice, Control, FieldFilter, FilterOn, Found, Test, basic::CURRENT_USER},
};

use super::{FilterBar, FilterChanged, FilterPanel, Offers, PanelEvent, Setup};
use crate::{
    fields::choice::Look,
    sample::PEOPLE,
    theme::ActiveRoles,
    ui::{Priority, WorkType},
};

/// A field of each kind.
const FIELDS: [(&str, &str, Control); 11] = [
    ("project", "Space", Control::Choices),
    ("issuetype", "Work type", Control::Choices),
    ("status", "Status", Control::Choices),
    ("assignee", "Assignee", Control::People),
    ("priority", "Priority", Control::Choices),
    ("labels", "Labels", Control::Choices),
    ("duedate", "Due date", Control::Dates),
    ("summary", "Summary", Control::Text),
    ("customfield_1", "Passengers", Control::Numbers),
    (
        "customfield_2",
        "Which of the harbours along the northern coast",
        Control::Choices,
    ),
    ("customfield_3", "Skipper", Control::People),
];

pub struct Sample;

impl Offers for Sample {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        FIELDS.iter().map(|(id, ..)| self.field(id, cx)).collect()
    }

    fn field(&self, id: &str, _: &App) -> FilterOn {
        let found = FIELDS.iter().find(|(it, ..)| *it == id);
        FilterOn {
            id: id.into(),
            name: found.map_or(id, |(_, name, _)| name).into(),
            control: found.map_or(Control::Choices, |(.., control)| *control),
        }
    }

    fn options(&self, field: &str, _: Option<&Test>, _: &App) -> Vec<Found> {
        let names: Vec<&str> = match field {
            "project" => vec!["Ferry", "Harbour desk"],
            "issuetype" => vec!["Epic", "Story", "Task", "Bug"],
            "status" => vec!["To do", "In progress", "Waiting for the harbour", "Done"],
            "assignee" | "customfield_3" => PEOPLE.to_vec(),
            "priority" => Priority::ALL.map(Priority::name).into(),
            _ => vec!["north", "south"],
        };
        let me = matches!(field, "assignee" | "customfield_3");
        let me = me.then(|| ("Current user", CURRENT_USER.to_string()));
        let all = names.into_iter().enumerate();
        let all = me
            .into_iter()
            .chain(all.map(|(at, name)| (name, at.to_string())));
        let choices = all.map(|(name, id)| {
            let (name, ids) = (name.into(), vec![id]);
            Some(Choice { name, ids })
        });
        let empty = (field != "project").then_some(None);
        let choices = choices.chain(empty).enumerate();
        let found = choices.map(|(at, choice)| Found {
            choice,
            count: at * at * 40 + 1,
        });
        found.collect()
    }

    fn look(&self, field: &str, id: &str, _: &App) -> Look {
        let at: Option<usize> = id.parse().ok();
        let types = [
            WorkType::Epic,
            WorkType::Story,
            WorkType::Task,
            WorkType::Bug,
        ];
        let look = at.and_then(|at| match field {
            "issuetype" => types.get(at).map(|it| Look::WorkType(*it)),
            "priority" => Priority::ALL.get(at).map(|it| Look::Priority(*it)),
            _ => None,
        });
        look.unwrap_or(Look::Plain)
    }

    fn week_start(&self, _: &App) -> Weekday {
        Weekday::Mon
    }

    fn me(&self, _: &App) -> String {
        CURRENT_USER.into()
    }
}

/// The bar and the panel, about the same filters.
pub struct SampleFilters {
    pub filters: Vec<FieldFilter>,
    bar: Entity<FilterBar>,
    panel: Entity<FilterPanel>,
    _listening: [Subscription; 2],
}

/// Those that Basic starts with.
pub const BASIC: [&str; 4] = ["project", "issuetype", "status", "assignee"];

impl SampleFilters {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> SampleFilters {
        let bar = cx.new(|cx| FilterBar::new(Rc::new(Sample), true, cx.focus_handle()));
        let panel = cx.new(|cx| FilterPanel::new(Rc::new(Sample), Setup::default(), cx));
        let on_bar = cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
            let FilterChanged(filter) = event;
            this.set(filter.clone(), window, cx);
        });
        let on_panel = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            PanelEvent::Changed(filter) => this.set(filter.clone(), window, cx),
            PanelEvent::ClearAll => {
                this.filters.clear();
                this.show(window, cx);
            }
            PanelEvent::Arranged(_) | PanelEvent::Close => {}
        });
        let mut sample = SampleFilters {
            filters: Vec::new(),
            bar,
            panel,
            _listening: [on_bar, on_panel],
        };
        sample.show(window, cx);
        sample
    }

    fn set(&mut self, filter: FieldFilter, window: &mut Window, cx: &mut Context<Self>) {
        match self.filters.iter_mut().find(|it| it.field == filter.field) {
            Some(old) => *old = filter,
            None => self.filters.push(filter),
        }
        self.filters.retain(|it| !it.test.is_empty());
        self.show(window, cx);
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.filters.clone();
        self.bar.update(cx, |bar, cx| {
            bar.show(BASIC.map(String::from).into(), filters.clone(), window, cx);
        });
        let is_filtered = !filters.is_empty();
        self.panel.update(cx, |panel, cx| {
            panel.show(filters, is_filtered, window, cx);
        });
        cx.notify();
    }

    /// What the filters are in JQL.
    pub fn jql(&self) -> String {
        let basic = Basic {
            fields: self.filters.clone(),
            ..Basic::default()
        };
        write(&basic.to_query())
    }
}

impl Render for SampleFilters {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let jql = SharedString::from(match &*self.jql() {
            "" => "Everything".into(),
            jql => jql.to_string(),
        });
        let jql = div().text_xs().text_color(cx.roles().text_muted).child(jql);
        v_flex()
            .p_6()
            .gap_6()
            .child(v_flex().gap_2().child(self.bar.clone()).child(jql))
            .child(div().h(px(560.)).child(self.panel.clone()))
    }
}
