//! What is in one cell of a database, drawn on one line, and where it goes.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Context, IntoElement, SharedString, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    adf::is_safe_link,
    site::SiteUrl,
    wiki::databases::{Database, Entry, Field, Kind, Ref, Shown, Tag, Value},
};

use super::DatabaseView;
use crate::{
    panel::{day_text, time_text},
    shell::Shell,
    theme::ActiveRoles,
    ui::{name, person},
    wiki::{
        links::{How, Link, with_shell},
        page::{Goal, Where},
        profile::{Tab, named},
    },
};

/// What every layout draws from. It is made again when something changes, and never changes itself.
pub struct Data {
    pub database: Arc<Database>,
    pub shown: Shown,
    pub zone: Tz,
    /// The cells that need someone, by entry and field.
    pub stopped: HashMap<(String, String), i64>,
    pub ways: Ways,
}

/// How to get from here to something else.
#[derive(Clone)]
pub struct Ways {
    pub shell: WeakEntity<Shell>,
    pub owner: WeakEntity<DatabaseView>,
    pub site: SiteUrl,
    pub place: Where,
}

/// Where a value goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    Address(String),
    /// Content, or an entry of another database.
    Content(u64, Option<String>),
    /// An entry of this database.
    Entry(String),
}

impl Ways {
    pub fn go(&self, to: To, window: &mut Window, cx: &mut App) {
        let (place, how) = (self.place, How::of(window.modifiers(), cx));
        match to {
            To::Address(url) => {
                let link = Link::new(url.into(), false).from(place);
                let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.follow_link(&link, how, window, cx);
                };
                with_shell(&self.shell, go, window, cx);
            }
            To::Content(id, entry) => {
                let goal = entry.map(Goal::Entry);
                let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.open_content(id, goal, how, place, window, cx);
                };
                with_shell(&self.shell, go, window, cx);
            }
            To::Entry(id) => {
                let owner = self.owner.clone();
                window.defer(cx, move |window, cx| {
                    let _ = owner.update(cx, |it, cx| it.open_entry(&id, window, cx));
                });
            }
        }
    }

    fn to(&self, it: &Ref) -> Option<To> {
        match it {
            Ref::Page(id) => Some(To::Content(id.parse().ok()?, None)),
            // The API gives a number for another Jira and no address.
            Ref::WorkItem { key, site: None } => {
                Some(To::Address(format!("{}/browse/{key}", self.site)))
            }
            Ref::Entry { id, database: None } => Some(To::Entry(id.clone())),
            Ref::Entry {
                id,
                database: Some(database),
            } => Some(To::Content(database.parse().ok()?, Some(id.clone()))),
            Ref::WorkItem { .. } | Ref::Person(_) | Ref::File(_) => None,
        }
    }
}

/// The text on one line. A line break in one line of text stops the app.
pub fn on_one_line(text: &str) -> SharedString {
    match text.contains(char::is_control) {
        true => text
            .split(char::is_control)
            .filter(|it| !it.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .into(),
        false => text.to_string().into(),
    }
}

/// A value in words, with days as everywhere in Jirst.
pub fn words(database: &Database, field: &Field, value: &Value, zone: Tz) -> String {
    match value {
        Value::Day(day) => day_text(*day),
        Value::Time(time) => time_text(time.to_utc()),
        value => database.text(field, value, zone).into_owned(),
    }
}

impl Data {
    pub fn words(&self, field: &Field, entry: &Entry) -> String {
        words(&self.database, field, entry.value(&field.id), self.zone)
    }

    /// What people call an entry: its first field, also when a view hides that.
    pub fn title(&self, entry: &Entry) -> SharedString {
        let field = self.database.fields.first();
        let title = field.map(|it| self.words(it, entry)).unwrap_or_default();
        match title.trim() {
            "" => "Untitled entry".into(),
            title => on_one_line(title),
        }
    }

    pub fn entry(&self, id: &str) -> Option<&Arc<Entry>> {
        self.database.entries.iter().find(|it| it.id == id)
    }

    /// The only place that a value goes to. `None` for several.
    pub fn only_way(&self, value: &Value) -> Option<To> {
        match value {
            Value::Links(links) => match &links[..] {
                [one] if is_safe_link(&one.url) => Some(To::Address(one.url.clone())),
                _ => None,
            },
            Value::Refs(refs) => match &refs[..] {
                [one] => self.ways.to(one),
                _ => None,
            },
            _ => None,
        }
    }

    /// `id` tells it apart from the same value elsewhere on the screen.
    pub fn draw(&self, id: &str, field: &Field, entry: &Entry, cx: &App) -> AnyElement {
        let value = entry.value(&field.id);
        let muted = cx.roles().text_muted;
        let line = |all: Vec<AnyElement>| {
            let line = h_flex().min_w_0().max_w_full().gap_1().overflow_hidden();
            line.children(all).into_any_element()
        };
        match value {
            Value::Empty => div().into_any_element(),
            Value::Checked(on) => {
                let icon = match on {
                    true => IconName::SquareCheck,
                    false => IconName::Square,
                };
                let icon = Icon::new(icon).small();
                let colour = if *on { cx.roles().accent_text } else { muted };
                icon.text_color(colour).into_any_element()
            }
            Value::Tags(tags) => line(tags.iter().map(|it| tag(it, cx)).collect()),
            Value::Links(links) => {
                let links = links.iter().enumerate().map(|(at, it)| {
                    let to = is_safe_link(&it.url).then(|| To::Address(it.url.clone()));
                    self.way(format!("{id}-{at}"), it.text(), None, to)
                });
                line(links.collect())
            }
            Value::Refs(refs) => {
                let refs = refs.iter().enumerate().map(|(at, it)| {
                    let one = Value::Refs(vec![it.clone()]);
                    let text = self.database.text(field, &one, self.zone);
                    match it {
                        Ref::Person(account) => {
                            let text = on_one_line(&text);
                            let known = self.database.name(it).map(|_| text.clone());
                            let line = h_flex()
                                .min_w_0()
                                .gap_1()
                                .child(person(known, cx).of(Some(account.clone())).tiny())
                                .child(div().min_w_0().truncate().child(text.clone()));
                            // A field in the panel of an entry draws each of them by itself.
                            let id = SharedString::from(format!("{id}-person-{at}"));
                            named(id, Some(account), &text, Tab::Not, line, cx)
                        }
                        Ref::File(_) => {
                            let icon = Icon::new(IconName::Paperclip).xsmall();
                            h_flex()
                                .id(SharedString::from(format!("{id}-file-{at}")))
                                .min_w_0()
                                .gap_1()
                                .child(icon.text_color(muted))
                                .child(name("file", on_one_line(&text)))
                                .into_any_element()
                        }
                        _ => {
                            let icon = match it {
                                Ref::Page(_) => IconName::FileText,
                                Ref::WorkItem { .. } => IconName::SquareCheck,
                                _ => IconName::Database,
                            };
                            self.way(format!("{id}-{at}"), &text, Some(icon), self.ways.to(it))
                        }
                    }
                });
                line(refs.collect())
            }
            Value::Hidden | Value::Unknown(_) => {
                let text = on_one_line(&self.words(field, entry));
                let text = div()
                    .min_w_0()
                    .text_color(muted)
                    .child(name("hidden", text));
                text.into_any_element()
            }
            _ => name("value", on_one_line(&self.words(field, entry))),
        }
    }

    /// Something to press, or only its words when it goes nowhere.
    fn way(&self, id: String, text: &str, icon: Option<IconName>, to: Option<To>) -> AnyElement {
        let text = on_one_line(text);
        let Some(to) = to else {
            return name("nowhere", text);
        };
        let ways = self.ways.clone();
        Button::new(SharedString::from(format!("way-{id}")))
            .link()
            .small()
            .min_w_0()
            .max_w_full()
            .flex_shrink_1()
            // Enter on the cell does it.
            .tab_stop(false)
            .when_some(icon, |it, icon| it.icon(icon))
            .accessibility_label(format!("Open {text}"))
            .child(name("way", text))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                ways.go(to.clone(), window, cx);
            })
            .into_any_element()
    }
}

pub fn tag(it: &Tag, cx: &App) -> AnyElement {
    div()
        // Each has a name of its own, with a tooltip.
        .id(SharedString::from(format!("tag-{}", it.id)))
        .min_w_0()
        .flex_shrink_0()
        .max_w_full()
        .px_1p5()
        .rounded(cx.theme().radius)
        .bg(cx.roles().pressed)
        .text_xs()
        .child(name("tag", on_one_line(&it.label)))
        .into_any_element()
}

/// What kind of field it is, in front of its name.
pub fn icon(kind: &Kind) -> IconName {
    match kind {
        Kind::Text => IconName::Baseline,
        Kind::Summary => IconName::TextQuote,
        Kind::Number => IconName::Hash,
        Kind::Checkbox => IconName::SquareCheck,
        Kind::Date => IconName::Calendar,
        Kind::Tags | Kind::PageLabels => IconName::Tag,
        Kind::Links | Kind::Backlinks => IconName::Link,
        Kind::People => IconName::User,
        Kind::Files => IconName::Image,
        Kind::WorkItems | Kind::WorkItemDetails => IconName::ListChecks,
        Kind::Pages | Kind::PageDetails | Kind::PageStatus => IconName::FileText,
        Kind::Entries | Kind::EntryDetails => IconName::Database,
        Kind::Unknown(_) => IconName::Info,
    }
}

/// A line that says something about the whole, such as why there is nothing.
pub fn says(id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let text = text.into();
    div()
        .id(id)
        .role(gpui_kit::Role::Note)
        .aria_label(text.clone())
        .test_support()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .child(text)
        .into_any_element()
}

pub type Drawn = Rc<Data>;
