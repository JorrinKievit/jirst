//! A chart of a table on the page that is being written: drawn along with its table, and the form
//! with its settings.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, Bounds, Context, Div, Entity, FocusHandle, Focusable, Hsla, IntoElement,
    MouseButton, Rgba, Role, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt as _,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::Width,
    editor::{Act, By, Node, Refused, Selection, Spot, Whole, WholeNode},
    wiki::macros::{Chart, LegendAt, Setup, Shape},
};

use super::{
    BELOW, RichText,
    blocks::{Inside, mark_whole},
    element::Marked,
};
use crate::{
    charts::{ChartColour, series_colours},
    shortcuts::Close,
    theme::{self, ActiveRoles},
    ui::{Hint, chosen},
    wiki::{ChartPart, chart_in_editor},
};

/// How high a chart can be, in pixels.
const HEIGHTS: (f32, f32) = (120., 900.);
const GONE: &str = "The table of this chart is gone, so there is nothing to draw.";
/// The texts in the form, in this order.
const TEXTS: [&str; 4] = [
    "Title",
    "Name of the lower axis",
    "Name of the side axis",
    "Height in pixels",
];
const HEIGHT: usize = 3;
const COLOURS: [(&str, ChartColour); 8] = [
    ("Blue", ChartColour::One),
    ("Orange", ChartColour::Two),
    ("Teal", ChartColour::Three),
    ("Purple", ChartColour::Four),
    ("Green", ChartColour::Five),
    ("Pink", ChartColour::Six),
    ("Yellow", ChartColour::Seven),
    ("Red", ChartColour::Eight),
];

/// The chart, its settings, and what the columns of its table are called.
type Read = Rc<(Chart, Setup, Vec<String>)>;

/// A chart as it was worked out last, and from what.
pub struct ChartShown {
    chart: Node,
    table: Option<Node>,
    /// `None` when its table is gone.
    pub(super) read: Option<Read>,
    part: ChartPart,
}

/// The form below a chart.
pub struct ChartForm {
    chart: u64,
    texts: [(Entity<InputState>, String); 4],
    /// The height isn't a number that fits.
    is_wrong: bool,
    /// The text that was changed last, and how many steps back there were then. Typing goes on in
    /// that step.
    last: Option<(usize, usize)>,
    /// It has to come into view.
    is_new: Rc<Cell<bool>>,
    focus: FocusHandle,
    first: FocusHandle,
    _typing: [Subscription; 4],
}

fn written(setup: &Setup) -> [String; 4] {
    [
        setup.title.clone(),
        setup.x_label.clone(),
        setup.y_label.clone(),
        setup.height.round().to_string(),
    ]
}

/// A colour as Confluence writes it down.
fn hex(colour: ChartColour) -> String {
    let it = Rgba::from(colour.of(theme::light()));
    let part = |it: f32| (it * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", part(it.r), part(it.g), part(it.b))
}

impl RichText {
    /// Works a chart out again when it or its table is another one now.
    fn follow_chart(&mut self, key: u64, cx: &mut Context<Self>) -> Option<Read> {
        let chart = self.leaf(key)?.clone();
        let table = self.editor.table_of_chart(key).cloned();
        let is_same = |it: &ChartShown| {
            it.chart.is(&chart)
                && match (&it.table, &table) {
                    (Some(was), Some(now)) => was.is(now),
                    (was, now) => was.is_none() && now.is_none(),
                }
        };
        if !self.charts.get(&key).is_some_and(is_same) {
            let part = self.charts.remove(&key).map(|it| it.part);
            let shown = ChartShown {
                read: self.editor.read_chart(key).map(Rc::new),
                part: part.unwrap_or_else(|| ChartPart::new(cx)),
                chart,
                table,
            };
            self.charts.insert(key, shown);
        }
        self.charts.get(&key)?.read.clone()
    }

    /// Something in the text changed, so what is below a chart can have another height, and the
    /// chart of the form can be gone.
    pub(super) fn charts_changed(&mut self) {
        if !self.about.page {
            return;
        }
        let charts = self.editor.charts();
        self.charts.retain(|key, _| charts.contains(key));
        if self
            .chart_form
            .as_ref()
            .is_some_and(|it| !charts.contains(&it.chart))
        {
            self.chart_form = None;
        }
        for chart in charts {
            self.remeasure(chart);
        }
    }

    /// The chart that is selected, and nothing else.
    pub(super) fn selected_chart(&self) -> Option<u64> {
        let Selection { anchor, head } = self.editor.selection();
        if !self.about.page || anchor.text != head.text || anchor == head {
            return None;
        }
        match self.leaf(head.text)? {
            Node::Whole(it) if it.kind() == Whole::Chart => Some(it.key),
            _ => None,
        }
    }

    /// Makes a chart below the table with the caret, with its options open.
    pub(super) fn make_chart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.about.page {
            return self.say_why(Refused::NotAllowed, window, cx);
        }
        self.is_typing = false;
        let mut made = Err(Refused::Nothing);
        self.change(window, cx, |editor| made = editor.make_chart());
        match made {
            Ok(chart) => self.open_chart_options(Some(chart), window, cx),
            Err(why) => self.say_why(why, window, cx),
        }
    }

    pub(super) fn open_chart_options(
        &mut self,
        chart: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chart) = chart else {
            return;
        };
        let place = |at| Spot { text: chart, at };
        self.select(place(0), place(1), false, window, cx);
        let Some(read) = self.follow_chart(chart, cx) else {
            return self.say_gone(window, cx);
        };
        let now = written(&read.1);
        let texts = now.map(|text| {
            let first = SharedString::from(text.clone());
            let input = cx.new(|cx| InputState::new(window, cx).default_value(first));
            (input, text)
        });
        let typing = [0, 1, 2, 3].map(|at| {
            let typed = move |this: &mut Self,
                              input: &Entity<InputState>,
                              event: &InputEvent,
                              window: &mut Window,
                              cx: &mut Context<Self>| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.type_in_chart(at, text, window, cx);
                }
                InputEvent::PressEnter { .. } => this.close_chart_options(window, cx),
                _ => {}
            };
            cx.subscribe_in(&texts[at].0, window, typed)
        });
        let first = cx.focus_handle().tab_stop(true);
        first.focus(window, cx);
        self.chart_form = Some(ChartForm {
            chart,
            texts,
            is_wrong: false,
            last: None,
            is_new: Rc::new(Cell::new(true)),
            focus: cx.focus_handle(),
            first,
            _typing: typing,
        });
        self.remeasure(chart);
        cx.notify();
    }

    fn say_gone(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(crate::message::Notification::warning(GONE), cx);
    }

    pub(super) fn close_chart_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.chart_form.take() {
            self.remeasure(form.chart);
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn type_in_chart(
        &mut self,
        at: usize,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.chart_form else {
            return;
        };
        // Set here, and not typed.
        if form.texts[at].1 == text {
            // Back at the height that the chart has.
            if at == HEIGHT && std::mem::take(&mut form.is_wrong) {
                cx.notify();
            }
            return;
        }
        let mut height = None;
        if at == HEIGHT {
            let typed = text
                .trim()
                .trim_end_matches("px")
                .trim()
                .parse::<f32>()
                .ok();
            height = typed.filter(|it| (HEIGHTS.0..=HEIGHTS.1).contains(it));
            form.is_wrong = height.is_none();
            if height.is_none() {
                return cx.notify();
            }
        }
        form.texts[at].1.clone_from(&text);
        let chart = form.chart;
        self.change_chart(chart, Some(at), window, cx, |setup| match at {
            0 => setup.title = text,
            1 => setup.x_label = text,
            2 => setup.y_label = text,
            _ => setup.height = height.unwrap_or(setup.height),
        });
    }

    /// `text` is the one of the form that someone types in.
    fn change_chart(
        &mut self,
        chart: u64,
        text: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Setup),
    ) {
        let Some(read) = self.follow_chart(chart, cx) else {
            return self.say_gone(window, cx);
        };
        let mut setup = read.1.clone();
        change(&mut setup);
        if setup == read.1 {
            return;
        }
        let steps = self.editor.steps();
        let last = self.chart_form.as_ref().and_then(|it| it.last);
        let goes_on = text.is_some() && last == text.map(|it| (it, steps));
        self.change(window, cx, |editor| {
            _ = editor.set_chart(chart, &setup, goes_on);
        });
        self.close_suggestions();
        // The caret is somewhere else.
        self.reveal = false;
        let steps = self.editor.steps();
        if let Some(form) = &mut self.chart_form {
            form.last = text.map(|it| (it, steps));
        }
    }

    // Drawing.

    pub(super) fn chart(
        &mut self,
        node: &WholeNode,
        marked: Marked,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = node.key;
        let read = self.follow_chart(key, cx);
        let roles = cx.roles();
        let (name, content) = match (&read, self.charts.get(&key)) {
            (Some(read), Some(shown)) => (
                SharedString::from(read.0.name()),
                chart_in_editor(&read.0, &shown.part, cx),
            ),
            _ => (
                "Chart".into(),
                h_flex()
                    .id("chart-gone")
                    .role(Role::Note)
                    .aria_label(GONE)
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .bg(roles.sunken)
                    .text_sm()
                    .text_color(roles.text_muted)
                    .child(Icon::new(IconName::ChartColumn).size_4().flex_shrink_0())
                    .child(GONE)
                    .test_support()
                    .into_any_element(),
            ),
        };
        let is_open = self.chart_form.as_ref().is_some_and(|it| it.chart == key);
        let options = read.is_some().then(|| {
            let button = chosen(Button::new(("chart-options", key)), is_open, cx)
                .ghost()
                .xsmall()
                .icon(IconName::Settings2)
                .label("Chart options")
                .toggled(is_open)
                .tab_stop(false)
                .tooltip("Kind, columns, titles and looks")
                .on_click(cx.listener(move |this, _, window, cx| match is_open {
                    true => this.close_chart_options(window, cx),
                    false => this.open_chart_options(Some(key), window, cx),
                }));
            div()
                .absolute()
                .top(px(10.))
                .right(px(12.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(button)
        });
        let form = match (&read, is_open) {
            (Some(read), true) => {
                let layout = node.raw["attrs"]["layout"].as_str();
                let width = match layout {
                    Some("wide") => Width::Wide,
                    Some("full-width") => Width::Full,
                    _ => Width::Text,
                };
                let width = inside.width.map(|_| width);
                self.draw_chart_form(read.clone(), width, window, cx)
            }
            _ => None,
        };
        let marked = Marked {
            // It would lie over the colours that someone is choosing.
            selected: marked.selected.filter(|_| !is_open),
            ..marked
        };
        let mark = mark_whole(key, inside.cell, marked, self.places.clone());
        // Takes the mouse from what is in it: a press selects the chart.
        let over = div()
            .id(("over", key))
            .absolute()
            .inset_0()
            .cursor_default()
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_drop(cx.listener(Self::drop))
            .child(mark);
        let drawn = div()
            .id(("whole", key))
            .role(Role::Figure)
            .aria_label(name)
            .relative()
            .child(content)
            .child(over)
            .children(options)
            .test_support();
        v_flex()
            .w_full()
            .gap_2()
            .text_sm()
            .child(drawn)
            .children(form)
            .into_any_element()
    }

    /// `width` is `None` when what is around the chart decides that.
    fn draw_chart_form(
        &mut self,
        read: Read,
        width: Option<Width>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, setup, heads) = &*read;
        let form = self.chart_form.as_mut()?;
        // After an undo.
        for (at, (now, (input, was))) in written(setup).into_iter().zip(&mut form.texts).enumerate()
        {
            if *was != now && !(at == HEIGHT && form.is_wrong) {
                let same_number = at == HEIGHT && was.trim() == now;
                was.clone_from(&now);
                if !same_number {
                    let now = SharedString::from(now);
                    input.update(cx, |input, cx| input.set_value(now, window, cx));
                }
            }
        }
        let form = self.chart_form.as_ref()?;
        let (key, roles) = (form.chart, cx.roles());
        let is_pie = setup.shape == Shape::Pie;
        let head = |at: usize| match heads.get(at).map(|it| it.trim()) {
            Some(name) if !name.is_empty() => SharedString::from(name.to_string()),
            _ => format!("Column {}", at + 1).into(),
        };
        let line = |label: &'static str, content: Div| {
            h_flex()
                .items_start()
                .gap_3()
                .child(
                    h_flex()
                        .w(px(76.))
                        .min_h_6()
                        .flex_shrink_0()
                        .text_color(roles.text_muted)
                        .child(label),
                )
                .child(content.flex_1().min_w_0())
        };
        let row = || h_flex().flex_wrap().gap_x_4().gap_y_2().min_h_6();

        let kinds = [
            ("Bars", Shape::Bar, IconName::ChartColumn),
            ("Lines", Shape::Line, IconName::TrendingUp),
            ("Pie", Shape::Pie, IconName::ChartPie),
        ];
        let kinds = kinds
            .into_iter()
            .enumerate()
            .map(|(at, (name, shape, icon))| {
                let is_on = setup.shape == shape;
                chosen(Button::new(("chart-kind", at)), is_on, cx)
                    .ghost()
                    .small()
                    .icon(icon)
                    .label(name)
                    .toggled(is_on)
                    .when(at == 0, |it| it.track_focus(&form.first))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_chart(key, None, window, cx, |it| it.shape = shape);
                    }))
            });
        let kinds: Vec<_> = kinds.collect();

        // The names of the bars, points or slices.
        let all: Vec<SharedString> = (0..heads.len()).map(head).collect();
        let names = choice(
            "chart-names",
            "Column with the names",
            all.clone(),
            setup.names,
            cx,
            move |this, to, window, cx| {
                this.change_chart(key, None, window, cx, |it| name_by(it, to));
            },
        );
        let colours = series_colours(&colours_of(setup));
        let colour_of = |at: usize, cx: &mut Context<Self>| {
            let (column, colour) = (*setup.series.get(at)?, *colours.get(at)?);
            let button =
                colour_button(at, head(column), colour, cx, move |this, to, window, cx| {
                    this.change_chart(key, None, window, cx, |it| {
                        it.colours.resize(it.colours.len().max(at + 1), None);
                        it.colours[at] = Some(hex(to));
                    });
                });
            Some(button)
        };
        let numbers = match is_pie {
            true => {
                let now = setup.series.first().copied().unwrap_or(0);
                let of = choice(
                    "chart-numbers",
                    "Column with the numbers",
                    all,
                    now,
                    cx,
                    move |this, to, window, cx| {
                        this.change_chart(key, None, window, cx, |it| {
                            slices_of(it, to);
                        });
                    },
                );
                row().child(of)
            }
            // A box for each would be as many stops for Tab. So would the colours of many lines, and
            // those repeat by then.
            false if heads.len() > MANY => {
                let of = many_columns(all, setup, cx, move |this, column, is_on, window, cx| {
                    this.change_chart(key, None, window, cx, |it| draw_column(it, column, is_on));
                });
                let drawn = setup.series.len();
                let drawn = if drawn > MANY { 0 } else { drawn };
                let colours: Vec<_> = (0..drawn).filter_map(|at| colour_of(at, cx)).collect();
                row()
                    .child(of)
                    .child(h_flex().flex_wrap().children(colours))
            }
            false => {
                let columns = (0..heads.len()).filter(|at| *at != setup.names);
                let columns = columns.map(|column| {
                    let place = setup.series.iter().position(|it| *it == column);
                    let is_only = place.is_some() && setup.series.len() == 1;
                    let check = Checkbox::new(("chart-series", column))
                        .label(head(column))
                        .checked(place.is_some())
                        // A chart needs one.
                        .disabled(is_only)
                        .on_change(cx.listener(move |this, is_on: &bool, window, cx| {
                            let is_on = *is_on;
                            this.change_chart(key, None, window, cx, |it| {
                                draw_column(it, column, is_on);
                            });
                        }));
                    let colour = place.and_then(|at| colour_of(at, cx));
                    h_flex().gap_1().child(check).children(colour)
                });
                row().children(columns.collect::<Vec<_>>())
            }
        };
        type Set = fn(&mut Setup, bool);
        let switch = |id: &'static str, label: &'static str, on: bool, set: Set| {
            Checkbox::new(id)
                .label(label)
                .checked(on)
                .on_change(cx.listener(move |this, is_on: &bool, window, cx| {
                    let is_on = *is_on;
                    this.change_chart(key, None, window, cx, |it| set(it, is_on));
                }))
        };
        let adds_up = switch(
            "chart-adds-up",
            "Add up rows with the same name",
            setup.adds_up,
            |it, on| it.adds_up = on,
        );
        let look = match setup.shape {
            Shape::Bar => vec![switch(
                "chart-lying",
                "Lying bars",
                setup.is_sideways,
                |it, on| it.is_sideways = on,
            )],
            Shape::Line => vec![
                switch("chart-smooth", "Smooth lines", setup.is_smooth, |it, on| {
                    it.is_smooth = on;
                }),
                switch("chart-points", "Points", setup.has_points, |it, on| {
                    it.has_points = on;
                }),
            ],
            _ => Vec::new(),
        };
        const SIDES: [(&str, Option<LegendAt>); 5] = [
            ("No legend", None),
            ("Above", Some(LegendAt::Top)),
            ("Right", Some(LegendAt::Right)),
            ("Below", Some(LegendAt::Bottom)),
            ("Left", Some(LegendAt::Left)),
        ];
        let now = SIDES.iter().position(|(_, it)| *it == setup.legend);
        let legend = choice(
            "chart-legend",
            "Legend",
            SIDES.iter().map(|(name, _)| (*name).into()).collect(),
            now.unwrap_or(0),
            cx,
            move |this, to, window, cx| {
                this.change_chart(key, None, window, cx, |it| it.legend = SIDES[to].1);
            },
        );
        let width = width.map(|now| {
            const WIDTHS: [(&str, Width); 3] = [
                ("As wide as the text", Width::Text),
                ("Wide", Width::Wide),
                ("Full width", Width::Full),
            ];
            let at = WIDTHS.iter().position(|(_, it)| *it == now).unwrap_or(0);
            choice(
                "chart-width",
                "Width",
                WIDTHS.iter().map(|(name, _)| (*name).into()).collect(),
                at,
                cx,
                move |this, to, window, cx| {
                    this.change(window, cx, |editor| {
                        _ = editor.set_width(key, WIDTHS[to].1, None);
                    });
                    this.reveal = false;
                },
            )
        });
        let field = |at: usize| Input::new(&form.texts[at].0).small().aria_label(TEXTS[at]);
        let is_wrong = form.is_wrong;
        let height = field(HEIGHT);
        let height = match is_wrong {
            true => {
                let focused = form.texts[HEIGHT].0.focus_handle(cx).is_focused(window);
                crate::ui::wrong(height, focused, cx).into_any_element()
            }
            false => height.into_any_element(),
        };
        // As long as each other, so nothing moves when it is wrong.
        let start = if is_wrong { "Must be" } else { "From" };
        let note = format!("{start} {} to {} pixels", HEIGHTS.0, HEIGHTS.1);
        let said = match is_wrong {
            true => LiveRegion::new("wrong-height", note.clone()).into_any_element(),
            false => note.clone().into_any_element(),
        };
        let note = div()
            .id("height-note")
            .max_w_full()
            .aria_label(note)
            .text_xs()
            .text_color(if is_wrong {
                roles.danger
            } else {
                roles.text_muted
            })
            .child(said)
            .test_support();
        let height = row().child(div().w(px(80.)).child(height)).child(note);
        let close = Button::new("close-chart-options")
            .ghost()
            .small()
            .label("Done")
            .on_click(cx.listener(|this, _, window, cx| this.close_chart_options(window, cx)));
        let delete = Button::new("delete-chart")
            .ghost()
            .small()
            .icon(IconName::Trash)
            .label("Delete chart")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.chart_form = None;
                this.focus.focus(window, cx);
                let place = |at| Spot { text: key, at };
                this.select(place(0), place(1), false, window, cx);
                this.act(Act::Back(By::Letter), window, cx);
            }));
        let first = [
            Some(line("Kind", row().children(kinds))),
            Some(line("Names", row().child(names).child(adds_up))),
            Some(line("Numbers", numbers)),
            (!look.is_empty()).then(|| line("Look", row().children(look))),
            Some(line("Legend", row().child(legend))),
        ];
        let first: Vec<_> = first.into_iter().flatten().collect();
        let axis = |name, at| (!is_pie).then(|| line(name, div().child(field(at))));
        let second = [
            Some(line("Title", div().child(field(0)))),
            axis("Lower axis", 1),
            axis("Side axis", 2),
            Some(line("Height", height)),
            width.map(|it| line("Width", row().child(it))),
        ];
        let second: Vec<_> = second.into_iter().flatten().collect();
        let of_pie = is_pie.then(|| {
            div()
                .text_xs()
                .text_color(roles.text_muted)
                .child("The legend and the height of a pie are for Confluence. Jirst always draws a pie this way.")
        });
        let half = || v_flex().flex_1().flex_basis(px(300.)).min_w_0().gap_2();
        let is_new = form.is_new.clone();
        let reveal = canvas(
            move |bounds: Bounds<gpui_kit::Pixels>, window, _| {
                let view = window.content_mask().bounds;
                if is_new.take() && bounds.bottom() > view.bottom() {
                    let mut bounds = bounds;
                    // The list keeps a caret away from the bottom, but the more of the chart can
                    // be seen above the form, the better.
                    let height = bounds.size.height - (BELOW - px(16.));
                    // It does nothing for what is in view already.
                    let least = view.bottom() + px(1.) - bounds.origin.y;
                    bounds.size.height = height.max(least).clamp(px(1.), view.size.height);
                    window.request_autoscroll(bounds);
                }
            },
            |_, (), _, _| (),
        );
        let drawn = v_flex()
            .id("chart-form")
            .relative()
            .role(Role::Group)
            .aria_label("Chart options")
            .track_focus(&form.focus)
            .cursor_default()
            .p_3()
            .gap_2()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(roles.line)
            .bg(roles.raised)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|this, _: &Close, window, cx| {
                this.close_chart_options(window, cx);
            }))
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_chart_options(window, cx);
                    }
                }),
            )
            .child(reveal.absolute().inset_0())
            .child(
                // Next to each other when there is room, so that more of the chart stays in view.
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap_x_6()
                    .gap_y_2()
                    .child(half().children(first))
                    .child(half().children(second).children(of_pie)),
            )
            .child(h_flex().justify_between().child(delete).child(close))
            .test_support();
        Some(drawn.into_any_element())
    }
}

/// The colours that someone chose, as numbers.
fn colours_of(setup: &Setup) -> Vec<Option<[u8; 3]>> {
    let read = |hex: &String| {
        let hex = hex
            .strip_prefix('#')
            .filter(|it| it.len() == 6 && it.is_ascii())?;
        let part = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
        Some([part(0)?, part(2)?, part(4)?])
    };
    let colour = |at: usize| setup.colours.get(at)?.as_ref().and_then(read);
    (0..setup.series.len()).map(colour).collect()
}

/// A column with names isn't one with numbers too.
fn name_by(setup: &mut Setup, column: usize) {
    let was = std::mem::replace(&mut setup.names, column);
    if let Some(at) = setup.series.iter().position(|it| *it == column) {
        // They change places, so a chart always has numbers.
        setup.series[at] = was;
        let is_twice = setup.series.iter().filter(|it| **it == was).count() > 1;
        if is_twice {
            setup.series.remove(at);
            if at < setup.colours.len() {
                setup.colours.remove(at);
            }
        }
    }
}

/// Draws the pie of another column. The others stay for when it becomes bars again.
fn slices_of(setup: &mut Setup, column: usize) {
    match setup.series.iter().position(|it| *it == column) {
        Some(at) => {
            setup.colours.resize(setup.series.len(), None);
            setup.series.swap(0, at);
            setup.colours.swap(0, at);
        }
        None => match setup.series.first_mut() {
            Some(first) => *first = column,
            None => setup.series.push(column),
        },
    }
}

/// With more columns than this, a menu chooses which ones are drawn.
const MANY: usize = 12;

/// Puts a column in the chart, at its place among the others, or takes it out.
fn draw_column(setup: &mut Setup, column: usize, is_on: bool) {
    setup.colours.resize(setup.series.len(), None);
    let at = setup.series.iter().position(|it| *it == column);
    match (at, is_on) {
        (None, true) => {
            let at = setup.series.iter().position(|it| *it > column);
            let at = at.unwrap_or(setup.series.len());
            setup.series.insert(at, column);
            setup.colours.insert(at, None);
        }
        (Some(at), false) if setup.series.len() > 1 => {
            setup.series.remove(at);
            setup.colours.remove(at);
        }
        _ => {}
    }
}

/// A menu that turns the columns with numbers of a wide table on and off.
fn many_columns(
    all: Vec<SharedString>,
    setup: &Setup,
    cx: &mut Context<RichText>,
    choose: impl Fn(&mut RichText, usize, bool, &mut Window, &mut Context<RichText>) + 'static,
) -> AnyElement {
    let (view, choose) = (cx.weak_entity(), Rc::new(choose));
    let (names, series) = (setup.names, setup.series.clone());
    let shown = format!("{} of {} columns", series.len(), all.len() - 1);
    Button::new("chart-columns")
        .small()
        .label(shown.clone())
        .accessibility_label(format!("Columns with the numbers: {shown}"))
        .dropdown_caret(true)
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            let menu = menu.scrollable(true).max_h(px(320.));
            let columns = all.iter().enumerate().filter(|(at, _)| *at != names);
            columns.fold(menu, |menu, (at, name)| {
                let (view, choose) = (view.clone(), choose.clone());
                let is_on = series.contains(&at);
                let item = PopupMenuItem::new(name.clone())
                    .checked(is_on)
                    // A chart needs one.
                    .disabled(is_on && series.len() == 1);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| choose(this, at, !is_on, window, cx));
                }))
            })
        })
        .into_any_element()
}

/// A button with a menu to choose one from.
fn choice(
    id: &'static str,
    label: &'static str,
    all: Vec<SharedString>,
    now: usize,
    cx: &mut Context<RichText>,
    choose: impl Fn(&mut RichText, usize, &mut Window, &mut Context<RichText>) + 'static,
) -> AnyElement {
    let (view, choose) = (cx.weak_entity(), Rc::new(choose));
    let shown = all.get(now).cloned().unwrap_or_default();
    Button::new(id)
        .small()
        .max_w(px(240.))
        .label(shown.clone())
        .accessibility_label(format!("{label}: {shown}"))
        // A long name is cut.
        .when(shown.len() > 24, |it| it.tooltip(shown.clone()))
        .dropdown_caret(true)
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            let menu = menu.scrollable(true).max_h(px(320.));
            all.iter().enumerate().fold(menu, |menu, (at, name)| {
                let (view, choose) = (view.clone(), choose.clone());
                let item = PopupMenuItem::new(name.clone()).checked(at == now);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| choose(this, at, window, cx));
                }))
            })
        })
        .into_any_element()
}

fn colour_button(
    at: usize,
    of: SharedString,
    now: ChartColour,
    cx: &mut Context<RichText>,
    choose: impl Fn(&mut RichText, ChartColour, &mut Window, &mut Context<RichText>) + 'static,
) -> AnyElement {
    let (view, choose) = (cx.weak_entity(), Rc::new(choose));
    let dot = |colour: Hsla| div().size_3().rounded(px(3.)).bg(colour);
    let name = COLOURS.iter().find(|(_, it)| *it == now);
    let name = name.map_or("Grey", |(name, _)| *name);
    Button::new(("chart-colour", at))
        .ghost()
        .xsmall()
        .accessibility_label(format!("Colour of {of}: {name}"))
        .child(dot(now.of(cx.roles())))
        .hint(format!("Colour of {of}"))
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            COLOURS.iter().fold(menu, |menu, (name, colour)| {
                let (view, choose, colour) = (view.clone(), choose.clone(), *colour);
                let item = PopupMenuItem::element(move |_, cx| {
                    h_flex()
                        .gap_2()
                        .child(dot(colour.of(cx.roles())))
                        .child(*name)
                });
                menu.item(item.checked(colour == now).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| choose(this, colour, window, cx));
                }))
            })
        })
        .into_any_element()
}
