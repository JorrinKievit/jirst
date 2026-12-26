//! The summary and the description of the work item: reading them, and writing them in their
//! place.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Entity, Focusable, IntoElement,
    Pixels, Point, Role, SharedString, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt, TextSelection},
    component::{
        ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    ask::FormField,
    edits::{Change, Edit, EditState},
};
use serde_json::Value;

use super::{Content, Open, Panel, fields::How, part, related::pressable_with, rich_text::TickFn};
use crate::{
    edit::comment::{
        CommentEditor, DESCRIPTION, DISCARD, Follows, Purpose, confirm, forget_description,
        unfinished_description, unsaved_words,
    },
    editor::{self, InBlock},
    shortcuts::EditDescription,
    theme::ActiveRoles,
};

const CHANGED: &str = "Someone else changed this while you were writing.";
const SENT_AGAIN: &str = "Your earlier text is on its way again. Saving this one replaces it.";
/// The edge of the editor and its buttons, below the text.
const BELOW: Pixels = px(56.);
const UNSAVED: &str = "You have unsaved changes";

/// The description while someone writes it.
pub(super) struct Writing {
    pub editor: Entity<CommentEditor>,
    /// What Jira has by now, when that isn't what someone started with.
    theirs: Option<Rc<[Block]>>,
    /// It is an own change that Jira refused, and that goes again.
    is_own: bool,
    shows_theirs: bool,
    /// How far the panel scrolled to keep the text in place. It goes back when this closes.
    scrolled: Pixels,
}

impl Content {
    /// The field, when someone can change it.
    fn description_field(&self) -> Option<&FormField> {
        let mut all = self.fields.iter();
        match &all.find(|it| it.id == DESCRIPTION)?.how {
            How::Edit(field) => Some(field),
            _ => None,
        }
    }
}

/// A line with something to do about it.
fn line(
    id: &'static str,
    text: &'static str,
    needs_you: bool,
    acts: impl IntoIterator<Item = Button>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .id(id)
        .role(Role::Status)
        .aria_label(text)
        .test_support()
        .flex_wrap()
        .min_h_6()
        .gap_x_2()
        .text_xs()
        .text_color(match needs_you {
            true => cx.roles().text,
            false => cx.roles().text_muted,
        })
        .child(
            h_flex()
                .gap_1p5()
                .children(needs_you.then(|| {
                    let icon = Icon::new(IconName::TriangleAlert).size_3p5();
                    icon.text_color(cx.roles().warning)
                }))
                .child(text),
        )
        .child(h_flex().gap_1().children(acts))
        .into_any_element()
}

fn act(id: &'static str, text: &'static str) -> Button {
    Button::new(id).ghost().xsmall().label(text)
}

impl Panel {
    pub(super) fn description(
        &self,
        open: &Open,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(writing) = &open.description {
            return self.written_description(open, writing, cx);
        }
        let can_change = content.description_field().is_some();
        let button = open.fields.buttons.get(DESCRIPTION);
        let pencil = (can_change && !content.description.is_empty()).then(|| {
            Button::new("change-description")
                .ghost()
                .xsmall()
                .icon(IconName::Pencil)
                .tooltip_with_action("Edit description", &EditDescription, None)
                .accessibility_label("Edit description")
                .when_some(button, |it, button| it.track_focus(button))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.edit(DESCRIPTION, window, cx);
                }))
                .into_any_element()
        });
        let draft = open.has_draft.then(|| {
            let go_on =
                act("keep-editing", "Keep editing").on_click(cx.listener(|this, _, window, cx| {
                    this.edit(DESCRIPTION, window, cx);
                }));
            let discard =
                act("discard-draft", "Discard").on_click(cx.listener(|_, _, window, cx| {
                    let this = cx.weak_entity();
                    let discard = move |window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| this.discard_draft(window, cx));
                    };
                    confirm("Discard your changes?", DISCARD, discard, window, cx);
                }));
            let copy = act("copy-draft", "Copy text").on_click(cx.listener(|this, _, _, cx| {
                if let Some(item) = this.item() {
                    let words = unsaved_words(&this.copy, item);
                    cx.write_to_clipboard(ClipboardItem::new_string(words));
                }
            }));
            let first = if can_change { go_on } else { copy };
            line("unsaved-description", UNSAVED, false, [first, discard], cx)
        });
        let text = match (content.description.is_empty(), can_change) {
            (true, true) => {
                let add = pressable_with("add-description", cx.roles().hover, cx)
                    .role(Role::Button)
                    .aria_label("Add a description")
                    .mx(px(-8.))
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .child("Add a description")
                    .when_some(button, |it, button| it.track_focus(button));
                add.on_click(cx.listener(|this, _, window, cx| {
                    this.edit(DESCRIPTION, window, cx);
                }))
                .test_support()
                .a11y_disabled(false)
                .into_any_element()
            }
            (true, false) => div()
                .text_sm()
                .text_color(cx.roles().text_muted)
                .child("No description")
                .into_any_element(),
            (false, _) => {
                let raw = &content.item.fields[DESCRIPTION];
                // With a draft, a tick would look like a change by someone else.
                let tick = (can_change && !open.has_draft)
                    .then(|| self.tick_description(content, raw))
                    .flatten();
                let text = self.text("description", &content.description);
                let places = Rc::<RefCell<Vec<Bounds<Pixels>>>>::default();
                let drawn = places.clone();
                div()
                    .id("description-text")
                    .test_support()
                    .children(text.map(|it| it.on_tick(tick).tells_places(drawn)))
                    .when(can_change, |it| {
                        // The button beside the heading does the same for the keyboard. Links and
                        // boxes in the text keep a press to themselves.
                        it.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if !TextSelection::has_selection(window, cx) {
                                this.edit_description_at(
                                    &places.borrow(),
                                    event.position(),
                                    window,
                                    cx,
                                );
                            }
                        }))
                    })
                    .into_any_element()
            }
        };
        part("Description", pencil, cx)
            .children(draft)
            .child(text)
            .into_any_element()
    }

    fn written_description(
        &self,
        open: &Open,
        writing: &Writing,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shows = writing.shows_theirs;
        let theirs = writing.theirs.as_ref().map(|theirs| {
            let label = match (shows, writing.is_own) {
                (true, true) => "Hide it",
                (false, true) => "Show it",
                (true, false) => "Hide theirs",
                (false, false) => "Show theirs",
            };
            let toggle = act("show-theirs", label).on_click(cx.listener(|this, _, _, cx| {
                let writing = this.open.as_mut().and_then(|it| it.description.as_mut());
                if let Some(writing) = writing {
                    writing.shows_theirs = !writing.shows_theirs;
                    cx.notify();
                }
            }));
            let text = match theirs.is_empty() {
                true => div()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .child(match writing.is_own {
                        true => "You made it empty",
                        false => "They made it empty",
                    })
                    .into_any_element(),
                false => div()
                    .children(self.text("theirs", theirs))
                    .into_any_element(),
            };
            let text = div()
                .id("their-description")
                .role(Role::Group)
                .aria_label(match writing.is_own {
                    true => "Your earlier description",
                    false => "Their description",
                })
                .test_support()
                .border_l_2()
                .border_color(cx.roles().line_input)
                .pl_3()
                .child(text);
            v_flex()
                .gap_2()
                .child(match writing.is_own {
                    true => line("description-sent-again", SENT_AGAIN, false, [toggle], cx),
                    false => line("description-changed", CHANGED, true, [toggle], cx),
                })
                .when(shows, |it| it.child(text))
        });
        part("Description", None, cx)
            // The letters stay where they were.
            .child(div().mx(-editor::BESIDE).child(writing.editor.clone()))
            // Below it, so the text doesn't move while someone types.
            .children(theirs)
            .on_prepaint(open.reveals(&open.fields.reveal))
            .into_any_element()
    }

    /// Ticks a task in the description, without opening the editor.
    fn tick_description(&self, content: &Content, raw: &Value) -> Option<Rc<TickFn>> {
        let name = content.description_field()?.name.clone();
        let from = raw.clone();
        self.tick(raw, move |to| Change::Field {
            field: DESCRIPTION.into(),
            name: name.clone(),
            from: from.clone(),
            to,
        })
    }

    /// What a press on the box of a task in this text does.
    pub(super) fn tick(
        &self,
        raw: &Value,
        change: impl Fn(Value) -> Change + 'static,
    ) -> Option<Rc<TickFn>> {
        let (shell, item, raw) = (self.shell.clone(), self.item()?, raw.clone());
        Some(Rc::new(move |at, _, cx| {
            if let Some(to) = adf::tick(&raw, at) {
                let _ = shell.update(cx, |shell, cx| shell.edit_in(None, item, change(to), cx));
            }
        }))
    }

    /// For [`Panel::edit`]. Opens the editor, with what someone wrote before if that isn't saved.
    /// `false` when the description can't be changed here.
    pub(super) fn edit_description(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.write_description(true, window, cx)
    }

    /// `reveals`: scrolls until all of the editor shows.
    fn write_description(
        &mut self,
        reveals: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(writing) = self.open.as_ref().and_then(|it| it.description.as_ref()) {
            writing.editor.focus_handle(cx).focus(window, cx);
            return true;
        }
        self.finish(cx);
        let Some(content) = self.content() else {
            return false;
        };
        let Some(field) = content.description_field() else {
            return false;
        };
        let id = content.item.id;
        let was = unfinished_description(&self.copy, id);
        let was = was.unwrap_or_else(|| content.item.fields[DESCRIPTION].clone());
        let purpose = Purpose::Description {
            name: field.name.clone(),
            required: field.required,
            before: self.own_change(id, &was, true),
            was,
        };
        let Some(editor) = self.write(purpose, window, cx) else {
            return false;
        };
        if let Some(open) = &mut self.open {
            // It has its height after the first frame.
            let reveal = open.fields.reveal.clone();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, _| {
                    reveal.set(reveals);
                    window.refresh();
                });
            });
            open.description = Some(Writing {
                editor: editor.clone(),
                theirs: None,
                is_own: false,
                shows_theirs: false,
                scrolled: px(0.),
            });
        }
        self.follow_description(cx);
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        cx.notify();
        true
    }

    /// The caret goes to the letter that was clicked, and that stays under the pointer.
    fn edit_description_at(
        &mut self,
        blocks: &[Bounds<Pixels>],
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_held(window, cx) {
            return;
        }
        let Some(open) = &self.open else { return };
        // The blocks aren't those of what the editor opens with.
        if open.has_draft {
            self.edit(DESCRIPTION, window, cx);
            return;
        }
        let (scroll, covered) = (Some(open.scroll.clone()), open.covered);
        let ends = blocks.first().zip(blocks.last());
        // A long text gets a box that scrolls itself. A short one keeps its height, and only its
        // buttons come above it: there is room for those when the panel scrolls.
        let stays = scroll.filter(|scroll| {
            ends.is_some_and(|(first, last)| {
                let height = last.bottom() - first.top() + px(24.);
                height <= window.viewport_size().height / 2.
                    && first.top() - editor::ABOVE >= scroll.bounds().top()
                    && last.bottom() + BELOW <= scroll.bounds().bottom() - covered
            })
        });
        if !self.write_description(stays.is_none(), window, cx) {
            return;
        }
        let is_moved = stays.is_some();
        if let Some(scroll) = stays {
            let mut offset = scroll.offset();
            offset.y -= editor::ABOVE;
            scroll.set_offset(offset);
        }
        let writing = self.open.as_mut().and_then(|it| it.description.as_mut());
        let Some(writing) = writing else { return };
        if is_moved {
            writing.scrolled = editor::ABOVE;
        }
        if let Some(at) = InBlock::of(blocks, at) {
            let editor = writing.editor.clone();
            editor.update(cx, |editor, cx| editor.focus_at(at, window, cx));
        }
    }

    /// What the description was before an own change to `now`. Jira doesn't have that change yet, or
    /// refused it.
    fn own_change(&self, item: u64, now: &Value, or_refused: bool) -> Option<Value> {
        let store = self.copy.store.borrow();
        let edits = store.as_ref()?.edits().ok()?;
        let all = edits.into_iter().rev().filter(|it| it.item == item);
        let is_refused = |edit: &Edit| matches!(edit.state, EditState::Refused { .. });
        let mut all = all.filter(|it| or_refused || !is_refused(it));
        all.find_map(|edit| match edit.change {
            Change::Field {
                field, from, to, ..
            } if field == DESCRIPTION && adf::same(&to, now) => Some(from),
            _ => None,
        })
    }

    /// Looks whether someone else changed the description in the meantime.
    pub(super) fn follow_description(&mut self, cx: &mut App) {
        let unsent = self.content().and_then(|it| {
            self.open.as_ref()?.description.as_ref()?;
            self.own_change(it.item.id, &it.item.fields[DESCRIPTION], false)
        });
        let Some(open) = &mut self.open else { return };
        let (Some(writing), Some(content)) = (&mut open.description, &open.content) else {
            return;
        };
        let now = &content.item.fields[DESCRIPTION];
        let is_going = unsent.is_some();
        let follows = writing
            .editor
            .update(cx, |editor, cx| editor.follow(now, unsent, cx));
        match follows {
            // Still what it was a moment ago.
            Follows::Same if writing.is_own && is_going => {}
            Follows::Same | Follows::Refused => (writing.theirs, writing.is_own) = (None, false),
            Follows::SentAgain | Follows::Other => {
                writing.theirs = Some(content.description.clone());
                writing.is_own = follows == Follows::SentAgain;
            }
        }
    }

    fn discard_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        forget_description(&self.copy, open.view.id);
        open.has_draft = false;
        // Its button is gone.
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The editor of the description is done.
    pub(super) fn left_description(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        if let Some(writing) = open.description.take() {
            let mut offset = open.scroll.offset();
            offset.y = (offset.y + writing.scrolled).min(px(0.));
            open.scroll.set_offset(offset);
        }
        open.has_draft = false;
        let button = open.fields.buttons.get(DESCRIPTION);
        button.unwrap_or(&self.focus).focus(window, cx);
        cx.notify();
    }

    /// The summary, which opens in its place.
    pub(super) fn summary(
        &self,
        open: &Open,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let summary = content.item.fields["summary"].as_str();
        let summary: SharedString = summary.unwrap_or(&content.item.key).to_string().into();
        let in_place = open.fields.in_place.as_ref();
        let in_place = in_place.filter(|it| it.field == "summary");
        let can_change = content.fields.iter().any(|it| it.id == "summary");
        let button = open.fields.buttons.get("summary").filter(|_| can_change);
        let heading = div()
            .id("summary")
            .role(Role::Heading)
            .aria_label(summary.clone())
            .test_support();
        let heading = match (in_place, button) {
            (Some(it), _) => heading.child(it.editor.clone()),
            (None, Some(button)) => heading.child(
                pressable_with("change-summary", cx.roles().hover, cx)
                    .role(Role::Button)
                    .aria_label(format!("Edit summary: {summary}"))
                    .px_2()
                    .py_1()
                    .child(crate::ui::title(div().min_w_0().flex_1()).child(summary))
                    .track_focus(button)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.edit("summary", window, cx);
                    }))
                    .test_support()
                    .a11y_disabled(false),
            ),
            (None, None) => heading.child(crate::ui::title(div().px_2().py_1()).child(summary)),
        };
        // The text stays in line with what is below it, with and without the editor around it.
        let heading = heading.mx(px(-8.)).my(px(-4.));
        match in_place {
            Some(_) => heading
                .on_prepaint(open.reveals(&open.fields.reveal))
                .into_any_element(),
            None => heading.into_any_element(),
        }
    }
}
