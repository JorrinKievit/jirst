//! Every colour, text style and component on one page. Start it with `jirst gallery`.

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use chrono::{NaiveDate, TimeDelta, Utc};
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Entity, Focusable, FontWeight, Hsla,
    IntoElement, Pixels, Render, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Theme, ThemeMode, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        checkbox::Checkbox,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        form, h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        link::Link,
        menu::{DropdownMenu, PopupMenuItem},
        progress::Progress,
        scroll::ScrollableElement,
        v_flex,
    },
    div, img,
    prelude::*,
    px, relative,
};
use jirst_core::{
    adf::{self, Block, Media, Width},
    duration::WorkTime,
    edits::Person,
    facts::Facts,
    jql::Names,
    model::WorkItem,
    site_changes::{ChangeError, SiteChange, VersionForm},
};
use serde_json::{Value, json};

use jirst_core::{
    agents::{Session, Start, State},
    board::{CardColour, Cover, Face},
    details::Shown,
    development::{Development, PullRequestState},
};

use crate::{
    agents::learn,
    assets::LOGO,
    board::{
        LinkedItem,
        card::{Card, CardContent, CardState, Subtask},
        face::column_sign,
    },
    editor,
    filter_bar::sample::SampleFilters,
    jql_editor::{JqlEditor, sample},
    message::Notification,
    new_files,
    panel::rich_text::{Around, Commented, Open, Picture, Reader, RichText},
    sample::{PEOPLE, SampleBoard},
    sample_charts::SampleCharts,
    sample_fields::SampleFields,
    screens::tab_row,
    sign_in::title,
    table::{ItemRow, ItemTable, RELATION, Setup, WORK},
    theme::{ActiveRoles, contrast, lifted_shadow, raised_shadow},
    ui::{
        self, ColumnHeader, EPIC_COLOURS, Limit, Lozenge, Priority, READING, SpaceIcon,
        StatusCategory, TIGHT, WorkType, bar_colour, chosen, column, epic_colour, person, problem,
        section, wrong,
    },
    waiting_dialog::WaitingDialog,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Colors,
    Type,
    Shape,
    Components,
    RichText,
    Reading,
    Editor,
    Jql,
    Fields,
    Filters,
    Charts,
    Board,
}

const PAGES: [(Page, &str); 12] = [
    (Page::Colors, "Colours"),
    (Page::Type, "Type"),
    (Page::Shape, "Shape, motion and icons"),
    (Page::Components, "Components"),
    (Page::RichText, "Rich text"),
    (Page::Reading, "Page"),
    (Page::Editor, "Editor"),
    (Page::Jql, "JQL editor"),
    (Page::Fields, "Fields"),
    (Page::Filters, "Filters"),
    (Page::Charts, "Charts"),
    (Page::Board, "Board"),
];

/// One of everything that Jira has.
const DOCUMENT: &str = include_str!("../../core/src/adf/everything.json");

const LONG: &str = "Passengers who booked for a group want to send each ticket to the right \
                    person, also when that person has no account";

pub struct Gallery {
    page: Page,
    board: Entity<SampleBoard>,
    pub editor: Entity<editor::RichText>,
    /// Short, long, with a mistake and empty.
    queries: [Entity<JqlEditor>; 4],
    /// Usual rich text, and the worst there can be.
    documents: [Rc<[Block]>; 2],
    around: Rc<Around>,
    /// A page of Confluence, everything that one can have, and a very long one.
    pages: [Entity<Reader>; 3],
    /// Which of them.
    reading: usize,
    is_wide: bool,
    worst: bool,
    /// What was pressed last in the rich text.
    opened: Entity<SharedString>,
    fields: Entity<SampleFields>,
    items: Entity<ItemTable>,
    filters: Entity<SampleFilters>,
    charts: Entity<SampleCharts>,
    empty_input: Entity<InputState>,
    filled_input: Entity<InputState>,
    wrong_input: Entity<InputState>,
    checked: bool,
    /// The tab that is open in the row of tabs.
    tab: usize,
    tab_scroll: ScrollHandle,
    /// How often each motion tile was pressed.
    played: [usize; 3],
    _appearance: Subscription,
}

impl Gallery {
    #[cfg(test)]
    pub fn show_editor(&mut self) {
        self.page = Page::Editor;
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Gallery {
        let agent = |id: &str, name: &str| Person {
            id: id.into(),
            name: name.into(),
            email: None,
        };
        let agents = vec![agent("robin", "Robin"), agent("writer", LONG)];
        learn(agents, cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        });
        // As the shell does.
        cx.on_focus_lost(window, |_, window, cx| {
            if let Some(nearest) = window.focus_lost_restore_target(cx) {
                nearest.focus(window, cx);
            }
        })
        .detach();
        let opened = cx.new(|_| SharedString::from("Nothing pressed yet"));
        cx.observe(&opened, |_, _, cx| cx.notify()).detach();
        let queries = [
            "status = Done AND assignee = currentUser() ORDER BY created DESC".to_string(),
            format!(
                "project = FERRY AND (assignee in ({}, membersOf(\"harbour desk\")) OR labels is \
                 EMPTY)\nAND status was not in (Done, \"To do\") AND created >= -7d\n\
                 ORDER BY priority, created",
                sample::SOMEONE
            ),
            "status = Done assignee = nobody".into(),
            String::new(),
        ];
        let queries = queries
            .map(|jql| cx.new(|cx| JqlEditor::new(&jql, sample::Sample::default(), window, cx)));
        let pages = [sample_page(), everything(), long_page()].map(|page| {
            let blocks = adf::read(&page).into();
            cx.new(|cx| Reader::new(blocks, cx))
        });
        let mut input = |value: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("example.atlassian.net")
                    .default_value(value)
            })
        };
        let around = Rc::new(around(opened.clone()));
        Gallery {
            documents: [
                include_str!("panel/rich_text/usual.json"),
                include_str!("panel/rich_text/worst.json"),
            ]
            .map(|json| {
                let document = serde_json::from_str(json).expect("the sample is JSON");
                adf::read(&document).into()
            }),
            around: around.clone(),
            pages,
            reading: 0,
            is_wide: false,
            queries,
            worst: false,
            opened,
            _appearance: appearance,
            page: Page::Colors,
            empty_input: input(""),
            filled_input: input("ferry.atlassian.net"),
            wrong_input: input("ferry.example.com"),
            board: cx.new(|cx| SampleBoard::new(window, cx)),
            editor: cx.new(|cx| {
                let document = serde_json::from_str(DOCUMENT).ok();
                let about = editor::About {
                    name: "Description".into(),
                    hint: "Type / to insert something".into(),
                    plain: false,
                    people: Some(people()),
                    pictures: around,
                    no_files: false,
                    item: None,
                    grows: false,
                    page: false,
                    width: Default::default(),
                    template: false,
                };
                editor::RichText::new(document.as_ref(), about, window, cx)
            }),
            fields: cx.new(|cx| SampleFields::new(window, cx)),
            items: items(window, cx),
            filters: cx.new(|cx| SampleFilters::new(window, cx)),
            charts: cx.new(SampleCharts::new),
            checked: true,
            tab: 1,
            tab_scroll: ScrollHandle::new(),
            played: [0; 3],
        }
    }

    fn colors(&self, cx: &App) -> Div {
        let roles = cx.roles();
        let texts = [
            ("text", roles.text),
            ("text_muted", roles.text_muted),
            ("accent_text", roles.accent_text),
            ("danger", roles.danger),
            ("warning", roles.warning),
        ];
        let surfaces = [
            ("page", roles.page),
            ("chrome", roles.chrome),
            ("sunken", roles.sunken),
            ("raised", roles.raised),
            ("menu", roles.menu),
            ("hover", roles.hover),
            ("selected", roles.selected),
        ];
        let surfaces = surfaces.map(|(name, surface)| {
            let lines = texts.map(|(name, text)| pair(name, "Boats after midnight", text, surface));
            cell(name, cx)
                .w(px(300.))
                .child(swatch(surface, cx).p_3().children(lines))
        });
        let fills = [
            ("accent", roles.on_accent, roles.accent),
            ("accent_hover", roles.on_accent, roles.accent_hover),
            ("accent_pressed", roles.on_accent, roles.accent_pressed),
            ("danger_fill", roles.on_accent, roles.danger_fill),
            ("todo", roles.todo, roles.todo_tint),
            ("in_progress", roles.in_progress, roles.in_progress_tint),
            ("done", roles.done, roles.done_tint),
        ];
        let fills = fills.map(|(name, text, fill)| {
            swatch(fill, cx)
                .w(px(220.))
                .p_3()
                .child(pair(name, "Sign in", text, fill))
        });
        let all = roles.all().into_iter().map(|(name, color)| {
            v_flex()
                .w(px(120.))
                .gap_1()
                .text_xs()
                .child(swatch(color, cx).h_10())
                .child(name)
        });
        v_flex()
            .gap_8()
            .child(group("Text on every surface, with its contrast", cx).child(wrap(surfaces)))
            .child(group("Text on fills", cx).child(wrap(fills)))
            .child(group("Every role", cx).child(wrap(all)))
    }

    fn text_styles(&self, cx: &App) -> Div {
        let sample = |name: &'static str, text: Div| {
            cell(name, cx)
                .w(px(420.))
                .child(text.child(SharedString::from(LONG)))
        };
        let semibold = FontWeight::SEMIBOLD;
        let numbers = ["1,204", "87", "11,111", "940"].map(|number| div().child(number));
        wrap([
            sample(
                "Title: 20 semibold",
                div()
                    .text_xl()
                    .line_height(relative(1.3))
                    .font_weight(semibold),
            ),
            sample("Heading: 16 semibold", div().font_weight(semibold)),
            sample("Body: 14", div().text_sm().line_height(relative(READING))),
            sample(
                "Body on a card: 14, tight",
                div().text_sm().line_height(relative(TIGHT)),
            ),
            sample(
                "Body, strong: 14 semibold",
                div().text_sm().font_weight(semibold),
            ),
            sample("Small: 12", div().text_xs()),
            sample(
                "Small, strong: 12 semibold",
                div().text_xs().font_weight(semibold),
            ),
            cell("Numbers", cx)
                .w(px(420.))
                .child(v_flex().w(px(80.)).items_end().text_sm().children(numbers)),
        ])
    }

    fn shape(&self, cx: &mut Context<Self>) -> Div {
        let roles = cx.roles();
        let radii = cx.theme().radius_tokens();
        let radii = [
            ("Small: labels", radii.sm),
            ("Normal: buttons, inputs, cards", radii.md),
            ("Large: columns, dialogs", radii.lg),
        ];
        let radii = radii.map(|(name, radius)| {
            cell(name, cx).child(swatch(roles.raised, cx).size_20().rounded(radius))
        });
        let shadows = [
            ("Raised: a card", raised_shadow(cx)),
            ("Lifted: a card in the hand", lifted_shadow(cx)),
        ];
        let shadows = shadows.map(|(name, shadow)| {
            cell(name, cx).child(
                column(cx).p_4().child(
                    div()
                        .w(px(200.))
                        .h_16()
                        .rounded(cx.theme().radius)
                        .bg(roles.raised)
                        .shadow(shadow),
                ),
            )
        });
        let motion = cx.theme().motion_tokens();
        let speeds = [
            ("Fast: tooltips", motion.duration_fast),
            ("Normal: dialogs", motion.duration_normal),
            ("Slow: a card that lands", motion.duration_slow),
        ];
        let speeds: Vec<_> = speeds
            .into_iter()
            .enumerate()
            .map(|(index, (name, duration))| {
                let name = format!("{name}, {} ms", duration.as_millis());
                cell(name, cx)
                    .child(moving(
                        index,
                        self.played[index],
                        duration,
                        roles.accent,
                        cx,
                    ))
                    .child(
                        h_flex().child(Button::new(("play", index)).label("Play").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.played[index] += 1;
                                cx.notify();
                            }),
                        )),
                    )
            })
            .collect();
        let types = [
            ("Epic", WorkType::Epic),
            ("Story", WorkType::Story),
            ("Task", WorkType::Task),
            ("Bug", WorkType::Bug),
            ("Sub-task", WorkType::Subtask),
            ("Any other", WorkType::Other),
        ];
        let named =
            |icon: Icon, name: &'static str| h_flex().gap_2().text_sm().child(icon).child(name);
        let types = types.map(|(name, kind)| named(kind.icon(cx), name));
        let priorities = Priority::ALL.map(|priority| named(priority.icon(cx), priority.name()));
        v_flex()
            .gap_8()
            .child(group("Corners", cx).child(wrap(radii)))
            .child(group("Shadows", cx).child(wrap(shadows)))
            .child(group("Motion", cx).child(wrap(speeds)))
            .child(
                group("Icons", cx).child(wrap([
                    cell("Work types", cx).children(types),
                    cell("Priorities", cx).children(priorities),
                    cell("The app", cx).child(
                        h_flex()
                            .items_end()
                            .gap_3()
                            .child(img(LOGO).size_16())
                            .child(img(LOGO).size_8())
                            .child(img(LOGO).size_4()),
                    ),
                ])),
            )
    }

    fn rich_text(&self, cx: &mut Context<Self>) -> Div {
        let choices = [("Usual", false), ("Worst case", true)].map(|(name, worst)| {
            chosen(Button::new(name), self.worst == worst, cx)
                .ghost()
                .label(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.worst = worst;
                    cx.notify();
                }))
        });
        let opened = section(self.opened.read(cx).clone(), cx);
        let document = &self.documents[usize::from(self.worst)];
        let sizes = [
            ("In the panel", 368.),
            ("Narrow", 240.),
            ("Full width", 680.),
        ];
        let sizes = sizes.map(|(name, width)| {
            let id = SharedString::from(format!("{name}, {}", self.worst));
            let text = RichText::new(id, document.clone(), self.around.clone());
            let paper = div().p_4().bg(cx.roles().raised).child(text);
            cell(name, cx)
                .w(px(width + 32.))
                .flex_shrink_0()
                .child(paper)
        });
        v_flex()
            .gap_4()
            .child(h_flex().gap_1().children(choices).child(opened.ml_4()))
            .child(h_flex().items_start().gap_6().children(sizes))
    }

    fn reading(&self, cx: &mut Context<Self>) -> Div {
        let choices = ["Usual page", "Everything", "2,000 blocks"];
        let choices = choices.into_iter().enumerate().map(|(index, name)| {
            chosen(Button::new(name), self.reading == index, cx)
                .ghost()
                .label(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reading = index;
                    cx.notify();
                }))
        });
        let opened = section(self.opened.read(cx).clone(), cx);
        let choices = h_flex().gap_1().p_2().children(choices);
        let reader = &self.pages[self.reading];
        let wide = chosen(Button::new("full-width"), self.is_wide, cx).label("Full width");
        let wide = wide.on_click(cx.listener(|this, _, _, cx| {
            this.is_wide = !this.is_wide;
            cx.notify();
        }));
        let to = reader.clone();
        let heading = Button::new("last-heading").label("Last heading");
        let heading = heading.on_click(move |_, _, cx| {
            to.update(cx, |reader, cx| {
                let name = reader.headings().last().map(|it| it.name.clone());
                name.is_some_and(|name| reader.scroll_to_heading(&name, cx))
            });
        });
        let to = reader.clone();
        let comment = Button::new("a-comment").label("Comment on the picture");
        let comment = comment.on_click(move |_, _, cx| {
            to.update(cx, |reader, cx| reader.scroll_to_comment("c-3", cx));
        });
        let at = reader.read(cx);
        let here = at.heading_in_view();
        let here = here.map(|nth| at.headings()[nth].words.clone());
        let row = at.list().logical_scroll_top().item_ix;
        let (here, rows) = (here.unwrap_or("the top".into()), at.blocks().len());
        let here = section(format!("At: {here}, block {row} of {rows}"), cx);
        let id = ("reading", self.reading);
        let page = RichText::page(id, reader, self.around.clone(), cx)
            .width(if self.is_wide {
                Width::Full
            } else {
                Width::Text
            })
            .label("Winter timetable")
            .above(|_, cx| {
                let name = ui::title(div()).child("Winter timetable");
                name.pt_6().text_color(cx.roles().text).into_any_element()
            })
            .below(|_, _| div().h(px(64.)).into_any_element());
        v_flex()
            .size_full()
            .bg(cx.roles().raised)
            .child(
                choices
                    .child(wide)
                    .child(heading)
                    .child(comment)
                    .child(here.ml_4())
                    .child(opened.ml_4()),
            )
            .child(div().flex_1().min_h_0().child(page))
    }

    fn jql(&self, cx: &mut Context<Self>) -> Div {
        let [short, long, mistake, empty] = &self.queries;
        let all = [
            ("In a panel", 288., short),
            ("Several lines", 680., long),
            ("With a mistake", 680., mistake),
            ("Empty. Type in it", 680., empty),
        ];
        let all = all.map(|(name, width, editor)| {
            let wrong = editor.read(cx).wrong().map(String::from);
            let wrong = wrong.map(|text| {
                let line = div().text_xs().text_color(cx.roles().danger);
                line.child(text)
            });
            let editor = v_flex().gap_1().child(editor.clone()).children(wrong);
            cell(name, cx).w(px(width)).child(editor)
        });
        v_flex().gap_8().children(all)
    }

    fn components(&self, cx: &mut Context<Self>) -> Div {
        let roles = cx.roles();
        let buttons = h_flex()
            .flex_wrap()
            .gap_2()
            .child(Button::new("primary").primary().label("Sign in"))
            .child(Button::new("default").label("Try again"))
            .child(Button::new("ghost").ghost().label("Only mine"))
            .child(
                chosen(Button::new("ghost-on"), true, cx)
                    .ghost()
                    .label("Recently updated"),
            )
            .child(Button::new("danger").danger().label("Sign out"))
            .child(Button::new("link").link().label("Try again"))
            .child(
                Button::new("icon")
                    .ghost()
                    .icon(IconName::X)
                    .tooltip("Close"),
            );
        let waiting = h_flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("waiting")
                    .primary()
                    .loading(true)
                    .label("Signing in…"),
            )
            .child(
                Button::new("primary-off")
                    .primary()
                    .disabled(true)
                    .label("Sign in"),
            )
            .child(Button::new("default-off").disabled(true).label("Try again"))
            .child(
                Button::new("ghost-off")
                    .ghost()
                    .disabled(true)
                    .label("Only mine"),
            );
        let field = |name: &'static str, input: &Entity<InputState>| {
            form::field().label(name).child(Input::new(input))
        };
        let inputs = form::v_form()
            .child(field("Empty", &self.empty_input))
            .child(field("Filled", &self.filled_input))
            .child(
                form::field()
                    .label("Wrong")
                    .child(wrong(Input::new(&self.wrong_input), false, cx))
                    .error("Use your Atlassian address, like example.atlassian.net"),
            )
            .child(
                form::field()
                    .label("Wrong, and the focus is here")
                    .child(wrong(Input::new(&self.wrong_input), true, cx))
                    .error("Use your Atlassian address, like example.atlassian.net"),
            )
            .child(
                form::field().label("Off").child(
                    Input::new(&self.filled_input)
                        .disabled(true)
                        .bg(roles.sunken)
                        .border_color(roles.line)
                        .text_color(roles.text_muted),
                ),
            );
        let beside = h_flex()
            .gap_2()
            .child(Input::new(&self.filled_input))
            .child(Button::new("beside").label("Copy"));
        let checks = v_flex()
            .gap_2()
            .child(
                Checkbox::new("check")
                    .label("Ferry app (FERRY)")
                    .checked(self.checked)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        this.checked = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("check-off")
                    .label("Harbour desk (DESK)")
                    .disabled(true),
            );
        let lozenges = h_flex()
            .gap_2()
            .child(Lozenge::new("To do", StatusCategory::ToDo))
            .child(Lozenge::new("In progress", StatusCategory::InProgress))
            .child(Lozenge::new("Done", StatusCategory::Done))
            .child(div().w(px(140.)).child(Lozenge::new(
                "Waiting for the harbour master",
                StatusCategory::InProgress,
            )));
        let people = h_flex()
            .gap_1()
            .children(PEOPLE.map(|name| person(Some(name.into()), cx)))
            .child(person(None, cx))
            .child(person(Some(PEOPLE[0].into()), cx).tiny())
            .child(SpaceIcon {
                name: "Harbour".into(),
                address: None,
            });
        let menu = Button::new("menu")
            .label("Open a menu")
            .dropdown_caret(true)
            .dropdown_menu(|menu, _, _| {
                menu.item(PopupMenuItem::new("Sync now"))
                    .item(PopupMenuItem::new("Only mine").checked(true))
                    .item(PopupMenuItem::new("Not now").disabled(true))
                    .separator()
                    .item(PopupMenuItem::new("Sign out"))
            });
        let dialog = Button::new("dialog")
            .label("Open a dialog")
            .on_click(|_, window, cx| {
                window.open_alert_dialog(cx, |dialog, _, cx| {
                    dialog
                        .bg(cx.roles().menu)
                        .title("Sign out?")
                        .description(
                            "This deletes the local copy and your token from this computer. \
                             Nothing changes in Jira.",
                        )
                        .ok_text("Sign out")
                        .ok_variant(ButtonVariant::Danger)
                        .show_cancel(true)
                });
            });
        let name = self.filled_input.clone();
        let waiting_dialog = Button::new("waiting-dialog")
            .label("Open one that waits")
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                troubles().into_iter().fold(menu, |menu, (label, trouble)| {
                    let name = name.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        sample_dialog(&name, trouble, window, cx);
                    }))
                })
            });
        let gallery = cx.weak_entity();
        let names = [
            "Backlog",
            "Board",
            "Timeline",
            "Calendar",
            "List",
            "Releases",
            "Components",
            "Reports",
        ]
        .into_iter();
        let open = move |at, _: &mut Window, cx: &mut App| {
            let _ = gallery.update(cx, |this, cx| {
                this.tab = at;
                cx.notify();
            });
        };
        let page = cx.roles().page;
        let tabs = tab_row(
            "Screens",
            names,
            Some(self.tab),
            open,
            &self.tab_scroll,
            page,
            cx,
        );
        let notify = Button::new("notify")
            .label("Show an error")
            .on_click(|_, window, cx| {
                let text = "Signing out didn't work. The file is in use.";
                window.push_notification(Notification::error(text), cx);
            });
        let content = |key: &'static str, summary: &'static str| CardContent {
            key: key.into(),
            summary: summary.into(),
            work_type: WorkType::Story,
            priority: Some((Priority::Medium, "Medium".into())),
            assignee: Some(PEOPLE[0].into()),
            assignee_id: None,
            parent: Some((WorkType::Epic, "Tickets on your phone".into())),
            parent_colour: Some("orange".into()),
            is_done: false,
            href: None,
            subtasks: Vec::new(),
            face: Face::default(),
            picture: None,
            linked: None,
        };
        let short = |key| content(key, "Buy a return ticket in one go");
        let done = CardContent {
            is_done: true,
            ..short("FERRY-5")
        };
        let bare = CardContent {
            work_type: WorkType::Other,
            priority: None,
            assignee: None,
            assignee_id: None,
            parent: None,
            ..short("FERRY-6")
        };
        let with_subtasks = |key| CardContent {
            subtasks: [("FERRY-31", true), ("FERRY-32", false)]
                .map(|(key, is_done)| Subtask {
                    id: 0,
                    key: key.into(),
                    summary: LONG.into(),
                    is_done,
                    mark: (!is_done).then(|| "Jira refused a change".into()),
                    has_menu: false,
                })
                .into(),
            ..short(key)
        };
        let everything = |key| CardContent {
            face: Face {
                fields: vec![
                    ("Due date".into(), Shown::Date(Utc::now().date_naive())),
                    (
                        "Labels".into(),
                        Shown::Tags((1..=12).map(|it| format!("harbour-{it}")).collect()),
                    ),
                    ("Notes".into(), Shown::Text(LONG.into())),
                ],
                estimate: Some("5".into()),
                days: Some(21),
                links: 2,
                flagged: true,
                cover: Some(Cover::Colour(CardColour::Teal)),
                development: Some(Development {
                    pull_requests: 2,
                    state: Some(PullRequestState::Merged),
                    ..Development::default()
                }),
                ..Face::default()
            },
            ..short(key)
        };
        let with_agent = |key, state| CardContent {
            face: Face {
                agent: Some(Session {
                    id: "s".into(),
                    agent: match state {
                        State::NeedsInput => "writer".into(),
                        _ => "robin".into(),
                    },
                    by: None,
                    state,
                    start: Start::Assigned,
                    started: Utc::now(),
                    changed: Utc::now(),
                }),
                estimate: Some("5".into()),
                ..Face::default()
            },
            ..short(key)
        };
        let linked = || {
            [
                ("1", "is blocked by", "FERRY-202"),
                ("2", "relates to", "FERRY-187"),
            ]
            .map(|(link, relation, key)| LinkedItem {
                link: link.into(),
                relation: relation.into(),
                id: None,
                key: key.into(),
                summary: LONG.into(),
                work_type: WorkType::Bug,
                status: Some(("In progress".into(), StatusCategory::InProgress)),
                can_remove: true,
            })
            .into()
        };
        let cards = [
            ("At rest", Card::new(short("FERRY-1"))),
            (
                "Keyboard is here",
                Card::new(short("FERRY-2")).focused(true),
            ),
            (
                "Open in the panel",
                Card::new(short("FERRY-3")).state(CardState::Open),
            ),
            (
                "Open, and the keyboard is here",
                Card::new(short("FERRY-7"))
                    .state(CardState::Open)
                    .focused(true),
            ),
            (
                "In the hand",
                Card::new(short("FERRY-4")).state(CardState::Lifted),
            ),
            (
                "With a colour",
                Card::new(short("FERRY-10")).colour(Some(CardColour::Purple)),
            ),
            (
                "Needs someone, and has a menu",
                Card::new(short("FERRY-11"))
                    .mark(Some("Someone else changed this".into()))
                    .on_menu(|_, _, _| {}),
            ),
            (
                "An agent works on it",
                Card::new(with_agent("FERRY-15", State::Working)),
            ),
            (
                "An agent needs input",
                Card::new(with_agent("FERRY-16", State::NeedsInput)),
            ),
            (
                "An agent failed, open in the panel",
                Card::new(with_agent("FERRY-17", State::Failed)).state(CardState::Open),
            ),
            (
                "Everything on, and flagged",
                Card::new(everything("FERRY-12")),
            ),
            (
                "The same, with its links open",
                Card::new(CardContent {
                    linked: Some(linked()),
                    ..everything("FERRY-13")
                }),
            ),
            (
                "Flagged and open in the panel",
                Card::new(everything("FERRY-14")).state(CardState::Open),
            ),
            ("Done", Card::new(done)),
            ("Nothing filled in", Card::new(bare)),
            ("Sub-tasks", Card::new(with_subtasks("FERRY-8"))),
            (
                "Sub-tasks, open",
                Card::new(with_subtasks("FERRY-9")).expanded(true),
            ),
            ("Long", Card::new(content("LONGSPACEKEY-1234567", LONG))),
        ];
        let cards = cards.map(|(name, card)| {
            cell(name, cx)
                .w(px(240.))
                .child(column(cx).child(div().p_0p5().child(card)))
        });
        let limit = Limit {
            min: Some(2),
            max: Some(5),
        };
        let long = "Waiting for the harbour master to answer";
        let headers = [
            ("Without a limit", ColumnHeader::new("To do", 1204)),
            (
                "With an agent",
                ColumnHeader::new("Triage", 4).sign(column_sign(&["Robin".into()], cx)),
            ),
            (
                "Too many",
                ColumnHeader::new("In progress", 8).broken(limit.broken_by(8)),
            ),
            (
                "Too few",
                ColumnHeader::new("In review", 1).broken(limit.broken_by(1)),
            ),
            (
                "While filtering",
                ColumnHeader::new("Done", 3).total(Some(7)),
            ),
            (
                "Long",
                ColumnHeader::new(long, 8).broken(limit.broken_by(8)),
            ),
        ];
        let headers = headers.map(|(name, header)| {
            cell(name, cx)
                .w(px(240.))
                .child(column(cx).h_16().child(header))
        });
        let bars = EPIC_COLOURS.map(|colour| {
            let paint = bar_colour(colour, cx);
            let bar = div()
                .w(px(130.))
                .h_6()
                .px_2()
                .text_xs()
                .rounded(cx.theme().radius)
                .border_1();
            let bar = bar.bg(paint.fill).border_color(paint.edge);
            bar.text_color(paint.text)
                .child(epic_colour(Some(colour), cx).0)
        });
        let nothing = EmptyHeader::new()
            .title(EmptyTitle::new().child("No board open"))
            .description(
                EmptyDescription::new()
                    .child("Choose one on the left. Jirst opens it again next time."),
            );
        v_flex()
            .gap_8()
            .child(
                group("Controls", cx).child(wrap([
                    cell("Buttons", cx).w(px(420.)).child(buttons),
                    cell("Waiting and off", cx).w(px(420.)).child(waiting),
                    cell("Inputs", cx).w(px(420.)).child(inputs),
                    cell("Input beside a button", cx).w(px(420.)).child(beside),
                    cell("Checkboxes", cx).w(px(420.)).child(checks),
                    cell("Things that open", cx)
                        .w(px(420.))
                        .child(h_flex().gap_2().child(menu).child(dialog).child(notify))
                        .child(h_flex().child(waiting_dialog)),
                    cell("Tabs of a board", cx).w(px(420.)).child(tabs),
                ])),
            )
            .child(
                group("Labels and messages", cx).child(wrap([
                    cell("Statuses", cx).w(px(420.)).child(lozenges),
                    cell("People, and nobody", cx).w(px(420.)).child(people),
                    cell("Something went wrong", cx)
                        .w(px(420.))
                        .child(problem("Can't reach Jira. Check your connection.", cx)),
                    cell("Link and shortcut", cx).w(px(420.)).child(
                        h_flex()
                            .gap_4()
                            .text_sm()
                            .child(Link::new("a-link").child("Create an API token"))
                            .child(Kbd::label("Ctrl+K")),
                    ),
                    cell("Progress", cx)
                        .w(px(420.))
                        .child(Progress::new("progress").value(40.)),
                    cell("Title and section", cx)
                        .w(px(420.))
                        .child(title("Sign in to your Atlassian site"))
                        .child(section("Starred", cx)),
                    cell("Files over the window", cx).w(px(420.)).child(
                        div().relative().h_16().child(new_files::drop_hint(
                            "drop-hint",
                            "Drop to attach to ABC-114",
                            cx,
                        )),
                    ),
                    cell("Nothing to show", cx)
                        .w(px(420.))
                        .child(Empty::new().header(nothing)),
                ])),
            )
            .child(
                group("Tables", cx).child(wrap([cell("Linked work items", cx)
                    .w(px(420.))
                    .child(self.items.clone())])),
            )
            .child(group("Cards", cx).child(wrap(cards)))
            .child(group("Column headers", cx).child(wrap(headers)))
            .child(group("Bars of a timeline", cx).child(wrap(bars)))
            .text_color(roles.text)
    }
}

fn fill_name(name: &Entity<InputState>, theirs: &Value, window: &mut Window, cx: &mut App) {
    if let Some(theirs) = theirs["name"].as_str() {
        let theirs = theirs.to_string();
        name.update(cx, |name, cx| name.set_value(theirs, window, cx));
    }
}

type Trouble = fn() -> ChangeError;

/// What a dialog that waits can say. A list of work items needs a board, so that isn't here.
fn troubles() -> [(&'static str, Trouble); 6] {
    [
        ("Refused at a field", || ChangeError::Refused {
            reason: String::new(),
            fields: vec![("name".into(), "A version with this name exists".into())],
        }),
        ("Refused", || ChangeError::Refused {
            reason: "You don't have permission to change versions in this space.".into(),
            fields: Vec::new(),
        }),
        ("Someone else changed it", || ChangeError::Changed {
            theirs: json!({"name": "Summer timetable", "release": "2026-06-01"}),
        }),
        ("No answer", || ChangeError::Unsure {
            again_at: Utc::now() + TimeDelta::seconds(100),
        }),
        ("Sign in again", || ChangeError::SignIn),
        ("Offline", || ChangeError::Offline),
    ]
}

/// Nothing is behind it, so every press of "Save" says that it needs a connection.
fn sample_dialog(name: &Entity<InputState>, trouble: Trouble, window: &mut Window, cx: &mut App) {
    let (shown, sent) = (name.clone(), name.clone());
    let version = |name: &str| VersionForm {
        name: name.into(),
        release: NaiveDate::from_ymd_opt(2026, 5, 1),
        ..VersionForm::default()
    };
    let change = move |cx: &App| SiteChange::EditVersion {
        id: "7".into(),
        from: version("Timetable"),
        to: version(&sent.read(cx).value()),
    };
    let sample = change(cx);
    let content = move |dialog: &WaitingDialog, window: &Window, cx: &mut Context<_>| {
        let input = Input::new(&shown).disabled(dialog.is_locked());
        let field = form::field().label("Name");
        let field = match dialog.wrong("name") {
            Some(text) => {
                let is_focused = shown.focus_handle(cx).is_focused(window);
                field.child(wrong(input, is_focused, cx)).error(text)
            }
            None => field.child(input),
        };
        form::v_form().child(field).into_any_element()
    };
    let press = move |dialog: &mut WaitingDialog, window: &mut Window, cx: &mut Context<_>| {
        if let SiteChange::EditVersion { to, .. } = &change(cx)
            && to.name.trim().is_empty()
        {
            return dialog.set_wrong("name", Some("Give it a name".into()), cx);
        }
        dialog.send(change(cx), |_, _, _, _| {}, window, cx);
    };
    let (focus, typed, filled) = (name.focus_handle(cx), name.clone(), name.clone());
    let before = name.read(cx).value();
    let dialog = cx.new(|cx| {
        let shell = WeakEntity::new_invalid();
        WaitingDialog::new(shell, "Edit version", "Save", content, press, cx)
            .field("name", focus)
            .changed_when(move |cx| typed.read(cx).value() != before)
            .fill(move |theirs, window, cx| fill_name(&filled, theirs, window, cx))
    });
    WaitingDialog::open(&dialog, window, cx);
    dialog.update(cx, |dialog, cx| dialog.fail(trouble(), sample, window, cx));
}

/// Two people that Jirst knows, and two that only Jira does, half a second later.
/// Linked work items, which can be sorted, moved and resized. Priority can be changed.
fn items(window: &mut Window, cx: &mut App) -> Entity<ItemTable> {
    let setup = Setup::of(&[RELATION, WORK, "priority", "assignee"]);
    let titles = [
        (RELATION, "Relation"),
        (WORK, "Work"),
        ("priority", "Priority"),
        ("assignee", "Assignee"),
    ];
    let titles = titles.map(|(id, title)| (id.to_string(), title.into()));
    let names = Names::default();
    let rows = (0..18).map(|at: u64| {
        let relation = usize::from(at > 3);
        let who = json!({"accountId": "a", "displayName": "Aleksandra Wiśniewska"});
        let item = WorkItem {
            id: at + 1,
            key: format!("FERRY-{}", at + 1),
            space_key: "FERRY".into(),
            updated: Default::default(),
            fields: json!({
                "summary": if at == 1 { LONG } else { "Buy a ticket" },
                "priority": {"id": "1", "name": "High"},
                "assignee": if at.is_multiple_of(3) { json!(null) } else { who },
            }),
        };
        let row = ItemRow::new(&Facts::of(&item), &setup, &names, &WorkTime::default());
        let mut row = row.relation(["is blocked by", "relates to"][relation], relation);
        row.can = Rc::new(["priority".to_string()].into());
        row.remove = Some(("Remove the link".into(), at.to_string()));
        row
    });
    let rows = rows.collect();
    let table = cx.new(|cx| ItemTable::new("Linked work items", window, cx));
    table.update(cx, |table, cx| {
        table.show(setup, titles.into(), rows, cx);
    });
    table
}

fn people() -> editor::Mentionable {
    let person = |index: usize| Person {
        id: index.to_string(),
        name: PEOPLE[index].into(),
        email: Some(format!("{index}@example.com")),
    };
    editor::Mentionable {
        known: [0, 1].map(person).into(),
        find: Arc::new(move |text| {
            std::thread::sleep(Duration::from_millis(500));
            let all = [0, 1, 2, 3].map(person).into_iter();
            Ok(all
                .filter(|it| it.name.to_lowercase().contains(text))
                .collect())
        }),
    }
}

/// Pictures in every state, by their id in the samples. What is pressed is only shown.
fn around(opened: Entity<SharedString>) -> Around {
    let logo = include_bytes!("../assets/sample.png");
    let logo = Picture::read(logo.to_vec());
    let picture = move |media: &Media, _: &App| match media.media_id.as_deref() {
        // The second one is in the document of the editor.
        Some("ready" | "f8694096-d839-4ae2-a675-4a66598ac679") => logo.clone(),
        Some("large") => Picture::TooLarge,
        Some("file") => Picture::File(None),
        Some("offline") => Picture::Missing("This picture needs a connection".into()),
        _ => Picture::Loading,
    };
    let copied = opened.clone();
    let open = move |open: &Open, _: &mut Window, cx: &mut App| {
        let text = match open {
            Open::Link(url) => format!("Link: {url}"),
            Open::FalseLink(url) => format!("Link that looks like another one: {url}"),
            Open::Media(media) | Open::InGallery(media, _) => {
                format!("Media: {}", media.name.as_deref().unwrap_or("no name"))
            }
            Open::Comments(ids) => format!("Comments: {}", ids.join(", ")),
            Open::Browser(_) => "The work item in the browser".into(),
            Open::Person(id) => format!("Person: {id}"),
        };
        opened.update(cx, |opened, cx| {
            *opened = text.into();
            cx.notify();
        });
    };
    Around {
        picture: Box::new(picture),
        open: Rc::new(open),
        has_page: Cell::new(true),
        on_heading: Some(Rc::new(move |name, _, cx| {
            let text = SharedString::from(format!("Link to #{name}"));
            copied.update(cx, |copied, cx| {
                *copied = text;
                cx.notify();
            });
        })),
        comments: Box::new(|_| Commented::Shown),
        today: Box::new(|| Some(Utc::now().date_naive())),
        ..Around::default()
    }
}

/// A sentence in this colour, and its contrast with what it lies on.
fn pair(name: &'static str, text: &'static str, color: Hsla, on: Hsla) -> Div {
    let ratio = contrast(color, on);
    let mark = if ratio < 4.5 { " (too low)" } else { "" };
    h_flex()
        .gap_2()
        .text_sm()
        .text_color(color)
        .child(div().flex_1().min_w_0().truncate().child(text))
        .child(div().text_xs().child(format!("{name} {ratio:.1}{mark}")))
}

fn swatch(color: Hsla, cx: &App) -> Div {
    v_flex()
        .bg(color)
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.roles().line)
}

fn moving(
    index: usize,
    played: usize,
    duration: Duration,
    color: Hsla,
    cx: &App,
) -> impl IntoElement + use<> {
    const FAR: Pixels = px(180.);
    let easing = cx.theme().motion_tokens().easing_move.clone();
    let square = div().size_6().rounded(cx.theme().radius).bg(color);
    // Goes to the other side and stays there until the next press.
    let to_right = played % 2 == 1;
    let square = square.with_animation(
        SharedString::from(format!("motion-{index}-{played}")),
        Animation::new(duration),
        move |square, done| {
            let done = if played == 0 { 1. } else { easing.sample(done) };
            square.ml(FAR * if to_right { done } else { 1. - done })
        },
    );
    div().w(FAR + px(24.)).child(square)
}

fn wrap<E: IntoElement>(children: impl IntoIterator<Item = E>) -> Div {
    h_flex()
        .flex_wrap()
        .items_start()
        .gap_6()
        .children(children)
}

fn group(name: &'static str, _: &App) -> Div {
    v_flex()
        .gap_4()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
}

fn cell(name: impl Into<SharedString>, cx: &App) -> Div {
    v_flex().gap_2().child(
        div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(name.into()),
    )
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let tabs = PAGES.map(|(page, name)| {
            chosen(Button::new(name), self.page == page, cx)
                .ghost()
                .label(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    cx.notify();
                }))
        });
        let dark = cx.theme().is_dark();
        let (icon, other, tooltip) = match dark {
            true => (IconName::Sun, ThemeMode::Light, "Light"),
            false => (IconName::Moon, ThemeMode::Dark, "Dark"),
        };
        let switch = Button::new("theme")
            .ghost()
            .icon(icon)
            .tooltip(tooltip)
            .on_click(move |_, window, cx| Theme::change(other, Some(window), cx));
        let content: AnyElement = match self.page {
            Page::Board => self.board.clone().into_any_element(),
            Page::Editor => {
                let editor = div().w(px(760.)).max_w_full().h_full();
                let editor = editor.child(self.editor.clone());
                div().size_full().p_6().child(editor).into_any_element()
            }
            Page::Reading => self.reading(cx).into_any_element(),
            Page::Fields => self.fields.clone().into_any_element(),
            Page::Filters => self.filters.clone().into_any_element(),
            Page::Charts => self.charts.clone().into_any_element(),
            page => {
                let content = match page {
                    Page::Colors => self.colors(cx),
                    Page::Type => self.text_styles(cx),
                    Page::Shape => self.shape(cx),
                    Page::RichText => self.rich_text(cx),
                    Page::Jql => self.jql(cx),
                    _ => self.components(cx),
                };
                div()
                    .size_full()
                    .overflow_y_scrollbar()
                    .child(content.p_6())
                    .into_any_element()
            }
        };
        v_flex()
            .size_full()
            .bg(roles.page)
            .text_color(roles.text)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .p_2()
                    .gap_1()
                    .bg(roles.chrome)
                    .border_b_1()
                    .border_color(roles.line)
                    .children(tabs)
                    .child(div().flex_1())
                    .child(switch),
            )
            .child(div().flex_1().min_h_0().child(content))
    }
}

/// Every node of Confluence, from the test site.
fn everything() -> Value {
    let json = include_str!("../../core/src/adf/confluence.json");
    serde_json::from_str(json).expect("the sample is JSON")
}

/// What a page usually has.
fn sample_page() -> Value {
    let json = include_str!("panel/rich_text/page.json");
    serde_json::from_str(json).expect("the sample is JSON")
}

/// To try how it scrolls.
fn long_page() -> Value {
    let text = |text: String| json!([{"type": "text", "text": text}]);
    let block = |at: usize| match at % 20 {
        0 => {
            json!({"type": "heading", "attrs": {"level": 2}, "content": text(format!("Part {}", at / 20))})
        }
        9 => sample_page()["content"][at / 20 % 9].clone(),
        _ => {
            json!({"type": "paragraph", "content": text(format!("{at}. {}", LONG.repeat(at % 4 + 1)))})
        }
    };
    json!({"type": "doc", "version": 1, "content": (0..2000).map(block).collect::<Vec<_>>()})
}
