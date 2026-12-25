//! The comments of a work item, with the replies below them, and the fields to write them in.

use std::{cell::OnceCell, cmp::Reverse, collections::HashMap, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, EntityId, FontWeight, IntoElement, Pixels, Role,
    SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        link::Link,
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
    edits::{Change, Edit, EditState},
    model::Account,
};
use serde_json::Value;

use super::{Content, Open, Panel, ROWS, more, part, time_of, time_text, when};
use crate::{
    edit::comment::{About, Before, CommentEditor, CommentEvent, Purpose, confirm, unfinished},
    theme::ActiveRoles,
    ui::{name, person},
};

pub(super) const ORDER: &str = "app.comment_order";

pub(super) struct Comment {
    pub id: String,
    author_id: Option<String>,
    author: SharedString,
    created: Option<DateTime<Utc>>,
    /// When it is another moment.
    edited: Option<DateTime<Utc>>,
    /// The role or group that can see it, if not everyone can.
    only_for: Option<SharedString>,
    /// Whether a customer can see it. Only counts in a service space.
    is_public: bool,
    /// As Jira has it. Reading hundreds of them at once would take too long.
    raw: Value,
    body: OnceCell<Rc<[Block]>>,
}

impl Open {
    /// Brings a field for a comment into view.
    fn show(&mut self, field: Option<EntityId>) {
        self.shows = Some(field);
        self.field_at.set(Bounds::default());
    }
}

impl Comment {
    pub(super) fn body(&self) -> &Rc<[Block]> {
        self.body.get_or_init(|| adf::read(&self.raw).into())
    }

    fn before(&self) -> Before {
        Before {
            id: self.id.clone(),
            body: self.raw.clone(),
            only_for: self.only_for.clone(),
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
        Change::AddComment { body } => Some(Comment {
            id: format!("edit-{}", edit.id),
            author_id: Some(me.account_id.clone()),
            author: me.display_name.clone().into(),
            created: Some(edit.made),
            edited: None,
            only_for: None,
            is_public: true,
            raw: body,
            body: OnceCell::new(),
        }),
        _ => None,
    });
    all.collect()
}

/// Whether this comment waits to be sent. The local copy gives it an id of its own.
pub(super) fn is_pending(id: &str) -> bool {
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
    const ALL: [Order; 3] = [Order::Recent, Order::Newest, Order::Oldest];

    fn name(self) -> &'static str {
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

/// The comments to draw.
#[derive(Debug, PartialEq)]
pub(super) struct Shown {
    /// Places in the list, and whether each is a reply to the one above it.
    pub rows: Vec<(usize, bool)>,
    /// How many aren't in there.
    left: usize,
}

/// At least `most` comments when there are as many, in this order. A comment always has all of its
/// replies with it. One that Jira doesn't have yet is always there, because it can need someone.
// ponytail: a comment with hundreds of replies draws them all. Then count replies too.
pub(super) fn shown(
    all: &[Comment],
    threads: Option<&Threads>,
    order: Order,
    most: usize,
) -> Shown {
    let places: HashMap<&str, usize> = all
        .iter()
        .enumerate()
        .map(|(at, comment)| (&*comment.id, at))
        .collect();
    let parent = |at: usize| {
        let parent = threads?.get(&all[at].id)?.as_deref()?;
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
        let is_new =
            is_pending(&all[first].id) || replies.iter().any(|at| is_pending(&all[*at].id));
        if rows.len() >= most && !is_new {
            continue;
        }
        rows.push((first, false));
        rows.extend(replies.into_iter().map(|at| (at, true)));
    }
    let left = all.len() - rows.len();
    Shown { rows, left }
}

impl Panel {
    pub(super) fn set_order(&mut self, order: Order, cx: &mut Context<Self>) {
        self.order = order;
        self.remember(ORDER, order.id());
        // Others can be the first ones now.
        self.load(cx);
        cx.notify();
    }

    pub(super) fn comments(
        &self,
        open: &Open,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let threads = self.threads.get(&open.view.id);
        let shown = shown(&content.comments, threads, self.order, open.view.comments);
        let names = self.board_area.read(cx).names();
        let is_service = names.is_some_and(|it| it.is_service_space(&content.item.space_key));
        let can_write = !self.goes_to_a_customer(content, cx);
        let now = Utc::now();
        let rows = shown.rows.iter().map(|(at, is_reply)| {
            let comment = &content.comments[*at];
            let row = self.comment(open, comment, is_service, can_write, now, cx);
            div().when(*is_reply, |row| row.pl_8()).child(row)
        });
        let rows: Vec<_> = rows.collect();
        let label = match self.order {
            Order::Oldest => "Show newer comments",
            _ => "Show older comments",
        };
        let more = (shown.left > 0).then(|| {
            let more = more("more-comments", label);
            h_flex()
                .pt_2()
                .child(more.on_click(cx.listener(|this, _, _, cx| {
                    if let Some(open) = &mut this.open {
                        open.view.comments += ROWS;
                    }
                    this.load(cx);
                    cx.notify();
                })))
        });
        let (panel, now) = (cx.weak_entity(), self.order);
        let order = Button::new("comment-order")
            .ghost()
            .xsmall()
            .accessibility_label(format!("Order of comments: {}", now.name()))
            .child(now.name())
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                Order::ALL.into_iter().fold(menu, |menu, order| {
                    let panel = panel.clone();
                    let item = PopupMenuItem::new(order.name()).checked(order == now);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = panel.update(cx, |panel, cx| panel.set_order(order, cx));
                    }))
                })
            });
        let order = (content.comments.len() > 1).then(|| order.into_any_element());
        let no_replies = open.no_replies.map(|why| {
            let line = div().id("no-replies").role(Role::Status).aria_label(why);
            line.text_xs()
                .text_color(cx.roles().text_muted)
                .child(why)
                .test_support()
        });
        let place = (open.shows == Some(None)).then(|| open.field_at.clone());
        let field = match (&open.new_comment, can_write) {
            (Some(field), true) => field.clone().into_any_element(),
            // Jirst can't choose yet whether a customer sees it.
            _ => {
                let link = Link::new("link")
                    .href(self.url())
                    .child("Comment in browser");
                let link = div().id("comment-in-browser").text_sm().child(link);
                link.test_support().into_any_element()
            }
        };
        let field = div()
            .pt_1()
            .when_some(place, |it, place| {
                it.on_prepaint(move |bounds, _, _| place.set(bounds))
            })
            .child(field);
        // Nobody may lose what they wrote because someone else deleted the comment.
        let gone = open.changing.iter().filter(|it| {
            let before = it.read(cx).before();
            before.is_some_and(|it| it.is_gone)
        });
        let gone: Vec<_> = gone.cloned().collect();
        let comments = part("Comments", order, cx)
            .child(field)
            .children(gone.into_iter().map(|it| div().pt_2().child(it)))
            .children(no_replies)
            .when(!rows.is_empty(), |part| {
                part.child(v_flex().pt_3().gap_4().children(rows))
            })
            .children(more);
        Some(comments.into_any_element())
    }

    fn comment(
        &self,
        open: &Open,
        comment: &Comment,
        is_service: bool,
        can_write: bool,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.roles().text_muted;
        let time = comment.created.map(|at| {
            let whole = time_text(at);
            div()
                .id("time")
                .flex_shrink_0()
                .child(when(at, now))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        });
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
        let about = |id: &'static str, icon: IconName, text: SharedString| {
            h_flex()
                .id(id)
                .min_w_0()
                .gap_1()
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .child(Icon::new(icon).size_3().flex_shrink_0())
                .child(name("who", text))
        };
        let only_for = comment.only_for.as_ref().map(|who| {
            let text = format!("Only {who} can see this");
            about("only-for", IconName::Lock, text.into())
        });
        let customer = is_service.then(|| match comment.is_public {
            true => about(
                "customer",
                IconName::ExternalLink,
                "Reply to customer".into(),
            ),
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
                    .update(cx, |shell, cx| shell.comment_state(&comment.id, cx));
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
        let has_acts = is_mine && can_write && field.is_none();
        let acts = match can_change {
            true => has_acts.then(|| self.comment_acts(comment, cx)),
            // As high as the buttons, which come back when Jira has it.
            false => (has_acts && is_quiet).then(|| div().h_5().into_any_element()),
        };
        // A refused one is only sent again by "Try again".
        let tick = (has_acts && can_change && (is_quiet || !is_pending(&comment.id))).then(|| {
            let (id, from) = (comment.id.clone(), comment.raw.clone());
            self.tick(&comment.raw, move |to| Change::EditComment {
                id: id.clone(),
                from: from.clone(),
                to,
            })
        });
        let id = SharedString::from(format!("comment-{}", comment.id));
        h_flex()
            .id(id.clone())
            .role(Role::Article)
            .aria_label(format!("Comment by {}", comment.author))
            .test_support()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .child(person(Some(comment.author.clone()), cx)),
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
                            let is_shown = open.shows == Some(Some(field.entity_id()));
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
                            it.children(text.map(|it| it.on_tick(tick.flatten())))
                        }
                    })
                    .children(state)
                    .children(acts),
            )
            .into_any_element()
    }

    /// What someone can do with a comment of their own.
    fn comment_acts(&self, comment: &Comment, cx: &mut Context<Self>) -> AnyElement {
        let id = &comment.id;
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{key}-comment-{id}")))
                .ghost()
                .xsmall()
                .label(text)
                .text_color(cx.roles().text_muted)
        };
        let before = comment.before();
        let change = button("change", "Edit")
            .accessibility_label("Edit your comment")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_comment(before.clone(), window, cx);
            }));
        let gone = (comment.id.clone(), comment.raw.clone());
        let delete = button("delete", "Delete")
            .accessibility_label("Delete your comment")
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
                        let _ = shell.update(cx, |shell, cx| shell.edit(item, change, cx));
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
            .child(change)
            .child(delete)
            .into_any_element()
    }

    // Writing.

    /// Whether what someone writes here could go to a customer. A space we don't know can be a
    /// service space.
    fn goes_to_a_customer(&self, content: &Content, cx: &App) -> bool {
        let shell = self.shell.upgrade();
        shell.is_none_or(|it| it.read(cx).is_service_space(&content.item.space_key))
    }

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
        let field = cx.new(|cx| CommentEditor::new(about, purpose, window, cx));
        cx.subscribe_in(&field, window, Self::on_comment).detach();
        Some(field)
    }

    /// Makes the field for a new comment, and those with changes that weren't saved.
    pub(super) fn prepare_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref().filter(|it| it.new_comment.is_none()) else {
            return;
        };
        let Some(content) = &open.content else { return };
        if self.goes_to_a_customer(content, cx) {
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
                    is_gone: false,
                    ..before
                },
                None => {
                    let mut arrived = mine().filter(|it| {
                        is_waiting
                            && !before.others.contains(&it.id)
                            && adf::same(&it.raw, &before.body)
                    });
                    // An earlier one with the same words can have arrived in the meantime.
                    let arrived = arrived.next_back().map(Comment::before);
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
        open.show(Some(field.entity_id()));
        field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    /// Puts the keyboard in the field for a new comment.
    pub fn write_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_writing(window, cx);
        let Some(open) = &mut self.open else { return };
        open.show(None);
        match open.new_comment.clone() {
            Some(field) => field.update(cx, |field, cx| field.focus(window, cx)),
            // The link to the browser is there.
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    /// Scrolls to the field that someone went to with its buttons, once it is clear where that is.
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
        let (above, below) = (view.top() - field.top(), field.bottom() - view.bottom());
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

    /// Whether the caret in the description is in sight.
    #[cfg(test)]
    pub(crate) fn sees_caret(&self, cx: &App) -> Option<bool> {
        let writing = self.open.as_ref()?.description.as_ref()?;
        Some(writing.editor.read(cx).sees_caret(cx))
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
            open.show(None);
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
        let shown = shown(all, threads, order, most);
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
        let shown = shown(&all, Some(&threads), Order::Recent, 2);
        assert_eq!((shown.rows.len(), shown.left), (3, 2));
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
