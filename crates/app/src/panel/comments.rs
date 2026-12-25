//! The comments of a work item, with the replies below them.

use std::{cell::OnceCell, cmp::Reverse, collections::HashMap, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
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
};
use serde_json::Value;

use super::{Content, Open, Panel, ROWS, more, part, time_of, time_text, when};
use crate::{
    theme::ActiveRoles,
    ui::{name, person},
};

pub(super) const ORDER: &str = "app.comment_order";

pub(super) struct Comment {
    pub id: String,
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

impl Comment {
    pub(super) fn body(&self) -> &Rc<[Block]> {
        self.body.get_or_init(|| adf::read(&self.raw).into())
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
/// replies with it.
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
        if rows.len() >= most {
            break;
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
        if content.comments.is_empty() {
            return None;
        }
        let threads = self.threads.get(&open.view.id);
        let shown = shown(&content.comments, threads, self.order, open.view.comments);
        let names = self.board_area.read(cx).names();
        let is_service = names.is_some_and(|it| it.is_service_space(&content.item.space_key));
        let now = Utc::now();
        let rows = shown.rows.iter().map(|(at, is_reply)| {
            let comment = &content.comments[*at];
            let row = self.comment(comment, is_service, now, cx);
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
        let comments = part("Comments", order, cx)
            .children(no_replies)
            .child(v_flex().pt_1().gap_4().children(rows))
            .children(more);
        Some(comments.into_any_element())
    }

    fn comment(
        &self,
        comment: &Comment,
        is_service: bool,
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
                            .children(only_for),
                    )
                    .children(self.text(format!("{id}-text"), comment.body())),
            )
            .into_any_element()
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
