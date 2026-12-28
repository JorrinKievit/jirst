//! What opens at a link, date or status in the text.

use std::{ops::Range, rc::Rc};

use chrono::{Datelike, NaiveDate};
use gpui_kit::{
    Context, Entity, Focusable, IntoElement, Keystroke, MouseButton, Role, SharedString,
    Subscription, Window, anchored,
    assets::IconName,
    base::{POPUP_PRIORITY, TestSupportExt, layer_priority},
    component::{
        FocusTrapElement, Sizable, ThemeStyled,
        button::{Button, ButtonVariants},
        calendar::{CalendarEvent, CalendarState, Date},
        h_flex,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::Inline,
    editor::{ATOM, Act, By, MediaAt, Node, Selection, Spot, Stands, web_address},
};

use serde_json::Value;

use super::{
    RichText, RichTextEvent, Wants, links,
    macros::Came,
    templates::{self, TemplateList},
    toolbar::swatch,
    whole,
};
use crate::{
    panel::rich_text::{Source, special},
    shortcuts::Close,
    theme::ActiveRoles,
    ui::{month, wrong},
};

/// Jira's names for the colours of a status in a text, in its order.
const STATUS_COLORS: [(&str, &str); 6] = [
    ("neutral", "Grey"),
    ("purple", "Purple"),
    ("blue", "Blue"),
    ("red", "Red"),
    ("yellow", "Yellow"),
    ("green", "Green"),
];

/// Which link a popup is about, or what becomes one.
#[derive(Clone, Copy)]
pub struct LinkTo {
    pub on: Selection,
    /// The link shows as one piece, and is here.
    pub card: Option<Spot>,
}

pub enum Popup {
    /// The address of a link, with what can be done with it.
    Link { url: String, link: LinkTo },
    /// Asks for the address.
    Address {
        input: Entity<InputState>,
        wrong: bool,
        link: LinkTo,
        _enter: Subscription,
    },
    Date {
        calendar: Entity<CalendarState>,
        at: Spot,
        _chosen: Subscription,
    },
    Status {
        input: Entity<InputState>,
        color: String,
        at: Spot,
        _enter: Subscription,
    },
    /// What can be done with a picture or file of a page.
    Media { at: Spot },
    /// What can be done with a synced block.
    Synced {
        /// Of a copy that is found.
        source: Option<Rc<Source>>,
        is_copy: bool,
        at: Spot,
    },
    /// What can be done with a macro.
    Macro { at: Spot },
    /// Every macro that can be put here.
    Macros {
        list: crate::reports::source::Choosing,
        at: Spot,
    },
    /// Asks whether the page shows what is behind an address.
    Shows {
        url: String,
        site: &'static str,
        link: LinkTo,
    },
    Templates {
        list: Entity<TemplateList>,
        at: Spot,
        _chosen: Subscription,
    },
    /// Asks for the name of a new template.
    NewTemplate {
        input: Entity<InputState>,
        /// Of the whole text, because nothing was selected.
        is_whole: bool,
        /// Saving was tried without a name.
        is_nameless: bool,
        document: Value,
        at: Spot,
        _enter: Subscription,
    },
    CellColour {
        at: Spot,
        /// The focus of "No colour" and then of each colour: arrows go from one to the other.
        places: Vec<gpui_kit::FocusHandle>,
    },
    /// Asks for the width of a column, or of the whole table.
    Width {
        input: Entity<InputState>,
        of_table: bool,
        /// Saving was tried with something else than a number that fits.
        is_wrong: bool,
        at: Spot,
        _enter: Subscription,
    },
    /// Asks how large a new table is.
    TableSize { at: Spot, rows: u16, columns: u16 },
}

impl Popup {
    fn at(&self) -> Spot {
        match self {
            Popup::Link { link, .. } | Popup::Address { link, .. } | Popup::Shows { link, .. } => {
                link.on.anchor
            }
            Popup::Date { at, .. }
            | Popup::Status { at, .. }
            | Popup::Media { at }
            | Popup::Synced { at, .. }
            | Popup::Macro { at }
            | Popup::Macros { at, .. }
            | Popup::Templates { at, .. }
            | Popup::NewTemplate { at, .. }
            | Popup::CellColour { at, .. }
            | Popup::Width { at, .. }
            | Popup::TableSize { at, .. } => *at,
        }
    }
}

impl RichText {
    pub fn atom(&self, at: Spot) -> Option<&Inline> {
        let line = &self.text(at.text)?.line;
        let atom = line.atoms.iter().find(|atom| atom.at == at.at)?;
        Some(&atom.inline)
    }

    /// The date, status or link that is selected, and nothing else.
    pub fn selected_atom(&self) -> Option<Spot> {
        let Selection { anchor, head } = self.editor.selection();
        let first = if anchor.at < head.at { anchor } else { head };
        let only = anchor.text == head.text && anchor.at.abs_diff(head.at) == ATOM.len_utf8();
        let atom = self.atom(first).filter(|_| only)?;
        let opens = match atom {
            Inline::Date(_) | Inline::Status { .. } | Inline::Link { .. } => true,
            Inline::Media(_) => self.is_on_page(),
            Inline::Macro(_) => self.about.page,
            Inline::Placeholder(_) => self.about.template,
            _ => false,
        };
        opens.then_some(first)
    }

    /// A click on a date, status or link that is one piece.
    pub fn press_atom(&mut self, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let after = Spot {
            at: at.at + ATOM.len_utf8(),
            ..at
        };
        let Some(atom) = self.atom(at).cloned() else {
            return;
        };
        self.select(after, after, false, window, cx);
        self.popup = match atom {
            Inline::Date(date) => {
                let calendar = cx.new(|cx| {
                    let mut calendar = CalendarState::new(window, cx);
                    if let Some(date) = to_jiff(date) {
                        calendar.set_date(Date::Single(Some(date)), window, cx);
                    }
                    calendar
                });
                let chosen =
                    cx.subscribe_in(&calendar, window, move |this, _, event, window, cx| {
                        let CalendarEvent::Selected(date) = event;
                        if let Some(date) = date.start().and_then(from_jiff) {
                            this.replace_atom(at, Inline::Date(date), window, cx);
                        }
                    });
                calendar.read(cx).focus_handle.clone().focus(window, cx);
                Some(Popup::Date {
                    calendar,
                    at,
                    _chosen: chosen,
                })
            }
            Inline::Status { text, colour } => {
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Name of the status")
                        .default_value(SharedString::from(text))
                });
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
                let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.finish_status(window, cx);
                    }
                });
                Some(Popup::Status {
                    input,
                    color: colour,
                    at,
                    _enter: enter,
                })
            }
            Inline::Link { url } => Some(Popup::Link {
                url,
                link: LinkTo {
                    on: whole(at.text, at.at..after.at),
                    card: Some(at),
                },
            }),
            Inline::Placeholder(_) if self.about.template => {
                self.select(at, after, false, window, cx);
                return self.set_up(at, Came::Before, window, cx);
            }
            other => {
                // The other ones are selected as one.
                self.select(at, after, false, window, cx);
                match other {
                    Inline::Media(_) if self.is_on_page() => Some(Popup::Media { at }),
                    _ if self.selected_macro().is_some() => Some(Popup::Macro { at }),
                    _ => None,
                }
            }
        };
        cx.notify();
    }

    pub fn replace_atom(
        &mut self,
        at: Spot,
        new: Inline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        self.focus.focus(window, cx);
        if self.atom(at) == Some(&new) {
            return cx.notify();
        }
        self.act(Act::Change(at, new), window, cx);
    }

    fn finish_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popup::Status {
            input, color, at, ..
        }) = &self.popup
        else {
            return;
        };
        let (text, colour, at) = (
            input.read(cx).value().trim().to_string(),
            color.clone(),
            *at,
        );
        if text.is_empty() {
            return self.close_popup(window, cx);
        }
        self.replace_atom(at, Inline::Status { text, colour }, window, cx);
    }

    pub fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Something else gets the focus. What was typed as the name of a status counts.
    pub fn leave_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.popup, Some(Popup::Status { .. })) {
            self.finish_status(window, cx);
        }
        self.popup = None;
        cx.notify();
    }

    /// Whether the synced block that is selected is a copy. `None` when something else is.
    pub fn synced_block(&self) -> Option<bool> {
        let Selection { anchor, head } = self.editor.selection();
        if anchor.text != head.text || anchor == head {
            return None;
        }
        match self.leaf(head.text)? {
            Node::Whole(it) if it.name == "syncBlock" => Some(true),
            Node::Whole(it) if it.name == "bodiedSyncBlock" => Some(false),
            _ => None,
        }
    }

    /// Opens what can be done with a synced block, when that is what is selected.
    pub fn open_synced(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(is_copy) = self.synced_block() else {
            return false;
        };
        let head = self.editor.selection().head;
        let source = match self.leaf(head.text) {
            Some(Node::Whole(it)) if is_copy => {
                let id = it.raw["attrs"]["resourceId"].as_str().unwrap_or_default();
                let synced = self.about.pictures.clone();
                (synced.synced)(id, cx).source()
            }
            _ => None,
        };
        if source.is_none() && !self.about.pictures.has_page.get() {
            return false;
        }
        self.popup = Some(Popup::Synced {
            source,
            is_copy,
            at: Spot {
                text: head.text,
                at: 0,
            },
        });
        window.refresh();
        cx.notify();
        true
    }

    /// Asks for the address of a link on the selection, or of the one that the caret is in.
    pub fn open_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_code = matches!(self.around().last(), Some(Node::Text(it)) if it.is_code());
        if is_code || self.about.plain {
            return;
        }
        let mut on = self.editor.selection();
        if self.is_on_page() && on.anchor.text == on.head.text {
            let at = Spot {
                text: on.head.text,
                at: on.anchor.at.min(on.head.at),
            };
            // With a block of its own the caret is on it, and nothing needs to be selected.
            let is_on = |it: &MediaAt| on.anchor != on.head || it.stands != Stands::InLine;
            if self.editor.media_at(at).is_some_and(|it| is_on(&it)) {
                // The link of a picture is one of its options.
                return cx.emit(RichTextEvent::Wants(Wants::Media(at)));
            }
        }
        let mut url = self.editor.marks().link.unwrap_or_default();
        let card = self.selected_atom().filter(|at| {
            let link = self.atom(*at);
            matches!(link, Some(Inline::Link { .. }))
        });
        if let Some(Inline::Link { url: of_card }) = card.and_then(|at| self.atom(at)) {
            url.clone_from(of_card);
        } else if let Some((of_block, _)) = self.editor.card_at(on.head.text) {
            url = of_block;
        } else if on.anchor == on.head
            && let Some(text) = self.text(on.head.text)
        {
            let here = |(of, it): &(&str, Range<usize>)| {
                *of == url && it.start <= on.head.at && on.head.at <= it.end
            };
            if let Some((_, range)) = links(text).into_iter().find(here) {
                on = whole(on.head.text, range);
            }
        }
        self.ask_address(url, LinkTo { on, card }, window, cx);
    }

    /// Opens a link that someone is writing. The page knows where its own go.
    pub fn go_to_link(&mut self, url: &str, cx: &mut Context<Self>) {
        match self.is_on_page() {
            true => cx.emit(RichTextEvent::Wants(Wants::Open(url.into()))),
            false => cx.open_url(url),
        }
    }

    fn ask_address(
        &mut self,
        url: String,
        link: LinkTo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_on_page() {
            self.popup = None;
            self.focus.focus(window, cx);
            cx.notify();
            let url = Some(url).filter(|it| !it.is_empty());
            let over = link.on;
            return cx.emit(RichTextEvent::Wants(Wants::Link { over, url }));
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://example.com")
                .default_value(SharedString::from(url))
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.finish_link(window, cx),
            InputEvent::Change => {
                if let Some(Popup::Address { wrong, .. }) = &mut this.popup {
                    *wrong = false;
                    cx.notify();
                }
            }
            _ => {}
        });
        self.popup = Some(Popup::Address {
            input,
            wrong: false,
            link,
            _enter: enter,
        });
        cx.notify();
    }

    fn finish_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popup::Address {
            input, wrong, link, ..
        }) = &mut self.popup
        else {
            return;
        };
        let Some(url) = address(&input.read(cx).value()) else {
            *wrong = true;
            return cx.notify();
        };
        let link = *link;
        match link.card {
            Some(at) => self.replace_atom(at, Inline::Link { url }, window, cx),
            None => self.act_on(link, Act::Link(Some(url)), window, cx),
        }
    }

    fn remove_link(&mut self, link: LinkTo, window: &mut Window, cx: &mut Context<Self>) {
        let act = match link.card {
            Some(_) => Act::Back(By::Letter),
            None => Act::Link(None),
        };
        self.act_on(link, act, window, cx);
    }

    /// Changes a link, and goes on after it.
    fn act_on(&mut self, link: LinkTo, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.focus.focus(window, cx);
        self.editor.select(link.on);
        self.act(act, window, cx);
        let Selection { anchor, head } = self.editor.selection();
        let (_, end) = self.in_order(anchor, head);
        self.select(end, end, false, window, cx);
    }

    pub fn draw_popup(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let roles = cx.roles();
        let popup = self.popup.as_ref()?;
        let (name, content) = match popup {
            Popup::Link { url, link } => {
                let link = *link;
                let (open, change) = (url.clone(), url.clone());
                let address = SharedString::from(url.clone());
                let shown = address.clone();
                let is_missing = (self.about.pictures.is_missing)(url);
                let address = match is_missing {
                    true => "This page doesn't exist yet".into(),
                    false => address,
                };
                let address = div()
                    .id("address")
                    .max_w(px(280.))
                    .truncate()
                    .px_1()
                    .text_sm()
                    .text_color(roles.text_muted)
                    .child(address.clone())
                    .tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx))
                    .aria_label(address)
                    .test_support();
                let show = self.show_button(url, link, cx);
                let row = h_flex()
                    .gap_1()
                    .p_1()
                    .child(address)
                    .child(
                        Button::new("open-link")
                            .ghost()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("Open")
                            .track_focus(&self.open_focus)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.is_on_page() {
                                    this.close_popup(window, cx);
                                }
                                this.go_to_link(&open, cx);
                            })),
                    )
                    .child(
                        Button::new("change-link")
                            .ghost()
                            .small()
                            .label("Change")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ask_address(change.clone(), link, window, cx);
                            })),
                    )
                    .child(
                        Button::new("remove-link")
                            .ghost()
                            .small()
                            .label("Remove")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_link(link, window, cx)
                            })),
                    )
                    .children(show);
                ("Link", row.into_any_element())
            }
            Popup::Address {
                input,
                wrong: is_wrong,
                ..
            } => {
                let field = Input::new(input).aria_label("Address of the link");
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                let field = match is_wrong {
                    true => wrong(field, focused, cx).into_any_element(),
                    false => field.into_any_element(),
                };
                let error = is_wrong.then(|| {
                    div()
                        .id("link-error")
                        .role(Role::Alert)
                        .aria_label("Use a web address, like https://example.com")
                        .text_sm()
                        .text_color(roles.danger)
                        .child("Use a web address, like https://example.com")
                        .test_support()
                });
                let row = h_flex().gap_2().child(div().flex_1().child(field)).child(
                    Button::new("save-link")
                        .primary()
                        .label("Save")
                        .on_click(cx.listener(|this, _, window, cx| this.finish_link(window, cx))),
                );
                let label = div()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child("Address");
                let form = v_flex().w(px(360.)).p_2().gap_2();
                let form = form.child(label).child(row).children(error);
                ("Link", form.into_any_element())
            }
            Popup::Date { calendar, .. } => {
                let calendar = month(calendar, jiff::civil::Weekday::Monday, cx);
                ("Date", calendar.into_any_element())
            }
            Popup::Status { input, color, .. } => {
                let colors = STATUS_COLORS.map(|(id, name)| {
                    let look = special(
                        &Inline::Status {
                            text: name.into(),
                            colour: id.into(),
                        },
                        cx,
                    );
                    let (_, look) = look.unwrap_or_default();
                    let is_on = color == id;
                    swatch(name, is_on, look.background, cx)
                        .text_color(look.style.color.unwrap_or(roles.text))
                        .when(!is_on, |it| it.child("A"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(Popup::Status { color, .. }) = &mut this.popup {
                                *color = id.into();
                            }
                            this.finish_status(window, cx);
                        }))
                        .test_support()
                });
                let form = v_flex()
                    .p_2()
                    .gap_2()
                    .w(px(224.))
                    .child(div().text_xs().text_color(roles.text_muted).child("Status"))
                    .child(Input::new(input).aria_label("Name of the status"))
                    .child(h_flex().gap_2().children(colors));
                ("Status", form.into_any_element())
            }
            Popup::Media { at } => ("Picture or file", self.draw_media_popup(*at, cx)),
            Popup::Synced {
                source,
                is_copy,
                at,
            } => {
                let label = match *is_copy && source.as_ref().is_none_or(|it| !it.may_edit) {
                    true => "Open in browser",
                    false => "Edit in browser",
                };
                let open = self.about.pictures.open.clone();
                let to = self.about.pictures.page_of(source.as_deref());
                let edit = to.map(|to| {
                    Button::new("edit-synced")
                        .ghost()
                        .small()
                        .icon(IconName::ExternalLink)
                        .label(label)
                        .track_focus(&self.open_focus)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_popup(window, cx);
                            // Not now: what opens it can look at this editor.
                            let (open, to) = (open.clone(), to.clone());
                            window.defer(cx, move |window, cx| open(&to, window, cx));
                        }))
                });
                let (node, is_first) = (at.text, edit.is_none());
                let unsync = source.clone().map(|source| {
                    Button::new("unsync")
                        .when(is_first, |it| it.track_focus(&self.open_focus))
                        .ghost()
                        .small()
                        .label("Unsync")
                        .tooltip("Make it normal text, which no longer follows the source")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_popup(window, cx);
                            let content = templates::nodes(&source.document);
                            this.act(Act::Unsync { node, content }, window, cx);
                        }))
                });
                let row = h_flex().gap_1().p_1().children(edit).children(unsync);
                ("Synced block", row.into_any_element())
            }
            Popup::Macro { at } => {
                let row = h_flex().gap_1().p_1();
                let row = row.children(self.macro_buttons(*at, true, cx));
                ("Macro", row.into_any_element())
            }
            Popup::Macros { list, .. } => ("Macros", self.draw_macros(list, cx)),
            Popup::Shows { url, site, link } => {
                ("Show it in the page", self.draw_shows(url, site, *link, cx))
            }
            Popup::Templates { list, .. } => ("Templates", list.clone().into_any_element()),
            Popup::NewTemplate {
                input,
                is_whole,
                is_nameless,
                ..
            } => {
                let form = self.draw_new_template(input, *is_whole, *is_nameless, window, cx);
                ("Save as template", form)
            }
            Popup::CellColour { places, .. } => {
                let colours = self.draw_cell_colours(places, window, cx);
                ("Colour of the cells", colours)
            }
            Popup::Width {
                input,
                of_table,
                is_wrong,
                ..
            } => {
                let form = self.draw_width(input, *of_table, *is_wrong, window, cx);
                ("Width", form)
            }
            Popup::TableSize { rows, columns, .. } => {
                ("Table", self.draw_table_size(*rows, *columns, cx))
            }
        };
        let anchor = self.caret_bounds(popup.at(), false).or(self.last_caret)?;
        let popup = div()
            .id("popup")
            .role(Role::Dialog)
            .aria_label(name)
            // Letters aren't shortcuts here, and Escape is for the popup only.
            .key_context("PopoverContent")
            .on_action(cx.listener(|this, _: &Close, window, cx| {
                this.close_popup(window, cx);
            }))
            .occlude()
            .popover_style(cx)
            .child(content)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.leave_popup(window, cx);
            }))
            .capture_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    // The calendar takes Enter without a letter for a half-typed one of an input
                    // method, and does nothing. With Space it chooses the day.
                    if event.keystroke.key == "enter"
                        && matches!(this.popup, Some(Popup::Date { .. }))
                        && let Ok(space) = Keystroke::parse("space")
                    {
                        cx.stop_propagation();
                        window.defer(cx, move |window, cx| {
                            window.dispatch_keystroke(space, cx);
                        });
                        return;
                    }
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        let list = match &this.popup {
                            Some(Popup::Templates { list, .. }) => Some(list.clone()),
                            _ => None,
                        };
                        let is_done = list.is_some_and(|list| {
                            list.update(cx, |list, cx| list.stop_naming(window, cx))
                        });
                        if !is_done {
                            this.close_popup(window, cx);
                        }
                    }
                }),
            )
            // Tab stays in it. Escape, a choice and a click go back to the text.
            .focus_trap("popup", &self.popup_focus)
            .test_support();
        let popup = anchored()
            .attach(anchor, gpui_kit::Anchor::BottomLeft)
            .offset(point(px(0.), px(4.)))
            .snap_to_window_with_margin(px(8.))
            .child(popup);
        // Also above the dialog that the editor is in.
        Some(deferred(popup).with_priority(layer_priority(POPUP_PRIORITY) + 1))
    }
}

/// An address as people type it, which is often without the first part.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let site = typed.split(['/', ':', '?']).next().unwrap_or_default();
    let is_site = site.contains('.') && !site.starts_with('.') && !site.ends_with('.');
    let with_start = || format!("https://{typed}");
    if is_site && !site.contains('@') {
        return web_address(&with_start());
    }
    web_address(typed)
}

pub fn to_jiff(date: NaiveDate) -> Option<jiff::civil::Date> {
    let year = i16::try_from(date.year()).ok()?;
    jiff::civil::Date::new(year, date.month() as i8, date.day() as i8).ok()
}

pub fn from_jiff(date: jiff::civil::Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year().into(), date.month() as u32, date.day() as u32)
}
