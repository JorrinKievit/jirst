//! Pieces of text to start from: the list of them, and saving a new one.

use std::{cell::OnceCell, rc::Rc, sync::LazyLock};

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Global, IntoElement,
    KeyDownEvent, MouseButton, Render, Role, ScrollHandle, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    editor::{Act, Copied, Editor, Node},
    store::StoreError,
    templates::{Template, built_in},
};
use serde_json::Value;

use super::{RichText, popup::Popup};
use crate::{
    message::Notification,
    panel::rich_text::{self, Around},
    shell::LocalCopy,
    theme::ActiveRoles,
    ui::{enter_bar, name, wrong},
};

const ONLY_YOU: &str = "Only you see your own templates";
const NO_NAME: &str = "Give it a name";

/// Set by the main window: where someone's own templates are.
struct Kept {
    copy: LocalCopy,
    /// Read once, because the menu behind `/` looks at them for every letter.
    known: OnceCell<Rc<[Template]>>,
}

impl Global for Kept {}

pub fn init(copy: LocalCopy, cx: &mut App) {
    cx.set_global(Kept {
        copy,
        known: OnceCell::new(),
    });
}

/// The copy that a choice of this person can be kept in.
pub fn copy(cx: &App) -> Option<LocalCopy> {
    Some(cx.try_global::<Kept>()?.copy.clone())
}

/// Someone's own templates. `None` when they can't be read.
pub fn own(cx: &App) -> Option<Rc<[Template]>> {
    let Some(kept) = cx.try_global::<Kept>() else {
        return Some(Rc::default());
    };
    if let Some(known) = kept.known.get() {
        return Some(known.clone());
    }
    // One that failed is tried again the next time.
    let store = kept.copy.store.borrow();
    let read = store.as_ref()?.templates().ok()?.into();
    Some(kept.known.get_or_init(|| read).clone())
}

/// The ones that come with Jirst, made once.
pub fn from_jirst() -> &'static [Template] {
    static ALL: LazyLock<Vec<Template>> = LazyLock::new(built_in);
    &ALL
}

/// Changes them, and says so when that didn't work. Ones that can't be read stay as they are.
fn change(act: impl FnOnce(&mut Vec<Template>), window: &mut Window, cx: &mut App) -> bool {
    if !cx.has_global::<Kept>() {
        return false;
    }
    let kept = cx.global_mut::<Kept>();
    let changed = (|| {
        let mut store = kept.copy.store.borrow_mut();
        let store = store.as_mut().ok_or(StoreError::Damaged)?;
        let mut all = store.templates()?;
        act(&mut all);
        store.set_templates(&all)
    })();
    kept.known.take();
    if let Err(error) = &changed {
        let error = format!("Your templates weren't changed. {error}");
        window.push_notification(Notification::error(error), cx);
    }
    changed.is_ok()
}

/// What goes in the text.
pub fn nodes(document: &Value) -> Vec<Node> {
    Editor::new(Some(document)).nodes().to_vec()
}

/// This one was chosen.
pub struct Use(pub Value);

/// Someone's own templates and those of Jirst, with how the chosen one looks.
pub struct TemplateList {
    own: Rc<[Template]>,
    /// Someone's own ones can't be read.
    is_unread: bool,
    built_in: &'static [Template],
    around: Rc<Around>,
    /// Someone's own ones come first.
    chosen: usize,
    preview: Rc<[Block]>,
    naming: Option<(Entity<InputState>, Subscription)>,
    /// Saving was tried without a name.
    is_nameless: bool,
    /// The ones that were deleted, with their places. Undo starts at the last one.
    deleted: Vec<(usize, Template)>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

impl EventEmitter<Use> for TemplateList {}

impl Focusable for TemplateList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TemplateList {
    fn new(around: Rc<Around>, cx: &mut Context<Self>) -> TemplateList {
        let mut list = TemplateList {
            own: Rc::default(),
            is_unread: false,
            built_in: from_jirst(),
            around,
            chosen: 0,
            preview: Rc::default(),
            naming: None,
            is_nameless: false,
            deleted: Vec::new(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
        };
        list.read_again(0, cx);
        list
    }

    fn all(&self) -> impl Iterator<Item = &Template> {
        self.own.iter().chain(self.built_in)
    }

    fn choose(&mut self, at: usize, cx: &mut Context<Self>) {
        self.chosen = at.min(self.own.len() + self.built_in.len() - 1);
        self.naming = None;
        self.is_nameless = false;
        self.preview_scroll = ScrollHandle::new();
        let chosen = self.all().nth(self.chosen);
        self.preview = chosen
            .map(|it| adf::read(&it.document).into())
            .unwrap_or_default();
        // Between the two kinds is a line of its own.
        let row = self.chosen + 1 + usize::from(self.chosen >= self.own.len());
        // The first one comes with the line above it.
        let row = match self.chosen {
            0 => 0,
            _ => row - usize::from(self.own.is_empty()),
        };
        self.scroll.scroll_to_item(row);
        cx.notify();
    }

    /// Most of a page down, or up for -1.
    fn scroll_preview(&mut self, by: f32, cx: &mut Context<Self>) {
        let scroll = &self.preview_scroll;
        let mut to = scroll.offset();
        to.y =
            (to.y - scroll.bounds().size.height * 0.8 * by).clamp(-scroll.max_offset().y, px(0.));
        scroll.set_offset(to);
        cx.notify();
    }

    fn insert(&mut self, cx: &mut Context<Self>) {
        if let Some(it) = self.all().nth(self.chosen) {
            cx.emit(Use(it.document.clone()));
        }
    }

    /// Someone's own templates changed.
    fn read_again(&mut self, chosen: usize, cx: &mut Context<Self>) {
        let own = own(cx);
        self.is_unread = own.is_none();
        self.own = own.unwrap_or_default();
        self.choose(chosen, cx);
    }

    fn start_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(was) = self.own.get(self.chosen).map(|it| it.name.clone()) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(was));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.take_name(window, cx);
            }
        });
        self.naming = Some((input, enter));
        cx.notify();
    }

    fn take_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.naming else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        self.is_nameless = name.is_empty();
        if self.is_nameless {
            cx.notify();
            return;
        }
        let at = self.chosen;
        let rename = |all: &mut Vec<Template>| {
            if let Some(it) = all.get_mut(at) {
                it.name = name;
            }
        };
        if change(rename, window, cx) {
            self.read_again(at, cx);
            self.focus.focus(window, cx);
        }
    }

    /// Says whether there was a name to stop typing.
    pub fn stop_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was = self.naming.take().is_some();
        self.is_nameless = false;
        if was {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.chosen;
        let Some(it) = self.own.get(at).cloned() else {
            return;
        };
        let delete = |all: &mut Vec<Template>| {
            if at < all.len() {
                all.remove(at);
            }
        };
        if change(delete, window, cx) {
            self.deleted.push((at, it));
            self.read_again(at, cx);
            self.focus.focus(window, cx);
        }
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, it)) = self.deleted.last().cloned() else {
            return;
        };
        if change(|all| all.insert(at.min(all.len()), it), window, cx) {
            self.deleted.pop();
            self.read_again(at, cx);
            self.focus.focus(window, cx);
        }
    }

    fn row(&self, at: usize, it: &Template, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let is_chosen = at == self.chosen;
        let title = SharedString::from(it.name.clone());
        h_flex()
            .id(("template", at))
            .role(Role::ListBoxOption)
            .aria_label(title.clone())
            .aria_selected(is_chosen)
            .relative()
            .h_8()
            .px_2()
            .flex_shrink_0()
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .map(|row| match is_chosen {
                true => {
                    let bar = enter_bar(cx).left(px(2.));
                    row.bg(roles.selected).aria_active_descendant().child(bar)
                }
                false => row.hover(|row| row.bg(roles.hover)),
            })
            .child(div().min_w_0().child(name("template-name", title)))
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    // A name that is being typed isn't thrown away.
                    this.take_name(window, cx);
                    this.choose(at, cx);
                    if event.click_count() == 2 {
                        this.insert(cx);
                    }
                }),
            )
            .test_support()
            .into_any_element()
    }

    fn rows(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let head = |text: &'static str| {
            div()
                .px_2()
                .pt_2()
                .pb_1()
                .flex_shrink_0()
                .text_xs()
                .text_color(roles.text_muted)
                .child(text)
                .into_any_element()
        };
        let mut rows = Vec::new();
        for (at, it) in self.all().enumerate() {
            if at == self.own.len() {
                rows.push(head("From Jirst"));
            } else if at == 0 {
                rows.push(head("Yours"));
            }
            rows.push(self.row(at, it, cx));
        }
        let list = v_flex()
            .id("templates")
            .role(Role::ListBox)
            .aria_label("Templates")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this.focus.is_focused(window) {
                    return;
                }
                let count = this.own.len() + this.built_in.len();
                match &*event.keystroke.key {
                    "down" => this.choose((this.chosen + 1) % count, cx),
                    "up" => this.choose((this.chosen + count - 1) % count, cx),
                    "enter" => this.insert(cx),
                    "pagedown" => this.scroll_preview(1., cx),
                    "pageup" => this.scroll_preview(-1., cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .size_full()
            .p_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
            .test_support();
        div()
            .relative()
            .w(px(200.))
            .flex_shrink_0()
            .border_r_1()
            .border_color(roles.line)
            .child(list)
            .when(self.focus.is_focused(window), |it| {
                // Inside it, because what is next to it would lie on a ring around it.
                let ring = div().absolute().inset_0().border_2();
                let ring = ring.rounded(cx.theme().radius);
                it.child(ring.border_color(roles.accent_text))
            })
            .into_any_element()
    }

    fn buttons(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some((input, _)) = &self.naming {
            let is_nameless = self.is_nameless && input.read(cx).value().trim().is_empty();
            let focused = input.focus_handle(cx).is_focused(window);
            let field = Input::new(input).small().aria_label("Name of the template");
            let input = match is_nameless {
                true => wrong(field, focused, cx).into_any_element(),
                false => field.into_any_element(),
            };
            let save = Button::new("save-template-name")
                .primary()
                .small()
                .label("Save")
                .on_click(cx.listener(|this, _, window, cx| this.take_name(window, cx)));
            let field = div().flex_1().min_w_0().child(input);
            return h_flex().gap_2().child(field).child(save).into_any_element();
        }
        let is_own = self.chosen < self.own.len();
        let own = is_own.then(|| {
            let rename = Button::new("rename-template")
                .ghost()
                .small()
                .label("Rename")
                .on_click(cx.listener(|this, _, window, cx| this.start_name(window, cx)));
            let delete = Button::new("delete-template")
                .ghost()
                .small()
                .label("Delete")
                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)));
            [rename, delete]
        });
        let insert = Button::new("insert-template")
            .primary()
            .small()
            .label("Insert")
            .on_click(cx.listener(|this, _, _, cx| this.insert(cx)));
        h_flex()
            .gap_1()
            .children(own.into_iter().flatten())
            .child(div().flex_1())
            .child(insert)
            .into_any_element()
    }
}

impl Render for TemplateList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let id = SharedString::from(format!("preview-{}", self.chosen));
        let text = rich_text::RichText::new(id.clone(), self.preview.clone(), self.around.clone());
        let preview = div()
            .id(format!("{id}-scroll"))
            .flex_1()
            .min_h_0()
            .p_3()
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            // The keys stay with the list.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus.focus(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .child(text.still());
        let is_nameless = self.is_nameless
            && self
                .naming
                .as_ref()
                .is_some_and(|(input, _)| input.read(cx).value().trim().is_empty());
        let undo = self.deleted.last().filter(|_| !is_nameless).map(|(_, it)| {
            let undo = Button::new("undo-delete-template")
                .link()
                .xsmall()
                .label("Undo")
                .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx)));
            let said = SharedString::from(format!("Deleted {}", it.name));
            h_flex()
                .id("deleted-note")
                .role(Role::Status)
                .aria_label(said.clone())
                .size_full()
                .gap_2()
                .child(div().min_w_0().child(name("deleted-template", said)))
                .child(undo)
                .test_support()
                .into_any_element()
        });
        let said = match self.is_unread {
            true => "Jirst can't read your own templates",
            false if is_nameless => NO_NAME,
            false if self.own.is_empty() => "Make your own with + and Save as template",
            false => ONLY_YOU,
        };
        let is_wrong = self.is_unread || is_nameless;
        let note = undo.unwrap_or_else(|| draw_note(said, is_wrong, cx).into_any_element());
        // As high as with a button in it, so nothing moves.
        let note = h_flex().h_5().text_xs().child(note);
        let below = v_flex()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(roles.line)
            .child(self.buttons(window, cx))
            .child(note);
        let right = v_flex().flex_1().min_w_0().child(preview).child(below);
        h_flex()
            .items_stretch()
            .w(px(580.))
            .h(px(360.))
            .text_sm()
            .child(self.rows(window, cx))
            .child(right)
    }
}

fn draw_note(said: &'static str, is_wrong: bool, cx: &App) -> impl IntoElement + use<> {
    let roles = cx.roles();
    div()
        .id("only-you")
        .role(match is_wrong {
            true => Role::Status,
            false => Role::Note,
        })
        .aria_label(said)
        .text_xs()
        .text_color(match is_wrong {
            true => roles.danger,
            false => roles.text_muted,
        })
        .child(said)
        .test_support()
}

impl RichText {
    pub fn open_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = cx.new(|cx| TemplateList::new(self.about.pictures.clone(), cx));
        let chosen = cx.subscribe_in(&list, window, |this, _, Use(document), window, cx| {
            this.close_popup(window, cx);
            this.act(Act::Paste(nodes(document)), window, cx);
        });
        list.focus_handle(cx).focus(window, cx);
        self.popup = Some(Popup::Templates {
            list,
            at: self.editor.selection().head,
            _chosen: chosen,
        });
        cx.notify();
    }

    /// Whether there is something to save as a template, and somewhere to keep it.
    pub fn can_be_template(&self, cx: &App) -> bool {
        cx.has_global::<Kept>() && !self.editor.is_empty()
    }

    /// Asks for the name of a template with these blocks, with what is selected, or with the whole
    /// text.
    pub fn name_template(
        &mut self,
        blocks: Option<Copied>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut copied = blocks.unwrap_or_else(|| self.copied());
        let is_whole = copied.nodes.is_empty();
        if is_whole {
            copied = Copied {
                nodes: self.editor.nodes().to_vec(),
                ..Copied::default()
            };
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name of the template"));
        input.focus_handle(cx).focus(window, cx);
        let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_template(window, cx);
            }
        });
        self.popup = Some(Popup::NewTemplate {
            input,
            is_whole,
            is_nameless: false,
            document: copied.document(),
            at: self.editor.selection().head,
            _enter: enter,
        });
        cx.notify();
    }

    pub fn save_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popup::NewTemplate {
            input,
            document,
            is_nameless,
            ..
        }) = &mut self.popup
        else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        *is_nameless = name.is_empty();
        if *is_nameless {
            cx.notify();
            return;
        }
        let new = Template {
            name: name.clone(),
            document: document.clone(),
        };
        // With a problem the name stays, to try again.
        if change(|all| all.push(new), window, cx) {
            self.close_popup(window, cx);
            let said = format!("Saved the template \"{name}\". Type / and its name to use it.");
            window.push_notification(Notification::success(said), cx);
        }
    }

    pub(super) fn draw_new_template(
        &self,
        input: &Entity<InputState>,
        is_whole: bool,
        is_nameless: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = match is_whole {
            true => "Name for a template of the whole text",
            false => "Name for a template of the selection",
        };
        let is_nameless = is_nameless && input.read(cx).value().trim().is_empty();
        let focused = input.focus_handle(cx).is_focused(window);
        let field = Input::new(input).aria_label(label);
        let field = match is_nameless {
            true => wrong(field, focused, cx).into_any_element(),
            false => field.into_any_element(),
        };
        let said = match is_nameless {
            true => NO_NAME,
            false => ONLY_YOU,
        };
        let head = div().text_xs().text_color(cx.roles().text_muted);
        let save = Button::new("save-template")
            .primary()
            .icon(IconName::Check)
            .label("Save")
            .on_click(cx.listener(|this, _, window, cx| this.save_template(window, cx)));
        let row = h_flex().gap_2().child(div().flex_1().child(field));
        v_flex()
            .w(px(360.))
            .p_2()
            .gap_2()
            .child(head.child(label))
            .child(row.child(save))
            .child(draw_note(said, is_nameless, cx))
            .into_any_element()
    }
}
