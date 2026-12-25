//! How each kind of gadget is drawn. A new kind gets its line in [`view`].

mod activity;
mod calendar;
mod links;
mod tables;
mod text;
mod versions;

use std::{cell::Cell, rc::Rc, sync::Arc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, IntoElement, Pixels, SharedString, WeakEntity, Window,
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::dashboards::{Filled, GadgetKind, Setup};

use super::{Known, gadget::GadgetFrame};
use crate::{
    all_work::{Base, Search},
    shell::Shell,
    theme::ActiveRoles,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GadgetSize {
    Narrow,
    Wide,
}

/// What a gadget can use, next to what it shows.
pub struct Around {
    pub shell: WeakEntity<Shell>,
    pub known: Arc<Known>,
    /// The query that it is about.
    pub jql: Option<String>,
    pub setup: Setup,
    pub title: SharedString,
    pub size: GadgetSize,
    pub width: Pixels,
    /// To scroll to where the keyboard is.
    pub frame: WeakEntity<GadgetFrame>,
    /// Goes up when there is something else to show.
    pub version: u64,
    pub now: DateTime<Utc>,
}

/// One per kind. It keeps what someone does in the gadget, such as the month they look at.
pub trait GadgetView {
    /// How high the content is, close enough for the first time that someone sees it.
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(280.)
    }

    /// `cx` is of the frame, which has given this view away for the moment.
    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        window: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement;

    /// Someone goes to another page or month.
    fn go_to(&mut self, _: i32) {}
}

/// `None` for a kind that comes later.
pub fn view(kind: &GadgetKind) -> Option<Box<dyn GadgetView>> {
    Some(match kind.id {
        "assigned-to-me-gadget"
        | "in-progress-gadget"
        | "voted-gadget"
        | "watched-gadget"
        | "filter-results-gadget" => Box::<tables::Table>::default(),
        "favourite-filters-gadget" | "quicklinks-gadget" | "project-gadget" => {
            Box::new(links::Links)
        }
        "labels-gadget" => Box::new(links::Labels),
        "introduction-dashboard-item" => Box::<text::Text>::default(),
        "activitystream-gadget" => Box::new(activity::Stream),
        "road-map-gadget" => Box::new(versions::RoadMap),
        "issuescalendar-gadget" => Box::<calendar::Calendar>::default(),
        "spacer-gadget" => Box::new(Spacer),
        _ => return None,
    })
}

/// The work items whose facts are on the screen.
pub fn shown_items(filled: &Filled) -> Vec<u64> {
    match filled {
        Filled::Table { results, .. } => results.ids.clone(),
        Filled::Activity(all) => all.iter().map(|it| it.item).collect(),
        Filled::Calendar { items, .. } => items.iter().map(|(_, id)| *id).collect(),
        _ => Vec::new(),
    }
}

struct Spacer;

impl GadgetView for Spacer {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(0.)
    }

    fn draw(
        &mut self,
        _: &Filled,
        _: &Around,
        _: &mut Window,
        _: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        div().into_any_element()
    }
}

/// Does something with the shell after a press.
fn press(
    around: &Around,
    act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    let shell = around.shell.clone();
    move |_, window, cx| {
        let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
    }
}

/// A button that comes into view when the keyboard goes to it. GPUI doesn't scroll for that.
#[derive(IntoElement)]
struct Follow {
    id: SharedString,
    button: Button,
    frame: WeakEntity<GadgetFrame>,
}

impl Follow {
    fn new(id: impl Into<SharedString>, button: Button, around: &Around) -> Follow {
        Follow {
            id: id.into(),
            button,
            frame: around.frame.clone(),
        }
    }

    fn with(mut self, change: impl FnOnce(Button) -> Button) -> Follow {
        self.button = change(self.button);
        self
    }
}

impl RenderOnce for Follow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(format!("follow-{}", self.id));
        let state = window.use_keyed_state(key, cx, |_, cx| {
            (cx.focus_handle().tab_stop(true), Rc::new(Cell::new(false)))
        });
        let (focus, was_here) = state.read(cx).clone();
        let (button, frame) = (self.button.track_focus(&focus), self.frame);
        let place = move |bounds, window: &mut Window, cx: &mut App| {
            let is_here = focus.is_focused(window);
            // Only once, so someone can still scroll away.
            if !was_here.replace(is_here) && is_here && window.last_input_was_keyboard() {
                let frame = frame.clone();
                cx.defer(move |cx| drop(frame.update(cx, |it, cx| it.reveal(bounds, cx))));
            }
        };
        let around = div().min_w_0().max_w_full().on_prepaint(place);
        around.child(button)
    }
}

/// Text that goes somewhere.
fn link(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    around: &Around,
    to: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> Follow {
    let (id, label) = (id.into(), label.into());
    let button = Button::new(id.clone())
        .link()
        .small()
        .min_w_0()
        .max_w_full()
        .accessibility_label(label.clone())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(crate::ui::name("name", label)),
        )
        .on_click(to);
    Follow::new(id, button, around)
}

/// A number, or anything else about several work items, that opens them in "All work".
fn to_all_work(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    jql: String,
    base: Option<Base>,
    around: &Around,
) -> Follow {
    let search = Search { jql, base };
    let to = press(around, move |shell, window, cx| {
        shell.search_for(search.clone(), window, cx);
    });
    link(id, label, around, to)
}

/// Said in the place of rows.
fn nothing(text: &'static str, cx: &App) -> AnyElement {
    let text = div()
        .text_sm()
        .text_color(cx.roles().text_muted)
        .child(text);
    text.into_any_element()
}
