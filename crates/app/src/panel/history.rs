//! What changed on the work item, in words.

use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, HighlightStyle, IntoElement, Role, SharedString, StrikethroughStyle,
    StyledText,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    duration::{self, WorkTime},
    edits::is_new,
    history::{Event, Piece, difference, rename},
    model::{RefKind, Reference},
};
use serde_json::Value;

use super::{
    Content, Open, Panel,
    activity::{Deed, line},
    pictures::can_pass,
    time_text, when,
};
use crate::{
    agents::{AGENT, name_of},
    edit::why,
    theme::ActiveRoles,
    ui::{Lozenge, READING, StatusCategory, name, person, problem},
};

/// A text with more letters shows what was added and removed, instead of the old and the new one.
const LONG: usize = 120;
/// From this many letters on, only the first lines of a change show.
const FOLDED: usize = 500;

/// What Jira told about a work item.
pub(super) struct History {
    pub events: Vec<Happened>,
    /// When Jira told it.
    at: DateTime<Utc>,
}

/// What came of asking Jira.
#[derive(Default)]
pub(super) enum Asked {
    #[default]
    Not,
    /// For this version of the work item.
    Asking(DateTime<Utc>),
    Told(DateTime<Utc>),
    /// Why, and whether it goes by itself when there is a connection.
    Failed(SharedString, bool),
}

/// One change, ready to draw.
pub(super) struct Happened {
    pub at: DateTime<Utc>,
    pub logged: Option<Logged>,
    /// The entry that someone added.
    pub entry: Option<String>,
    who: SharedString,
    who_id: Option<SharedString>,
    /// Such as "changed the status".
    did: SharedString,
    what: What,
}

/// The lines that Jira's history has for one entry of the work log, all at the same moment.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Logged {
    Added,
    Removed,
    /// How much time was in the entry that is removed.
    Entry,
    /// What is logged or left in total. Someone can also change that by itself.
    Totals,
}

enum What {
    Nothing,
    One(Shown),
    Both(Shown, Shown),
    Long {
        from: String,
        to: String,
        /// Comparing takes a moment, so only once it is on the screen.
        pieces: OnceCell<Rc<[Piece]>>,
    },
}

enum Shown {
    Text(SharedString),
    /// There was none.
    Empty(&'static str),
    Status(SharedString, StatusCategory),
    Person(SharedString, Option<SharedString>),
}

impl Shown {
    fn words(&self) -> &str {
        match self {
            Shown::Text(text) | Shown::Status(text, _) | Shown::Person(text, _) => text,
            Shown::Empty(text) => text,
        }
    }

    fn draw(&self, cx: &App) -> AnyElement {
        match self {
            Shown::Text(text) => div().min_w_0().child(text.clone()).into_any_element(),
            Shown::Empty(text) => {
                let text = div().child(*text);
                text.text_color(cx.roles().text_muted).into_any_element()
            }
            Shown::Status(text, category) => {
                Lozenge::new(text.clone(), *category).into_any_element()
            }
            Shown::Person(text, id) => h_flex()
                .min_w_0()
                .gap_1p5()
                .child(person(Some(text.clone()), cx).of(id.clone()))
                .child(name("person", text.clone()))
                .into_any_element(),
        }
    }
}

/// Things that come and go, instead of a field with a value.
fn thing(field: &str) -> Option<&'static str> {
    Some(match field {
        "Link" => "a link",
        "RemoteWorkItemLink" | "RemoteIssueLink" => "a web link",
        "attachment" | "Attachment" => "an attachment",
        "child" | "subtask" => "a child item",
        "WorklogId" => "a work log entry",
        "WorklogTimeSpent" => "logged time",
        _ => return None,
    })
}

/// The name of a field in the middle of a sentence. "Due date" loses its capital there, and "Story
/// Points" and "SLA" keep theirs.
fn in_sentence(name: &str) -> String {
    let mut letters = name.chars();
    match letters.next() {
        Some(first) if !letters.as_str().chars().any(char::is_uppercase) => {
            first.to_lowercase().chain(letters).collect()
        }
        _ => name.into(),
    }
}

/// What the site knows, to say it in our own form.
struct Site<'a> {
    fields: &'a [Reference],
    statuses: &'a [Reference],
    time: &'a WorkTime,
    /// By session, the account and name of its agent.
    agents: HashMap<&'a str, (&'a str, SharedString)>,
}

impl Site<'_> {
    /// What an agent did. Jira has the id of the session as the field, and JSON as the value.
    fn of_agent(&self, event: &Event) -> Happened {
        let value = event.to_id.as_deref().unwrap_or_default();
        let value: Value = serde_json::from_str(value).unwrap_or_default();
        let did = match value["eventType"].as_str() {
            Some("STARTED") => Some("started working"),
            Some("COMPLETED") => Some("finished"),
            Some("FAILED") => Some("failed"),
            _ => None,
        };
        let agent = self.agents.get(&*event.field);
        let (who, did) = match did {
            Some(did) => (agent.map_or("An agent".into(), |it| it.1.clone()), did),
            None => ("Agent session".into(), "changed"),
        };
        Happened {
            at: event.at,
            logged: None,
            entry: None,
            who,
            who_id: agent.map(|it| it.0.to_string().into()),
            did: did.into(),
            what: What::Nothing,
        }
    }

    fn read(&self, event: Event) -> Happened {
        if event.name == "AgentSession" {
            return self.of_agent(&event);
        }
        let field = &*event.field;
        let known = self.fields.iter().find(|it| it.id == field);
        let schema = known.map(|it| &it.json["schema"]);
        let kind = schema
            .and_then(|it| it["type"].as_str())
            .unwrap_or_default();
        let custom = schema
            .and_then(|it| it["custom"].as_str())
            .unwrap_or_default();
        let who_id = Some(event.by.id).filter(|id| !id.is_empty());
        let who_id = who_id.map(Into::into);
        let who = match event.by.name.is_empty() {
            true => "Someone".into(),
            false => event.by.name.into(),
        };
        let shown = |text: Option<&String>, id: Option<&String>| {
            let Some(text) = text else {
                return Shown::Empty(match (field, kind) {
                    ("assignee", _) => "Unassigned",
                    (_, "user") => "Nobody",
                    _ => "None",
                });
            };
            let whole = || SharedString::from(text.clone());
            match (field, kind) {
                ("status", _) => {
                    let is_it = |it: &&Reference| match id {
                        Some(id) => it.id == *id,
                        None => it.name == *text,
                    };
                    let status = self.statuses.iter().find(is_it);
                    // Grey would say "To do".
                    let Some(status) = status else {
                        return Shown::Text(whole());
                    };
                    let name = status.name.clone().into();
                    let key = status.json["statusCategory"]["key"].as_str();
                    Shown::Status(name, StatusCategory::of(key))
                }
                ("assignee" | "reporter" | "creator", _) | (_, "user") => {
                    Shown::Person(whole(), id.map(|id| id.clone().into()))
                }
                ("timeoriginalestimate" | "timeestimate" | "timespent", _) => {
                    let time = text.parse().map(|it| duration::write(it, self.time));
                    Shown::Text(time.map_or_else(|_| whole(), Into::into))
                }
                (_, "date") => Shown::Text(day(text).unwrap_or_else(whole)),
                (_, "datetime") => {
                    let at = jirst_core::facts::time(text).map(|at| time_text(at).into());
                    Shown::Text(at.or_else(|| day(text)).unwrap_or_else(whole))
                }
                _ => Shown::Text(whole()),
            }
        };
        let (from, to) = (event.from.as_ref(), event.to.as_ref());
        let (from_id, to_id) = (event.from_id.as_ref(), event.to_id.as_ref());
        let is_long = [from, to].into_iter().flatten();
        let is_long = is_long
            .into_iter()
            .any(|it| it.contains('\n') || it.chars().count() > LONG);
        let what = match (from, to) {
            // It is only a number.
            _ if field == "WorklogId" => What::Nothing,
            _ if is_long => What::Long {
                from: event.from.clone().unwrap_or_default(),
                to: event.to.clone().unwrap_or_default(),
                pieces: OnceCell::new(),
            },
            (None, None) => What::Nothing,
            // "Ranked higher" says it all.
            (None, Some(_)) if custom.ends_with("gh-lexo-rank") => What::One(shown(to, None)),
            (one, None) | (None, one) if thing(field).is_some() => What::One(shown(one, None)),
            _ => What::Both(shown(from, from_id), shown(to, to_id)),
        };
        let did = match (thing(field), from, to) {
            (Some(thing), None, Some(_)) => format!("added {thing}"),
            (Some(thing), Some(_), None) => format!("removed {thing}"),
            (Some(thing), ..) => format!("changed {thing}"),
            (None, ..) => match field {
                "IssueParentAssociation" => "changed the parent".into(),
                _ => format!("changed the {}", in_sentence(&event.name)),
            },
        };
        Happened {
            entry: event.to.clone().filter(|_| field == "WorklogId"),
            logged: match (field, from, to) {
                ("WorklogId", None, _) => Some(Logged::Added),
                ("WorklogId", _, None) => Some(Logged::Removed),
                ("WorklogTimeSpent", ..) => Some(Logged::Entry),
                ("timespent" | "timeestimate", ..) => Some(Logged::Totals),
                _ => None,
            },
            at: event.at,
            who,
            who_id,
            did: did.into(),
            what,
        }
    }
}

fn day(text: &str) -> Option<SharedString> {
    let day: NaiveDate = text.get(..10)?.parse().ok()?;
    Some(day.format("%-d %b %Y").to_string().into())
}

impl Happened {
    fn pieces(from: &str, to: &str, pieces: &OnceCell<Rc<[Piece]>>) -> Rc<[Piece]> {
        let compare = || difference(from, to).into();
        pieces.get_or_init(compare).clone()
    }

    fn label(&self) -> String {
        let start = format!("{} {}", self.who, self.did);
        match &self.what {
            What::Nothing => start,
            What::One(one) => format!("{start}: {}", one.words()),
            What::Both(from, to) => format!("{start} from {} to {}", from.words(), to.words()),
            What::Long { from, to, pieces } => {
                let pieces = Happened::pieces(from, to, pieces);
                let words = pieces.iter().filter_map(|piece| match piece {
                    Piece::Same(_) => None,
                    Piece::Removed(text) => Some(format!("Removed: {}", text.trim())),
                    Piece::Added(text) => Some(format!("Added: {}", text.trim())),
                });
                format!("{start}. {}", words.collect::<Vec<_>>().join(". "))
            }
        }
    }
}

/// What was added is on green, and what was removed on red with a line through it, so it doesn't
/// depend on colour.
fn compared(pieces: &[Piece], cx: &App) -> StyledText {
    let roles = cx.roles();
    let mut all = String::new();
    let mut styles: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for piece in pieces {
        let start = all.len();
        let (text, style) = match piece {
            Piece::Same(text) => (text, None),
            Piece::Removed(text) => (
                text,
                Some(HighlightStyle {
                    color: Some(roles.danger),
                    background_color: Some(roles.danger_tint),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        ..StrikethroughStyle::default()
                    }),
                    ..HighlightStyle::default()
                }),
            ),
            Piece::Added(text) => (
                text,
                Some(HighlightStyle {
                    color: Some(roles.success),
                    background_color: Some(roles.success_tint),
                    ..HighlightStyle::default()
                }),
            ),
        };
        all += text;
        // A line through the space after a word looks like a hyphen.
        let end = start + text.trim_end().len();
        styles.extend(style.map(|style| (start..end, style)));
    }
    StyledText::new(all).with_highlights(styles)
}

impl Open {
    /// What someone has to know about how new it is.
    pub(super) fn history_note(&self, now: DateTime<Utc>) -> Option<String> {
        match (&self.asked_history, &self.history) {
            (Asked::Failed(why, _), Some(history)) => Some(format!(
                "The history is from {}. {why}",
                when(history.at, now)
            )),
            (Asked::Failed(why, _), None) => Some(why.to_string()),
            _ => None,
        }
    }

    pub(super) fn is_asking_history(&self) -> bool {
        self.history.is_none() && matches!(self.asked_history, Asked::Asking(_))
    }
}

impl Panel {
    /// Reads the history from the local copy, and asks Jira for a newer one when the work item
    /// changed since.
    pub(super) fn ask_history(&mut self, cx: &mut Context<Self>) {
        if !self.looking().tab.has_history() {
            return;
        }
        let Some(open) = &self.open else { return };
        let Some(content) = &open.content else { return };
        // Jira doesn't count what an agent does as a change.
        let last = content.agents.first().map(|it| it.session.changed);
        let version = content.item.updated.max(last.unwrap_or_default());
        let id = open.view.id;
        if is_new(id) {
            // Jira doesn't have it yet.
            return;
        }
        if open.history.is_none() {
            let stored = {
                let store = self.copy.store.borrow();
                store.as_ref().and_then(|store| {
                    // It says itself when nobody asked for it yet.
                    let events = store.history(id).ok()??;
                    Some((events, store.history_at(id).ok()??))
                })
            };
            if let Some((events, at)) = stored {
                self.keep_history(events, at, cx);
            }
        }
        let Some(open) = &mut self.open else { return };
        if matches!(open.asked_history, Asked::Asking(of) | Asked::Told(of) if of == version) {
            return;
        }
        open.asked_history = Asked::Asking(version);
        let asking = self.ask(move |questions| questions.history(id), cx);
        let asking = cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                let asked = this.open.as_ref().map(|it| &it.asked_history);
                if !matches!(asked, Some(Asked::Asking(of)) if *of == version) {
                    // Jira was asked again for a newer version.
                    return;
                }
                match answer {
                    Ok(events) => {
                        this.keep_history(events, Utc::now(), cx);
                        if let Some(open) = &mut this.open {
                            open.asked_history = Asked::Told(version);
                        }
                    }
                    Err(error) => {
                        let Some(open) = &mut this.open else { return };
                        let text = match can_pass(&error) {
                            true if open.history.is_some() => {
                                "Newer changes need a connection".into()
                            }
                            true => "History needs a connection the first time".into(),
                            false => format!("Jira didn't give the history: {}", why(&error)),
                        };
                        open.is_incomplete |= can_pass(&error);
                        open.asked_history = Asked::Failed(text.into(), can_pass(&error));
                    }
                }
                cx.notify();
            });
        });
        if let Some(open) = &mut self.open {
            open.loading.push(asking);
        }
    }

    /// Why there is no history, or none of today.
    pub(super) fn history_line(
        &self,
        open: &Open,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let text = open.history_note(now)?;
        if !matches!(open.asked_history, Asked::Failed(_, false)) {
            return Some(line("history-note", text, cx));
        }
        let again = Button::new("ask-history-again")
            .link()
            .small()
            .label("Try again")
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(open) = &mut this.open {
                    open.asked_history = Asked::Not;
                }
                this.ask_history(cx);
                cx.notify();
            }));
        let note = div().id("history-note").role(Role::Alert);
        let note = note.aria_label(text.clone()).test_support();
        let note = note.child(problem(text, cx));
        let line = v_flex().items_start().gap_1().child(note).child(again);
        Some(line.into_any_element())
    }

    fn keep_history(&mut self, mut events: Vec<Event>, at: DateTime<Utc>, cx: &App) {
        let fields = self.fields.as_deref().unwrap_or_default();
        rename(&mut events, fields);
        // Jira writes changing an entry of the work log down as adding it once more.
        let mut entries = HashSet::new();
        for event in events.iter_mut().filter(|it| it.field == "WorklogId") {
            if event.from.is_none() && !entries.insert(event.to.clone()) {
                event.from.clone_from(&event.to);
            }
        }
        let (statuses, time) = {
            let store = self.copy.store.borrow();
            let statuses = store
                .as_ref()
                .and_then(|it| it.references(RefKind::Status).ok());
            let time = store.as_ref().and_then(|it| it.work_time().ok());
            (statuses.unwrap_or_default(), time.unwrap_or_default())
        };
        let agents = self.content().into_iter().flat_map(|it| &it.agents);
        let agents = agents.map(|it| {
            let agent = &*it.session.agent;
            let name = name_of(agent, cx).unwrap_or(AGENT.into());
            (&*it.session.id, (agent, name))
        });
        let site = Site {
            fields,
            statuses: &statuses,
            time: &time,
            agents: agents.collect(),
        };
        let events = events.into_iter().map(|it| site.read(it)).collect();
        if let Some(open) = &mut self.open {
            open.history = Some(History { events, at });
        }
    }

    pub(super) fn event(
        &self,
        open: &Open,
        at: usize,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(event) = open.history.as_ref().and_then(|it| it.events.get(at)) else {
            return div().into_any_element();
        };
        let below = match &event.what {
            What::Nothing => None,
            What::One(one) => Some(div().text_sm().child(one.draw(cx)).into_any_element()),
            What::Both(from, to) => {
                let arrow = Icon::new(IconName::ArrowRight).xsmall().flex_shrink_0();
                let line = h_flex().flex_wrap().gap_x_1p5().gap_y_1().text_sm();
                let line = line
                    .child(from.draw(cx))
                    .child(arrow.text_color(cx.roles().text_muted))
                    .child(to.draw(cx));
                Some(line.into_any_element())
            }
            What::Long { from, to, pieces } => {
                let pieces = Happened::pieces(from, to, pieces);
                let length: usize = pieces
                    .iter()
                    .map(|it| match it {
                        Piece::Same(text) | Piece::Removed(text) | Piece::Added(text) => text.len(),
                    })
                    .sum();
                let is_folded = length > FOLDED && !open.unfolded.contains(&at);
                let label = if is_folded { "Show all" } else { "Show less" };
                let fold = (length > FOLDED).then(|| {
                    Button::new(("fold-event", at))
                        .link()
                        .xsmall()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(open) = &mut this.open
                                && !open.unfolded.remove(&at)
                            {
                                open.unfolded.insert(at);
                            }
                            cx.notify();
                        }))
                });
                let text = div()
                    .text_sm()
                    .line_height(relative(READING))
                    .when(is_folded, |it| it.line_clamp(6).text_ellipsis())
                    .child(compared(&pieces, cx));
                let text = v_flex().gap_1().child(text);
                Some(text.child(h_flex().children(fold)).into_any_element())
            }
        };
        let deed = Deed {
            id: format!("event-{at}").into(),
            who: event.who.clone(),
            who_id: event.who_id.clone(),
            did: event.did.clone(),
            at: Some(event.at),
            label: event.label().into(),
        };
        let below = below.into_iter().collect();
        deed.draw(Vec::new(), below, now, cx).into_any_element()
    }

    /// Jira's history starts after this.
    pub(super) fn created(&self, content: &Content, now: DateTime<Utc>, cx: &App) -> AnyElement {
        let who_id = content.item.fields["creator"]["accountId"].as_str();
        let who = content.item.fields["creator"]["displayName"].as_str();
        let who = SharedString::from(who.unwrap_or("Someone").to_string());
        let did = "created the work item";
        let deed = Deed {
            id: "created".into(),
            label: format!("{who} {did}").into(),
            who,
            who_id: who_id.map(|id| id.to_string().into()),
            did: did.into(),
            at: content.created,
        };
        deed.draw(Vec::new(), Vec::new(), now, cx)
            .into_any_element()
    }
}
