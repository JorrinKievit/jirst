//! What agents did on the work item, and what they do now.

use std::collections::HashMap;

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    agents::{Session, Start, current},
    edits::{Change, Edit, Person},
    jql::Names,
    model::{Account, WorkItem},
};

use super::{
    Content, Open, Panel,
    comments::Comment,
    fields::{Field, How, Value},
    more, part,
};
use crate::{
    agents::{AGENT, name_of},
    board::{
        BoardArea,
        face::{agent_pill, agent_sign},
    },
    shell::ago,
    theme::ActiveRoles,
    ui::{name, person},
};

/// How many show before "Show all".
const FIRST: usize = 3;

/// A session and who started it.
pub(super) struct Shown {
    pub session: Session,
    by: SharedString,
    /// The name of them, also when that is you.
    who: Option<SharedString>,
}

/// The sessions of a work item, with the names of people that are known without asking.
pub(super) fn read(
    item: &WorkItem,
    comments: &[Comment],
    me: &Account,
    area: &BoardArea,
) -> Vec<Shown> {
    let sessions = jirst_core::agents::of(item);
    if sessions.is_empty() {
        return Vec::new();
    }
    let mut people: HashMap<String, SharedString> = area
        .people_in(&item.space_key)
        .into_iter()
        .map(|it| (it.id, it.name.into()))
        .collect();
    let authors = comments.iter();
    people.extend(authors.filter_map(|it| Some((it.author_id.clone()?, it.author.clone()))));
    let on_it = ["assignee", "reporter", "creator"].map(|field| Person::of(&item.fields[field]));
    people.extend(
        on_it
            .into_iter()
            .flatten()
            .map(|it| (it.id, it.name.into())),
    );
    people.insert(me.account_id.clone(), me.display_name.clone().into());
    let shown = |session: Session| {
        let by = session.by.as_deref();
        let who = by.and_then(|by| people.get(by).cloned());
        Shown {
            by: match by == Some(&me.account_id) {
                true => "you".into(),
                false => who.clone().unwrap_or("someone".into()),
            },
            who,
            session,
        }
    };
    sessions.into_iter().map(shown).collect()
}

/// Puts what agents do in the fields: who the agent that is the assignee works with, as Jira does
/// it, and the field of the sessions, which the fields themselves leave out.
pub(super) fn into_fields(
    fields: &mut Vec<Field>,
    agents: &[Shown],
    edits: &[Edit],
    item: u64,
    me: &Account,
    names: Option<&Names>,
    cx: &App,
) {
    let assignee = fields.iter_mut().find(|it| it.id == "assignee");
    if let Some(Value::People(all)) = assignee.and_then(|it| it.value.as_mut())
        && let Some(agent) = all.first_mut().filter(|it| name_of(&it.id, cx).is_some())
    {
        // Jira hasn't started one yet for whoever assigned it a moment ago.
        let is_mine = edits.iter().any(|it| {
            it.item == item
                && matches!(&it.change, Change::Assignee { to: Some(to), .. } if to.id == agent.id)
        });
        let of_agent = agents.iter().find(|it| *it.session.agent == *agent.id);
        let with = match is_mine {
            true => Some(me.display_name.clone().into()),
            false => of_agent.and_then(|it| it.who.clone()),
        };
        if let Some(with) = with {
            agent.name = format!("{} with {with}", agent.name);
        }
    }
    let Some((id, names)) = names.and_then(|it| Some((it.sessions_field()?, it))) else {
        return;
    };
    // What each of them did last.
    let mut last: Vec<Session> = Vec::new();
    for it in agents {
        if !last.iter().any(|known| known.agent == it.session.agent) {
            last.push(it.session.clone());
        }
    }
    if last.is_empty() {
        return;
    }
    let place = fields.iter().position(|it| it.id == "assignee");
    let field = Field {
        id: id.into(),
        name: names.field_name(id).to_string().into(),
        value: Some(Value::Agents(last)),
        how: How::Plain,
        estimate_of: None,
        is_pinned: false,
        part: None,
        inherited: None,
    };
    fields.insert(place.map_or(0, |it| it + 1), field);
}

/// What an agent does now, for next to the status.
pub(super) fn now(content: &Content, cx: &App) -> Option<AnyElement> {
    let is_done = content.item.fields["status"]["statusCategory"]["key"] == "done";
    let all: Vec<Session> = content.agents.iter().map(|it| it.session.clone()).collect();
    let session = current(&all, is_done, Utc::now())?;
    Some(agent_pill(session, cx))
}

/// Nothing when no agent did anything.
pub(super) fn render(
    open: &Open,
    content: &Content,
    cx: &mut Context<Panel>,
) -> Option<AnyElement> {
    if content.agents.is_empty() {
        return None;
    }
    let now = Utc::now();
    let count = content.agents.len();
    let shown = if open.all_agents { count } else { FIRST };
    let lines = content
        .agents
        .iter()
        .take(shown)
        .enumerate()
        .map(|(at, it)| {
            let session = &it.session;
            let agent = name_of(&session.agent, cx).unwrap_or(AGENT.into());
            let start = match session.start {
                Start::Assigned => "Assigned",
                Start::Moved => "Moved",
                Start::Mentioned => "Mentioned",
                Start::Other => "Started",
            };
            let about = format!("{start} by {}, {}", it.by, ago(session.changed, now));
            let state = session.state.words();
            h_flex()
                .id(("session", at))
                .role(Role::ListItem)
                .aria_label(format!("{agent}: {state}. {about}"))
                .py_1()
                .gap_2()
                .text_sm()
                .child(
                    person(Some(agent.clone()), cx).of(Some(SharedString::from(&*session.agent))),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(name("agent-name", agent))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.roles().text_muted)
                                .child(about),
                        ),
                )
                .child(div().flex_shrink_0().child(agent_sign(session, cx)))
                .test_support()
        });
    let lines: Vec<_> = lines.collect();
    // Jira's own page has the chat with an agent.
    let chat = Button::new("open-chat")
        .ghost()
        .small()
        .icon(IconName::ExternalLink)
        .label("Open chat")
        .tooltip("Opens the work item in the browser")
        .on_click(cx.listener(|this, _, _, cx| cx.open_url(&this.url())));
    let talk = can_talk(content).then(|| {
        Button::new("talk-to-agent")
            .ghost()
            .small()
            .icon(IconName::MessageSquare)
            .label("Mention")
            .tooltip("Writes a comment that mentions the agent")
            .on_click(cx.listener(|this, _, window, cx| this.talk_to_agent(window, cx)))
    });
    let acts = h_flex().flex_shrink_0().children(talk).child(chat);
    let all = (count > shown).then(|| {
        let button = more("all-agents", format!("Show all {count}"));
        h_flex().child(button.on_click(cx.listener(|this, _, _, cx| {
            if let Some(open) = &mut this.open {
                open.all_agents = true;
            }
            cx.notify();
        })))
    });
    let list = v_flex()
        .id("sessions")
        .role(Role::List)
        .aria_label("Agents")
        .children(lines);
    let section = part("Agents", Some(acts.into_any_element()), cx).child(list);
    Some(section.children(all).into_any_element())
}

/// An internal note on a request is plain text, and a mention in that wakes nobody.
fn can_talk(content: &Content) -> bool {
    content.closed.is_none() && content.is_request == Some(false)
}

impl Panel {
    /// Starts a comment that mentions the agent of the newest session.
    pub(crate) fn talk_to_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(content) = self.content().filter(|it| can_talk(it)) else {
            return;
        };
        let Some(newest) = content.agents.first() else {
            return;
        };
        let id = &*newest.session.agent;
        let agent = Person {
            id: id.into(),
            name: name_of(id, cx).unwrap_or(AGENT.into()).into(),
            email: None,
        };
        self.write_comment(window, cx);
        let field = self.open.as_ref().and_then(|open| open.new_comment.clone());
        if let Some(field) = field {
            field.update(cx, |field, cx| field.mention(&agent, window, cx));
        }
    }
}
