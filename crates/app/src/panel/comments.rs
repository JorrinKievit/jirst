//! The comments of a work item, with the replies below them, and the fields to write them in.

use std::{cell::OnceCell, cmp::Reverse, collections::HashMap, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, EntityId, Focusable, FontWeight, IntoElement, Pixels,
    Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    ask::Threads,
    edits::{Change, Edit, EditState, Person},
    model::Account,
    search::Part,
    service,
};
use serde_json::Value;

use super::{
    Content, Open, Panel,
    activity::{Tab, about, line, time},
    time_of, time_text,
};
use crate::{
    edit::comment::{
        About, Before, CommentEditor, CommentEvent, Purpose, Readers, confirm, unfinished,
    },
    theme::ActiveRoles,
    ui::{Hint, name, person, web_link},
};

pub(super) const ORDER: &str = "app.comment_order";
pub(super) const NO_THREAD: &str =
    "An internal note can't be in a thread, so this will be a comment of its own.";

/// Something that has to come into view.
#[derive(Clone, PartialEq)]
pub(super) enum Goal {
    /// The field for a new comment, or the link that is in its place.
    New,
    /// The field to change a comment.
    Changing(EntityId),
    Part(Part),
}

pub(super) struct Comment {
    pub id: String,
    pub(super) author_id: Option<String>,
    pub(super) author: SharedString,
    pub created: Option<DateTime<Utc>>,
    /// When it is another moment.
    edited: Option<DateTime<Utc>>,
    /// The role or group that can see it, if not everyone can.
    only_for: Option<SharedString>,
    /// Whether a customer can see it. Only counts on a request.
    is_public: bool,
    /// The one that this answers, as far as the local copy knows. Jira's word on it is in the
    /// threads.
    parent: Option<String>,
    /// As Jira has it. Reading hundreds of them at once would take too long.
    raw: Value,
    body: OnceCell<Rc<[Block]>>,
}

impl Open {
    /// Brings something into view.
    pub(super) fn show(&mut self, goal: Goal) {
        self.shows = Some(goal);
        self.field_at.set(Bounds::default());
    }
}

impl Comment {
    pub(super) fn body(&self) -> &Rc<[Block]> {
        self.body.get_or_init(|| adf::read(&self.raw).into())
    }

    pub(super) fn links(&self, out: &mut Vec<String>) {
        super::web_links::links_in(&self.raw, out);
    }

    /// `is_request` says whether a customer reads the public ones.
    fn before(&self, is_request: bool) -> Before {
        Before {
            id: self.id.clone(),
            body: self.raw.clone(),
            only_for: self.only_for.clone(),
            readers: match (is_request, self.is_public) {
                (false, _) => Readers::Site,
                (true, true) => Readers::Customer,
                (true, false) => Readers::Us,
            },
            others: Vec::new(),
            is_gone: false,
        }
    }
}

pub(super) fn read(all: Value) -> Vec<Comment> {
    let Value::Array(all) = all else {
        return Vec::new();
    };
    let all = all.into_iter().filter_map(|mut comment| {
        let created = time_of(&comment["created"]);
        let author = comment["author"]["displayName"].as_str();
        let visible = &comment["visibility"];
        let only_for = visible["value"].as_str().or(visible["identifier"].as_str());
        Some(Comment {
            id: comment["id"].as_str()?.into(),
            author_id: comment["author"]["accountId"].as_str().map(Into::into),
            author: author.unwrap_or("Someone").to_string().into(),
            created,
            edited: time_of(&comment["updated"]).filter(|updated| Some(*updated) != created),
            only_for: only_for.map(|who| who.to_string().into()),
            is_public: comment["jsdPublic"].as_bool().unwrap_or(true),
            parent: comment["parentId"].as_str().map(Into::into),
            raw: comment.get_mut("body").map(Value::take).unwrap_or_default(),
            body: OnceCell::new(),
        })
    });
    all.collect()
}

/// The new comments that Jira refused. The local copy leaves those out, but what someone wrote has
/// to stay in sight.
pub(super) fn refused(edits: Vec<Edit>, item: u64, me: &Account) -> Vec<Comment> {
    let all = edits.into_iter().filter(|edit| edit.item == item);
    let all = all.filter(|edit| matches!(edit.state, EditState::Refused { .. }));
    let all = all.filter_map(|edit| match edit.change {
        change if change.is_new_comment() => Some(Comment {
            id: format!("edit-{}", edit.id),
            author_id: Some(me.account_id.clone()),
            author: me.display_name.clone().into(),
            created: Some(edit.made),
            edited: None,
            only_for: None,
            is_public: !matches!(change, Change::AddNote { .. }),
            parent: match &change {
                Change::AddComment { reply_to, .. } => reply_to.clone(),
                _ => None,
            },
            raw: match change {
                Change::AddNote { text } => service::as_document(&text),
                Change::AddComment { body, .. } => body,
                _ => return None,
            },
            body: OnceCell::new(),
        }),
        _ => None,
    });
    all.collect()
}

/// A reply that was just sent stays in its thread until Jira tells where it is.
pub(super) fn keep_threads(now: &mut [Comment], before: &[Comment]) {
    let is_there = |id: &str| now.iter().any(|it| it.id == id);
    let sent: Vec<&Comment> = before
        .iter()
        .filter(|it| is_pending(&it.id) && !is_there(&it.id))
        .collect();
    for comment in now.iter_mut().filter(|it| it.parent.is_none()) {
        let same = before.iter().find(|it| it.id == comment.id);
        let same = same.or_else(|| {
            let mut sent = sent.iter().filter(|it| it.author_id == comment.author_id);
            sent.find(|it| adf::same(&it.raw, &comment.raw)).copied()
        });
        comment.parent = same.and_then(|it| it.parent.clone());
    }
}

/// Whether this comment waits to be sent. The local copy gives it an id of its own.
pub(crate) fn is_pending(id: &str) -> bool {
    id.starts_with("edit-")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Order {
    /// The comment with the newest reply first, as Jira does it.
    Recent,
    Newest,
    Oldest,
}

impl Order {
    pub const ALL: [Order; 3] = [Order::Recent, Order::Newest, Order::Oldest];

    pub fn name(self) -> &'static str {
        match self {
            Order::Recent => "Recent activity",
            Order::Newest => "Newest first",
            Order::Oldest => "Oldest first",
        }
    }

    /// For the setting.
    fn id(self) -> &'static str {
        match self {
            Order::Recent => "recent",
            Order::Newest => "newest",
            Order::Oldest => "oldest",
        }
    }

    pub(super) fn read(setting: Option<String>) -> Order {
        let mut all = Order::ALL.into_iter();
        let found = all.find(|order| Some(order.id()) == setting.as_deref());
        found.unwrap_or(Order::Recent)
    }
}

/// What to draw.
#[derive(Debug, PartialEq)]
pub(super) struct Shown<T = usize> {
    /// Places in the list, and whether each is a reply to the one above it.
    pub rows: Vec<(T, bool)>,
    /// How many aren't in there.
    pub left: usize,
}

/// At least `most` comments when there are as many, in this order. A comment always has all of its
/// replies with it. One that Jira doesn't have yet is always there, because it can need someone,
/// and so is `goal`, the one that a link goes to.
// ponytail: a comment with hundreds of replies draws them all. Then count replies too.
pub(super) fn shown(
    all: &[Comment],
    threads: Option<&Threads>,
    order: Order,
    most: usize,
    goal: Option<&str>,
) -> Shown {
    let places: HashMap<&str, usize> = all
        .iter()
        .enumerate()
        .map(|(at, comment)| (&*comment.id, at))
        .collect();
    let parent = |at: usize| {
        let parent = match threads.and_then(|it| it.get(&all[at].id)) {
            Some(parent) => parent.as_deref()?,
            None => all[at].parent.as_deref()?,
        };
        // Deleting a comment keeps its replies.
        places.get(parent).copied().filter(|parent| *parent != at)
    };
    let top = |mut at: usize| {
        // Not without an end, in case two say that they reply to each other.
        for _ in 0..all.len() {
            match parent(at) {
                Some(parent) => at = parent,
                None => break,
            }
        }
        at
    };
    let mut found: HashMap<usize, Vec<usize>> = HashMap::new();
    for at in 0..all.len() {
        let first = top(at);
        let replies = found.entry(first).or_default();
        if first != at {
            replies.push(at);
        }
    }
    let created = |at: usize| (all[at].created, at);
    let mut found: Vec<(usize, Vec<usize>)> = found.into_iter().collect();
    for (_, replies) in &mut found {
        replies.sort_by_key(|at| created(*at));
    }
    let latest = |(first, replies): &(usize, Vec<usize>)| {
        let last = replies.last().map(|at| created(*at));
        last.max(Some(created(*first)))
    };
    match order {
        Order::Recent => found.sort_by_key(|thread| Reverse(latest(thread))),
        Order::Newest => found.sort_by_key(|(first, _)| Reverse(created(*first))),
        Order::Oldest => found.sort_by_key(|(first, _)| created(*first)),
    }
    let mut rows = Vec::new();
    for (first, replies) in found {
        let has_to_show = |at: &usize| {
            let id = &*all[*at].id;
            is_pending(id) || goal == Some(id)
        };
        let has_to_show = has_to_show(&first) || replies.iter().any(has_to_show);
        if rows.len() >= most && !has_to_show {
            continue;
        }
        rows.push((first, false));
        rows.extend(replies.into_iter().map(|at| (at, true)));
    }
    let left = all.len() - rows.len();
    Shown { rows, left }
}

#[derive(Clone, Copy)]
enum Reply {
    Here,
    /// Jirst doesn't know who would read it.
    InBrowser,
    No,
}

/// What someone can do with a comment.
#[derive(Clone, Copy)]
struct Can {
    edit: bool,
    delete: bool,
    reply: Reply,
}

impl Can {
    /// `can_write` is false when Jirst doesn't know who reads it.
    fn of(comment: &Comment, is_mine: bool, can_write: bool, content: &Content) -> Can {
        let may = &content.may;
        // Jira doesn't have this one yet, so nobody has to allow it.
        let is_ours = is_pending(&comment.id);
        let can = |own, all| can_write && (is_ours || all || is_mine && own);
        Can {
            edit: can(may.edit_own_comments, may.edit_all_comments),
            delete: can(may.delete_own_comments, may.delete_all_comments),
            reply: match (may.comment, can_write) {
                (false, _) => Reply::No,
                (true, true) => Reply::Here,
                (true, false) => Reply::InBrowser,
            },
        }
    }
}

impl Panel {
    pub(super) fn set_order(&mut self, order: Order, cx: &mut Context<Self>) {
        self.order = order;
        self.remember(ORDER, order.id());
        // Others can be the first ones now.
        self.load(cx);
        cx.notify();
    }

    /// The field for a new comment, and what else someone was writing.
    pub(super) fn write_part(
        &self,
        open: &Open,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let is_open = content.closed.is_none();
        let can_write = is_open && content.is_request.is_some();
        let place = (open.shows == Some(Goal::New)).then(|| open.field_at.clone());
        let field = match (&open.new_comment, can_write) {
            (Some(field), true) => field.clone().into_any_element(),
            // Jirst doesn't know who would read it.
            _ => {
                let link = web_link("comment-in-browser", "Comment in browser", self.url());
                h_flex().child(link).into_any_element()
            }
        };
        let writing = open.new_comment.as_ref().filter(|_| can_write);
        let reply = writing.and_then(|field| {
            let (id, is_note) = (field.read(cx).reply_to()?, field.read(cx).is_note());
            let to = content.comments.iter().find(|it| it.id == *id)?;
            let is_apart = is_note || content.is_request == Some(true) && !to.is_public;
            let row = h_flex().flex_wrap().gap_x_2().text_xs();
            let row = row.child(line("replies-to", format!("Replying to {}", to.author), cx));
            Some(match is_apart {
                true => {
                    let link = Part::Comment(to.id.clone()).link(&self.url());
                    let link = web_link("reply-in-browser", "Reply in browser", link).xsmall();
                    row.child(div().min_w_0().child(line("reply-note", NO_THREAD, cx)))
                        .child(link)
                }
                false => {
                    let field = field.clone();
                    let apart = Button::new("reply-apart").ghost().xsmall();
                    row.child(apart.label("Make it a separate comment").on_click(
                        move |_, window, cx| {
                            field.update(cx, |field, cx| {
                                field.set_reply_to(None, cx);
                                // This button is gone.
                                field.focus(window, cx);
                            });
                        },
                    ))
                }
            })
        });
        let field = v_flex()
            .pt_1()
            .gap_2()
            .when_some(place, |it, place| {
                it.on_prepaint(move |bounds, _, _| place.set(bounds))
            })
            .child(field)
            .children(reply);
        // Nobody may lose what they wrote because someone else deleted the comment.
        let gone = open.changing.iter().filter(|it| {
            let before = it.read(cx).before();
            before.is_some_and(|it| it.is_gone)
        });
        let gone = gone.map(|it| div().pt_2().child(it.clone()).into_any_element());
        let gone: Vec<_> = gone.collect();
        let field = is_open.then(|| field.into_any_element());
        field.into_iter().chain(gone).collect()
    }

    pub(super) fn comment(
        &self,
        open: &Open,
        comment: &Comment,
        content: &Content,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.roles().text_muted;
        let is_request = content.is_request == Some(true);
        let can_write = content.closed.is_none() && content.is_request.is_some();
        let time = comment.created.map(|at| time(at, now));
        let edited = comment.edited.map(|at| {
            let whole = format!("Edited {}", time_text(at));
            div()
                .id("edited")
                .aria_label("Edited")
                .test_support()
                .flex_shrink_0()
                .child("Edited")
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        });
        let only_for = comment.only_for.as_ref().map(|who| {
            let text = format!("Only {who} can see this");
            about("only-for", IconName::Lock, text.into())
        });
        let customer = is_request.then(|| match comment.is_public {
            true => about("customer", IconName::Users, "Reply to customer".into()),
            false => about("customer", IconName::Lock, "Internal note".into()),
        });
        let field = open.changing.iter().find(|it| {
            let before = it.read(cx).before();
            before.is_some_and(|it| it.id == comment.id)
        });
        let field = field.cloned();
        let state = match is_pending(&comment.id) {
            true => {
                let state = self
                    .shell
                    .update(cx, |shell, cx| shell.waiting_state(&comment.id, cx));
                state.ok().flatten()
            }
            false => None,
        };
        let (state, is_quiet, can_change) = match state {
            Some(it) => (Some(it.line), it.is_quiet, it.can_change),
            None => (None, false, !is_pending(&comment.id)),
        };
        // Next to the name, so nothing moves when it is done.
        let (quiet, state) = match is_quiet {
            true => (state, None),
            false => (None, state),
        };
        let is_mine = is_pending(&comment.id)
            || comment.author_id.as_ref() == Some(&self.session.account.account_id);
        let can = Can::of(comment, is_mine, can_write, content);
        let has_acts = field.is_none();
        let acts = match can_change {
            true => has_acts.then(|| self.comment_acts(comment, (is_mine, is_request), can, cx)),
            // As high as the buttons, which come back when Jira has it.
            false => (has_acts && is_quiet).then(|| div().h_5().into_any_element()),
        };
        // A refused one is only sent again by "Try again".
        let tick = (has_acts && can.edit && can_change && (is_quiet || !is_pending(&comment.id)))
            .then(|| {
                let (id, from) = (comment.id.clone(), comment.raw.clone());
                // A tick is no choice about who reads one that waits.
                let to_customer = is_request && comment.is_public && !is_pending(&comment.id);
                self.tick(&comment.raw, move |to| Change::EditComment {
                    id: id.clone(),
                    from: from.clone(),
                    to,
                    to_customer,
                })
            });
        let id = SharedString::from(format!("comment-{}", comment.id));
        let row = h_flex()
            .id(id.clone())
            .role(Role::Article)
            .aria_label(match (is_request, comment.is_public) {
                (false, _) => format!("Comment by {}", comment.author),
                (true, true) => format!("Reply to customer by {}", comment.author),
                (true, false) => format!("Internal note by {}", comment.author),
            })
            .test_support()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .child(person(Some(comment.author.clone()), cx).of(comment.author_id.clone())),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .min_h_6()
                            .flex_wrap()
                            .gap_x_2()
                            .text_xs()
                            .text_color(muted)
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(px(280.))
                                    .text_sm()
                                    .text_color(cx.roles().text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name("author", comment.author.clone())),
                            )
                            .children(time)
                            .children(edited)
                            .children(customer)
                            .children(only_for)
                            .children(quiet),
                    )
                    .map(|it| match field {
                        Some(field) => {
                            let is_shown = open.shows == Some(Goal::Changing(field.entity_id()));
                            let place = is_shown.then(|| open.field_at.clone());
                            it.child(
                                div()
                                    .when_some(place, |it, place| {
                                        it.on_prepaint(move |bounds, _, _| place.set(bounds))
                                    })
                                    .child(field),
                            )
                        }
                        None => {
                            let text = self.text(format!("{id}-text"), comment.body());
                            let text = text.map(|it| it.on_tick(tick.flatten()));
                            // As in the field where it was written.
                            it.children(text.map(|text| {
                                match is_request && !comment.is_public {
                                    true => div()
                                        .p_2()
                                        .rounded(cx.theme().radius)
                                        .bg(cx.roles().warning_tint)
                                        .child(text)
                                        .into_any_element(),
                                    false => text.into_any_element(),
                                }
                            }))
                        }
                    })
                    .children(state)
                    .children(acts),
            );
        self.mark_goal(open, Part::Comment(comment.id.clone()), row, cx)
    }

    fn comment_acts(
        &self,
        comment: &Comment,
        (is_mine, is_request): (bool, bool),
        can: Can,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = &comment.id;
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{key}-comment-{id}")))
                .ghost()
                .xsmall()
                .label(text)
                .text_color(cx.roles().text_muted)
        };
        let whose = match is_mine {
            true => "your comment".into(),
            false => format!("the comment by {}", comment.author),
        };
        let is_here = !is_pending(id);
        let in_browser = Part::Comment(id.clone()).link(&self.url());
        let reply = match can.reply {
            _ if !is_here => None,
            Reply::Here => {
                let to = comment.author_id.clone().filter(|_| !is_mine);
                let to = to.map(|id| Person {
                    id,
                    name: comment.author.to_string(),
                    email: None,
                });
                let id = id.clone();
                let reply = button("reply", "Reply")
                    .accessibility_label(format!("Reply to {whose}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.reply(id.clone(), to.clone(), window, cx);
                    }));
                Some(reply.into_any_element())
            }
            Reply::InBrowser => {
                let id = SharedString::from(format!("reply-{id}-in-browser"));
                let link = web_link(id, "Reply in browser", in_browser.clone());
                Some(link.xsmall().ml_1().into_any_element())
            }
            Reply::No => None,
        };
        let more = is_here.then(|| {
            let (panel, part) = (cx.weak_entity(), Part::Comment(id.clone()));
            Button::new(SharedString::from(format!("more-comment-{id}")))
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::Ellipsis).text_color(cx.roles().text_muted))
                .accessibility_label(format!("More actions for {whose}"))
                .hint("More actions")
                .dropdown_menu(move |menu, _, _| {
                    let (panel, part, url) = (panel.clone(), part.clone(), in_browser.clone());
                    let copy = PopupMenuItem::new("Copy link to comment");
                    let react = PopupMenuItem::new("React in browser");
                    menu.item(copy.on_click(move |_, _, cx| {
                        let _ = panel.update(cx, |panel, cx| panel.copy_link(&part, cx));
                    }))
                    .item(react.on_click(move |_, _, cx| cx.open_url(&url)))
                })
        });
        let before = comment.before(is_request);
        let change = button("change", "Edit")
            .accessibility_label(format!("Edit {whose}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_comment(before.clone(), window, cx);
            }));
        let gone = (comment.id.clone(), comment.raw.clone());
        let delete = button("delete", "Delete")
            .accessibility_label(format!("Delete {whose}"))
            .on_click(cx.listener(move |_, _, window, cx| {
                let (panel, (id, from)) = (cx.weak_entity(), gone.clone());
                let act = move |window: &mut Window, cx: &mut App| {
                    let (id, from) = (id.clone(), from.clone());
                    let shell = panel.update(cx, |panel, cx| {
                        // Its button is gone.
                        panel.focus.focus(window, cx);
                        Some((panel.shell.clone(), panel.item()?))
                    });
                    if let Ok(Some((shell, item))) = shell {
                        let change = Change::DeleteComment { id, from };
                        let _ = shell.update(cx, |shell, cx| shell.edit_in(None, item, change, cx));
                    }
                };
                confirm(
                    "Delete this comment?",
                    ("Delete", "Cancel"),
                    act,
                    window,
                    cx,
                );
            }));
        h_flex()
            // The text of the first button lines up with the comment.
            .mx(px(-4.))
            .gap_1()
            .children(reply)
            .children(can.edit.then_some(change))
            .children(can.delete.then_some(delete))
            .children(more)
            .into_any_element()
    }

    // Writing.

    pub(super) fn write(
        &self,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<CommentEditor>> {
        let about = About {
            shell: self.shell.clone(),
            copy: self.copy.clone(),
            board_area: self.board_area.clone(),
            questions: self.questions.clone(),
            item: self.item()?,
            pictures: self.open.as_ref()?.around.clone(),
        };
        let is_request = self.content()?.is_request;
        let field = cx.new(|cx| CommentEditor::new(about, is_request, purpose, window, cx));
        cx.subscribe_in(&field, window, Self::on_comment).detach();
        Some(field)
    }

    /// Makes the field for a new comment, and those with changes that weren't saved.
    pub(super) fn prepare_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref().filter(|it| it.new_comment.is_none()) else {
            return;
        };
        let Some(content) = &open.content else { return };
        if content.is_request.is_none() {
            return;
        }
        let drafts = unfinished(&self.copy, open.view.id);
        let field = self.write(Purpose::New, window, cx);
        let changing = drafts
            .into_iter()
            .filter_map(|it| self.write(Purpose::Change(it), window, cx));
        let changing: Vec<_> = changing.collect();
        if let Some(open) = &mut self.open {
            open.new_comment = field;
            open.changing = changing;
        }
        self.follow_comments(cx);
    }

    /// Lets the fields know what became of their comments: one that was sent has another id, and
    /// one can be gone.
    pub(super) fn follow_comments(&self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(content) = &open.content else { return };
        let is_request = content.is_request.unwrap_or(true);
        if let Some(field) = &open.new_comment {
            field.update(cx, |field, cx| field.set_request(is_request, cx));
        }
        let me = &self.session.account.account_id;
        for field in &open.changing {
            let Some(before) = field.read(cx).before().cloned() else {
                continue;
            };
            let is_waiting = is_pending(&before.id);
            let mine = || {
                let all = content.comments.iter();
                all.filter(|it| !is_pending(&it.id) && it.author_id.as_ref() == Some(me))
            };
            let there = content.comments.iter().find(|it| it.id == before.id);
            let after = match there {
                Some(there) => Before {
                    only_for: there.only_for.clone(),
                    readers: there.before(is_request).readers,
                    is_gone: false,
                    ..before
                },
                None => {
                    let mut arrived = mine().filter(|it| {
                        is_waiting
                            && !before.others.contains(&it.id)
                            && match before.readers {
                                // Jira changes the empty lines of a note.
                                Readers::Us => {
                                    let text = service::as_text(&before.body);
                                    service::is_the_note(&it.raw, &text)
                                }
                                _ => adf::same(&it.raw, &before.body),
                            }
                    });
                    // An earlier one with the same words can have arrived in the meantime.
                    let arrived = arrived.next_back().map(|it| it.before(is_request));
                    arrived.unwrap_or(Before {
                        is_gone: true,
                        ..before
                    })
                }
            };
            field.update(cx, |field, cx| field.set_before(after, cx));
        }
    }

    fn change_comment(&mut self, mut before: Before, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.open.as_ref().and_then(|open| open.content.as_ref());
        if let Some(content) = content.filter(|_| is_pending(&before.id)) {
            // Only now. Later, this one can be among them before we know which one it is.
            let all = content.comments.iter().filter(|it| !is_pending(&it.id));
            before.others = all.map(|it| it.id.clone()).collect();
        }
        let field = self.write(Purpose::Change(before), window, cx);
        let Some((open, field)) = self.open.as_mut().zip(field) else {
            return;
        };
        open.changing.push(field.clone());
        open.show(Goal::Changing(field.entity_id()));
        field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    /// The same as "Reply" at the comment with this id.
    pub(crate) fn reply_to(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.open.as_ref().and_then(|open| open.content.as_ref());
        let comment = content.and_then(|it| it.comments.iter().find(|it| it.id == id));
        let Some(comment) = comment else { return };
        let to = comment.author_id.clone().map(|id| Person {
            id,
            name: comment.author.to_string(),
            email: None,
        });
        self.reply(id.into(), to, window, cx);
    }

    /// Starts a new comment in the thread of this one, that mentions the person.
    fn reply(
        &mut self,
        id: String,
        to: Option<Person>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write_comment(window, cx);
        let Some(open) = &mut self.open else { return };
        if let Some(field) = open.new_comment.clone() {
            field.update(cx, |field, cx| {
                field.reply_inside(window, cx);
                field.set_reply_to(Some(id), cx);
            });
        }
        if let Some((field, to)) = open.new_comment.clone().zip(to) {
            field.update(cx, |field, cx| field.mention(&to, window, cx));
        }
    }

    /// Whether the keyboard is in the field for a new comment.
    pub fn is_writing(&self, window: &Window, cx: &App) -> bool {
        let field = self.open.as_ref().and_then(|it| it.new_comment.as_ref());
        field.is_some_and(|it| it.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    /// Puts the keyboard in the field for a new comment.
    pub fn write_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.looking().tab.has_comments() {
            self.set_tab(Tab::Comments, cx);
        }
        self.prepare_writing(window, cx);
        let Some(open) = &mut self.open else { return };
        open.show(Goal::New);
        match open.new_comment.clone() {
            Some(field) => field.update(cx, |field, cx| field.focus(window, cx)),
            // The link to the browser is there.
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    /// Scrolls to what has to come into view, once it is clear where that is.
    pub(super) fn show_field(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let (field, view) = (open.field_at.get(), open.scroll.bounds());
        if open.shows.is_none() || field.size.height == Pixels::ZERO {
            return;
        }
        open.shows = None;
        let end = -open.scroll.max_offset().y;
        let mut offset = open.scroll.offset();
        let room = px(16.);
        let bottom = view.bottom() - open.covered;
        let (above, below) = (view.top() - field.top(), field.bottom() - bottom);
        // The buttons count most when it doesn't fit.
        let by = match (above > Pixels::ZERO, below > Pixels::ZERO) {
            (_, true) => -(below + room),
            (true, false) => (above + room).min(-below),
            _ => Pixels::ZERO,
        };
        offset.y = (offset.y + by).clamp(end.min(Pixels::ZERO), Pixels::ZERO);
        open.scroll.set_offset(offset);
        cx.notify();
    }

    /// Before the local copy closes.
    pub fn save_drafts(&self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let description = open.description.iter().map(|it| &it.editor);
        let all = open.new_comment.iter().chain(&open.changing);
        for field in all.chain(description) {
            field.update(cx, |field, cx| field.save_draft(cx));
        }
    }

    /// The text in the editor of the description.
    #[cfg(test)]
    pub(crate) fn description_text(&self, cx: &App) -> Option<String> {
        let writing = self.open.as_ref()?.description.as_ref()?;
        Some(writing.editor.read(cx).text(cx))
    }

    /// The same as it would be saved.
    #[cfg(test)]
    pub(crate) fn description_document(&self, cx: &App) -> Option<Value> {
        let writing = self.open.as_ref()?.description.as_ref()?;
        writing.editor.read(cx).document(cx)
    }

    /// Whether the caret in the description is in sight.
    #[cfg(test)]
    pub(crate) fn sees_caret(&self, cx: &App) -> Option<bool> {
        let writing = self.open.as_ref()?.description.as_ref()?;
        Some(writing.editor.read(cx).sees_caret(cx))
    }

    /// Where the caret in the description is.
    #[cfg(test)]
    pub(crate) fn caret(&self, cx: &App) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let writing = self.open.as_ref()?.description.as_ref()?;
        writing.editor.read(cx).caret(cx)
    }

    /// The text in the field for a new comment, or in the one of this comment.
    #[cfg(test)]
    pub(crate) fn written(&self, id: Option<&str>, cx: &App) -> Option<String> {
        let open = self.open.as_ref()?;
        let field = match id {
            None => open.new_comment.as_ref(),
            Some(id) => open.changing.iter().find(|it| {
                let before = it.read(cx).before();
                before.is_some_and(|it| it.id == id)
            }),
        };
        Some(field?.read(cx).text(cx))
    }

    fn on_comment(
        &mut self,
        field: &Entity<CommentEditor>,
        event: &CommentEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.open else { return };
        let is_new = open.new_comment.as_ref() == Some(field);
        if *event == CommentEvent::Opened && is_new {
            open.show(Goal::New);
            return cx.notify();
        }
        if !matches!(event, CommentEvent::Saved | CommentEvent::Left) {
            return;
        }
        if open
            .description
            .as_ref()
            .is_some_and(|it| it.editor == *field)
        {
            return self.left_description(window, cx);
        }
        if !is_new && !open.changing.contains(field) {
            return;
        }
        open.changing.retain(|it| it != field);
        if is_new && *event == CommentEvent::Saved && self.order == Order::Oldest {
            // It is the last one, and stays in view when Jira has it.
            let count = open.content.as_ref().map_or(0, |it| it.comments.len());
            open.view.comments = open.view.comments.max(count + 1);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Comments 1, 2 and so on, a minute after each other.
    fn comments(count: usize) -> Vec<Comment> {
        let all = (1..=count).map(|id| {
            let created = format!("2026-01-01T{:02}:{:02}:00.000+0000", id / 60, id % 60);
            json!({"id": id.to_string(), "created": created})
        });
        read(json!(all.collect::<Vec<_>>()))
    }

    fn threads(replies: &[(&str, &str)]) -> Threads {
        let replies = replies.iter();
        replies
            .map(|(id, to)| (id.to_string(), Some(to.to_string())))
            .collect()
    }

    /// The ids in order, with a `>` in front of replies.
    fn rows(all: &[Comment], threads: Option<&Threads>, order: Order, most: usize) -> Vec<String> {
        let shown = shown(all, threads, order, most, None);
        let row = |(at, is_reply): (usize, bool)| match is_reply {
            true => format!(">{}", all[at].id),
            false => all[at].id.clone(),
        };
        shown.rows.into_iter().map(row).collect()
    }

    #[test]
    fn three_orders() {
        let all = comments(5);
        let threads = threads(&[("5", "1"), ("4", "1")]);
        let rows = |order| rows(&all, Some(&threads), order, 20);
        assert_eq!(rows(Order::Recent), ["1", ">4", ">5", "3", "2"]);
        assert_eq!(rows(Order::Newest), ["3", "2", "1", ">4", ">5"]);
        assert_eq!(rows(Order::Oldest), ["1", ">4", ">5", "2", "3"]);
        // Before Jira told which ones are replies.
        let flat = super::tests::rows(&all, None, Order::Recent, 20);
        assert_eq!(flat, ["5", "4", "3", "2", "1"]);
    }

    #[test]
    fn a_thread_stays_together() {
        let all = comments(5);
        let threads = threads(&[("5", "1"), ("4", "1")]);
        let few = shown(&all, Some(&threads), Order::Recent, 2, None);
        assert_eq!((few.rows.len(), few.left), (3, 2));
        // Unless a link goes there.
        let with_goal = shown(&all, Some(&threads), Order::Recent, 2, Some("2"));
        assert_eq!((with_goal.rows.len(), with_goal.left), (4, 1));
    }

    #[test]
    fn a_sent_reply_stays_in_its_thread() {
        let mut before = comments(3);
        (before[2].id, before[2].parent) = ("edit-9".into(), Some("1".into()));
        let mut now = comments(3);
        keep_threads(&mut now, &before);
        assert_eq!(
            rows(&now, None, Order::Oldest, 20),
            ["1", ">3", "2"],
            "just sent"
        );
        // Also when it is read again, until Jira tells.
        let mut later = comments(3);
        keep_threads(&mut later, &now);
        assert_eq!(rows(&later, None, Order::Oldest, 20), ["1", ">3", "2"]);
        let told = HashMap::from([("3".to_string(), None)]);
        assert_eq!(
            rows(&later, Some(&told), Order::Oldest, 20),
            ["1", "2", "3"]
        );
    }

    #[test]
    fn strange_threads() {
        let all = comments(4);
        // To a deleted comment, to itself, and to each other.
        let threads = threads(&[("1", "99"), ("2", "2"), ("3", "4"), ("4", "3")]);
        let mut rows = rows(&all, Some(&threads), Order::Oldest, 20);
        rows.iter_mut().for_each(|row| *row = row.replace('>', ""));
        rows.sort();
        assert_eq!(rows, ["1", "2", "3", "4"]);
    }
}
