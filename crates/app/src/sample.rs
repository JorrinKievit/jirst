//! A board and a work item panel with made-up data, to judge the design system on a real screen.

use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, IntoElement, Render, SharedString, Window,
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        menu::{DropdownMenu, PopupMenuItem},
        progress::Progress,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};

use jirst_core::board::Face;

use crate::{
    board::card::{Card, CardContent, CardState},
    theme::ActiveRoles,
    ui::{
        ColumnHeader, Limit, Lozenge, Priority, READING, StatusCategory, WorkType, chosen, column,
        name, person, section,
    },
};

struct Column {
    name: &'static str,
    category: StatusCategory,
    limit: Limit,
    cards: Vec<CardContent>,
}

pub struct SampleBoard {
    columns: Vec<Column>,
    /// Key of the work item in the panel.
    open: Option<SharedString>,
    only_mine: bool,
    recent: bool,
    search: Entity<InputState>,
    comment: Entity<InputState>,
}

pub const PEOPLE: [&str; 4] = [
    "Ines Okafor",
    "Tomasz Lindqvist",
    "Aleksandra Wiśniewska-Kowalczyk van den Heuvel",
    "Bo Li",
];

fn card(
    number: u32,
    summary: &'static str,
    work_type: WorkType,
    priority: Priority,
    who: Option<usize>,
    parent: Option<(WorkType, &'static str)>,
) -> CardContent {
    CardContent {
        key: format!("FERRY-{number}").into(),
        summary: summary.into(),
        work_type,
        priority: Some((priority, priority.name().into())),
        assignee: who.map(|index| PEOPLE[index].into()),
        assignee_id: None,
        parent: parent.map(|(kind, name)| (kind, name.into())),
        parent_colour: parent.map(|(_, name)| match name {
            "Summer timetable" => "dark_teal".into(),
            _ => "purple".into(),
        }),
        is_done: false,
        href: None,
        subtasks: Vec::new(),
        face: Face::default(),
        picture: None,
        linked: None,
    }
}

fn columns() -> Vec<Column> {
    use Priority::*;
    use WorkType::*;
    let tickets = Some((Epic, "Tickets on your phone"));
    let summer = Some((Epic, "Summer timetable"));
    let done = |mut card: CardContent| {
        card.is_done = true;
        card
    };
    let no_limit = Limit::default();
    vec![
        Column {
            name: "To do",
            category: StatusCategory::ToDo,
            limit: no_limit,
            cards: vec![
                card(
                    214,
                    "Show the next three departures on the start screen",
                    Story,
                    High,
                    Some(0),
                    summer,
                ),
                card(
                    209,
                    "Ticket scanner reads a torn code as valid",
                    Bug,
                    Highest,
                    Some(1),
                    tickets,
                ),
                card(
                    221,
                    "Ask harbour staff which delays they announce by hand",
                    Task,
                    Medium,
                    None,
                    None,
                ),
                card(
                    198,
                    "Passengers who booked for a group want to send each ticket to the right person, also when that person has no account",
                    Story,
                    Medium,
                    Some(2),
                    tickets,
                ),
                card(
                    225,
                    "Rename “Quay” to “Pier”",
                    Subtask,
                    Lowest,
                    Some(3),
                    Some((Story, "Show the next three departures on the start screen")),
                ),
                card(
                    230,
                    "Night boats are missing on the island page",
                    Bug,
                    High,
                    None,
                    summer,
                ),
                card(
                    231,
                    "Move the old timetable to the archive",
                    Task,
                    Low,
                    Some(1),
                    summer,
                ),
                card(
                    233,
                    "Print the ticket code larger",
                    Story,
                    Low,
                    Some(0),
                    tickets,
                ),
            ],
        },
        Column {
            name: "In progress",
            category: StatusCategory::InProgress,
            limit: Limit {
                min: None,
                max: Some(3),
            },
            cards: vec![
                card(
                    187,
                    "Buy a return ticket in one go",
                    Story,
                    High,
                    Some(0),
                    tickets,
                ),
                card(
                    202,
                    "Boats after midnight show up on the wrong day",
                    Bug,
                    Highest,
                    Some(2),
                    summer,
                ),
                card(
                    190,
                    "Store tickets for when there is no signal at sea",
                    Story,
                    Medium,
                    Some(1),
                    tickets,
                ),
                card(
                    205,
                    "Load test for the first day of the holidays",
                    Task,
                    Medium,
                    Some(3),
                    None,
                ),
            ],
        },
        Column {
            name: "In review",
            category: StatusCategory::InProgress,
            limit: no_limit,
            cards: vec![
                card(
                    176,
                    "Refund when a boat is cancelled",
                    Story,
                    Highest,
                    Some(1),
                    tickets,
                ),
                card(181, "Bikes count as luggage", Bug, Low, Some(0), None),
            ],
        },
        Column {
            name: "Ready to release",
            category: StatusCategory::InProgress,
            limit: no_limit,
            cards: vec![],
        },
        Column {
            name: "Done",
            category: StatusCategory::Done,
            limit: no_limit,
            cards: vec![
                done(card(
                    171,
                    "Choose a seat on the fast boat",
                    Story,
                    Medium,
                    Some(2),
                    tickets,
                )),
                done(card(
                    169,
                    "Wrong price for children under four",
                    Bug,
                    High,
                    Some(3),
                    None,
                )),
            ],
        },
    ]
}

impl SampleBoard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> SampleBoard {
        SampleBoard {
            columns: columns(),
            open: Some("FERRY-202".into()),
            only_mine: false,
            recent: true,
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search")),
            comment: cx.new(|cx| InputState::new(window, cx).placeholder("Add a comment")),
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter = |name: &'static str| {
            let is_on = name == "Epic";
            chosen(Button::new(name), is_on, cx)
                .ghost()
                .label(name)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Tickets on your phone").checked(is_on))
                        .item(PopupMenuItem::new("Summer timetable"))
                        .separator()
                        .item(PopupMenuItem::new("Clear").disabled(!is_on))
                })
        };
        let people = PEOPLE.iter().map(|name| person(Some((*name).into()), cx));
        v_flex()
            .flex_shrink_0()
            .px_4()
            .pt_3()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Ferry app"),
                    )
                    .child(
                        Input::new(&self.search)
                            .w(px(240.))
                            .prefix(
                                Icon::new(IconName::Search)
                                    .small()
                                    .text_color(cx.roles().text_muted),
                            )
                            .suffix(Kbd::label("Ctrl+K")),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(h_flex().gap_1().mr_2().children(people))
                    .child(filter("Epic"))
                    .child(filter("Label"))
                    .child(filter("Work type"))
                    .child(filter("Group"))
                    .child(div().w_px().h_4().mx_1().bg(cx.roles().line))
                    .child(
                        chosen(Button::new("only-mine"), self.only_mine, cx)
                            .ghost()
                            .label("Only mine")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.only_mine = !this.only_mine;
                                cx.notify();
                            })),
                    )
                    .child(
                        chosen(Button::new("recent"), self.recent, cx)
                            .ghost()
                            .label("Recently updated")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.recent = !this.recent;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn column(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let shown = &self.columns[index];
        let cards = shown.cards.iter().map(|content| {
            let key = content.key.clone();
            let state = if self.open.as_ref() == Some(&key) {
                CardState::Open
            } else {
                CardState::Rest
            };
            Card::new(content.clone())
                .state(state)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open = Some(key.clone());
                    cx.notify();
                }))
        });
        column(cx)
            .id(shown.name)
            .flex_1()
            .min_w(px(200.))
            .max_w(px(320.))
            .child(
                ColumnHeader::new(shown.name, shown.cards.len())
                    .broken(shown.limit.broken_by(shown.cards.len())),
            )
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .size_full()
                        .p_0p5()
                        .gap_1p5()
                        .children(cards)
                        .overflow_y_scrollbar(),
                ),
            )
            .into_any_element()
    }

    fn panel(&self, key: &SharedString, cx: &mut Context<Self>) -> Option<AnyElement> {
        let roles = cx.roles();
        let found = self.columns.iter().find_map(|column| {
            let card = column.cards.iter().find(|card| card.key == *key)?;
            Some((column, card))
        });
        let (column, card) = found?;
        let (status_name, category) = (column.name, column.category);
        let status = Button::new("status")
            .ghost()
            .px_1()
            .accessibility_label(format!("Status: {status_name}"))
            .child(Lozenge::new(status_name, category))
            .dropdown_caret(true)
            .dropdown_menu(|menu, _, _| {
                menu.item(PopupMenuItem::element(|_, _| {
                    Lozenge::new("In review", StatusCategory::InProgress)
                }))
                .item(PopupMenuItem::element(|_, _| {
                    Lozenge::new("Done", StatusCategory::Done)
                }))
            });
        let detail = |name: &'static str, value: AnyElement| {
            h_flex()
                .id(name)
                .min_h_8()
                .gap_2()
                .text_sm()
                .child(
                    div()
                        .w(px(104.))
                        .flex_shrink_0()
                        .text_color(roles.text_muted)
                        .child(name),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let with_icon = |icon: AnyElement, text: SharedString| {
            h_flex()
                .gap_2()
                // The icons differ in size, and the texts start at one line.
                .child(h_flex().w_6().flex_shrink_0().justify_center().child(icon))
                .child(name("value", text))
                .into_any_element()
        };
        let who = card.assignee.clone();
        let assignee = with_icon(
            person(who.clone(), cx).into_any_element(),
            who.unwrap_or("Unassigned".into()),
        );
        let priority = card.priority.clone().map(|(priority, name)| {
            let icon = priority.icon(cx).into_any_element();
            detail("Priority", with_icon(icon, name))
        });
        let parent = card.parent.clone().map(|(kind, parent)| {
            let icon = kind.icon(cx).into_any_element();
            detail("Parent", with_icon(icon, parent))
        });
        let child_items = [
            (
                "FERRY-203",
                "Read the sailing date from the timetable",
                true,
            ),
            ("FERRY-204", "Repair bookings made last week", false),
        ];
        let children = child_items.map(|(key, summary, done)| {
            let (status, category) = if done {
                ("Done", StatusCategory::Done)
            } else {
                ("To do", StatusCategory::ToDo)
            };
            h_flex()
                .id(key)
                .h_8()
                .gap_2()
                .text_sm()
                .child(WorkType::Subtask.icon(cx))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(roles.text_muted)
                        .when(done, |key| key.line_through())
                        .child(key),
                )
                .child(div().flex_1().min_w_0().child(name("summary", summary)))
                .child(Lozenge::new(status, category))
        });
        let comment = |author: &'static str, when: &'static str, text: &'static str| {
            h_flex()
                .id(when)
                .items_start()
                .gap_2()
                .text_sm()
                .child(person(Some(author.into()), cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name("author", author)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(roles.text_muted)
                                        .child(when),
                                ),
                        )
                        .child(div().line_height(relative(READING)).child(text)),
                )
        };
        let top = h_flex()
            .h_12()
            .pl_4()
            .pr_2()
            .gap_2()
            .flex_shrink_0()
            .child(card.work_type.icon(cx))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(roles.text_muted)
                    .child(key.clone()),
            )
            .child(
                Button::new("open-in-browser")
                    .ghost()
                    .icon(IconName::ExternalLink)
                    .tooltip("Open in the browser"),
            )
            .child(
                Button::new("close-panel")
                    .ghost()
                    .icon(IconName::X)
                    .tooltip("Close")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open = None;
                        cx.notify();
                    })),
            );
        let body = v_flex()
            .id("panel-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_4()
            .pb_4()
            .gap_5()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_xl()
                            .line_height(relative(1.3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(card.summary.clone()),
                    )
                    .child(h_flex().ml_neg_1().child(status)),
            )
            .child(
                v_flex()
                    .child(detail("Assignee", assignee))
                    .children(priority)
                    .children(parent),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(section("Description", cx))
                    .child(div().text_sm().line_height(relative(READING)).child(
                        "The 00:15 boat to the island belongs to the evening before, but the app \
                         lists it a day late. Passengers with a ticket for Friday see nothing on \
                         Friday night and think it was cancelled.",
                    )),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(section("Child items", cx).flex_1())
                            .child(section("1 of 2 done", cx)),
                    )
                    .child(Progress::new("children").value(50.))
                    .children(children),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(section("Comments", cx))
                    .child(comment(
                        PEOPLE[1],
                        "yesterday",
                        "The timetable from the harbour uses 24:15 for these boats. We read that as the next day.",
                    ))
                    .child(comment(
                        PEOPLE[2],
                        "10 min ago",
                        "Then I’ll keep their notation and only change how we show it.",
                    )),
            );
        let panel = v_flex()
            .w(px(400.))
            .h_full()
            .flex_shrink_0()
            .bg(roles.raised)
            .border_l_1()
            .border_color(roles.line)
            .child(top)
            .child(body)
            .child(
                div()
                    .p_3()
                    .border_t_1()
                    .border_color(roles.line)
                    .child(Input::new(&self.comment).aria_label("Add a comment")),
            );
        Some(panel.into_any_element())
    }
}

impl Render for SampleBoard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let columns: Vec<_> = (0..self.columns.len())
            .map(|index| self.column(index, cx))
            .collect();
        let open = self.open.clone();
        let board = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.toolbar(cx))
            .child(
                div().flex_1().min_h_0().child(
                    h_flex()
                        .size_full()
                        .items_stretch()
                        .px_4()
                        .pb_4()
                        .gap_2()
                        .children(columns)
                        .overflow_x_scrollbar(),
                ),
            );
        h_flex()
            .size_full()
            .items_start()
            .bg(cx.roles().page)
            .child(board)
            .children(open.and_then(|key| self.panel(&key, cx)))
    }
}
