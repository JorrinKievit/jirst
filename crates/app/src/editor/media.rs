//! Pictures and files in the text of a page: what a click on one offers, and pulling at its side.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, CursorStyle, DispatchPhase, Entity, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Align, Width},
    editor::{Act, By, Node, OnMedia, Selection, Spot, Stands, WholeNode},
};

use super::{
    RichText, RichTextEvent, Wants,
    popup::{LinkTo, Popup},
    whole,
};
use crate::theme::ActiveRoles;

/// Narrower than this nobody can see or press it.
pub const NARROWEST: f32 = 24.;

/// Someone pulls at the side of a picture.
pub struct Resizing {
    key: u64,
    from: Pixels,
    /// How much wider the picture gets for each pixel to the right.
    factor: f32,
    was: f32,
    most: f32,
    pub now: f32,
}

impl RichText {
    /// The whole block that is selected, and nothing else.
    fn selected_whole(&self) -> Option<&WholeNode> {
        let Selection { anchor, head } = self.editor.selection();
        match self.leaf(head.text)? {
            Node::Whole(it) if anchor.text == head.text && anchor != head => Some(it),
            _ => None,
        }
    }

    /// Opens what can be done with the block that is selected as one.
    pub(super) fn open_whole(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.open_synced(window, cx) || self.open_macro(window, cx) {
            return true;
        }
        let Some(key) = self.selected_whole().map(|it| it.key) else {
            return false;
        };
        if !self.is_on_page() {
            return false;
        }
        let at = Spot { text: key, at: 0 };
        self.popup = if self.editor.media_at(at).is_some() {
            Some(Popup::Media { at })
        } else if let Some((url, _)) = self.editor.card_at(key) {
            let link = LinkTo {
                on: whole(key, 0..1),
                card: Some(at),
            };
            Some(Popup::Link { url, link })
        } else {
            return false;
        };
        window.refresh();
        cx.notify();
        true
    }

    pub(super) fn draw_media_popup(&self, at: Spot, cx: &mut Context<Self>) -> AnyElement {
        let Some(media) = self.editor.media_at(at) else {
            return div().into_any_element();
        };
        let button =
            |id: &'static str, name: &'static str| Button::new(id).ghost().small().label(name);
        let is_ours = media.media.media_id.is_some();
        let row = h_flex().gap_1().p_1();
        let row = match media.stands {
            // Which of them would it be about?
            Stands::Tile(count) if count > 1 => row.child(
                button("media-apart", "Separate")
                    .tooltip("Give each file a place of its own")
                    .track_focus(&self.open_focus)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_popup(window, cx);
                        let _ =
                            this.change_page(window, cx, |it| it.change_media(at, OnMedia::Apart));
                    })),
            ),
            _ => row
                .child(
                    button("media-options", "Options")
                        .icon(IconName::SlidersHorizontal)
                        .track_focus(&self.open_focus)
                        .on_click(wants(Wants::Media(at), cx)),
                )
                .when(is_ours, |row| {
                    row.child(
                        button("media-open", "Open").on_click(wants(Wants::ShowMedia(at), cx)),
                    )
                })
                .child(button("media-replace", "Replace").on_click(wants(Wants::Replace(at), cx))),
        };
        let remove =
            button("media-remove", "Remove").on_click(cx.listener(move |this, _, window, cx| {
                this.close_popup(window, cx);
                let end = this.editor.step(at, By::Letter, true);
                this.editor.select(Selection {
                    anchor: at,
                    head: end,
                });
                this.act(Act::Back(By::Letter), window, cx);
            }));
        row.child(remove).into_any_element()
    }

    /// The block as wide as someone pulls it now.
    pub(super) fn resized(&self, node: &WholeNode) -> WholeNode {
        let mut node = node.clone();
        if let Some(it) = self.resizing.as_ref().filter(|it| it.key == node.key) {
            node.raw["attrs"]["width"] = it.now.into();
            node.raw["attrs"]["widthType"] = "pixel".into();
        }
        node
    }

    /// Both sides of a picture, to pull at. They lie over it, where the picture itself is.
    pub(super) fn sides(&self, node: &WholeNode, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.is_on_page() || node.name != "mediaSingle" {
            return None;
        }
        let key = node.key;
        let media = self.editor.media_at(Spot { text: key, at: 0 })?.media;
        // Of one on another site there is only its address.
        media.media_id.as_ref()?;
        let height = media.height.filter(|it| *it >= 1.)?;
        let own = media.width.filter(|it| *it >= 1.)?;
        let resizing = self.resizing.as_ref().filter(|it| it.key == key);
        let wide = resizing.map_or(media.look.size.unwrap_or(own), |it| it.now);
        let most = self.whole_width.filter(|it| it.0 == key);
        let most = most.map_or(wide, |it| f32::from(it.1));
        let shown = wide.min(most);
        let align = media.look.align;
        let roles = cx.roles();
        let line = SharedString::from(format!("{} pixels wide", shown.round()));
        let side = |is_left: bool, cx: &mut Context<Self>| {
            let factor = match (align, is_left) {
                (Align::Center, false) => 2.,
                (Align::Center, true) => -2.,
                (_, true) => -1.,
                (_, false) => 1.,
            };
            // The mouse stays on the side that moves.
            let is_fixed = match align {
                Align::Start | Align::WrapStart => is_left,
                Align::End | Align::WrapEnd => !is_left,
                Align::Center => false,
            };
            let bar = div()
                .w(px(4.))
                .h(px(32.))
                .max_h_full()
                .rounded_full()
                .bg(roles.accent_text)
                .border_1()
                .border_color(roles.raised);
            let id = if is_left {
                "resize-left"
            } else {
                "resize-right"
            };
            (!is_fixed).then(|| {
                h_flex()
                    .id(id)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(12.))
                    .justify_center()
                    .when(is_left, |it| it.left(px(-6.)))
                    .when(!is_left, |it| it.right(px(-6.)))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .occlude()
                    .child(bar)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            this.popup = None;
                            this.resizing = Some(Resizing {
                                key,
                                from: event.position.x,
                                factor,
                                was: shown,
                                most: most.max(NARROWEST),
                                now: shown,
                            });
                            cx.notify();
                        }),
                    )
                    .test_support()
            })
        };
        let (left, right) = (side(true, cx), side(false, cx));
        let label = resizing.is_some().then(|| {
            div()
                .id("resize-width")
                .role(Role::Status)
                .aria_label(line.clone())
                .absolute()
                .top_1()
                .left_1()
                .px_2()
                .py_0p5()
                .rounded(cx.theme().radius)
                .bg(roles.menu)
                .text_xs()
                .text_color(roles.text)
                .child(line)
                .test_support()
        });
        let picture = div()
            .relative()
            .w(px(shown))
            // A caption below it has no sides to pull at.
            .h(px(shown * height / own))
            .children(left)
            .children(right)
            .children(label);
        let row = h_flex()
            .absolute()
            .inset_0()
            .items_start()
            .map(|row| match align {
                Align::Center => row.justify_center(),
                Align::End | Align::WrapEnd => row.justify_end(),
                Align::Start | Align::WrapStart => row,
            });
        Some(row.child(picture).into_any_element())
    }

    fn pull(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The button went up outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.let_go(window, cx);
        }
        let Some(it) = &mut self.resizing else { return };
        let wide = it.was + f32::from(event.position.x - it.from) * it.factor;
        // In whole pixels, because Confluence cuts the rest off.
        it.now = wide.clamp(NARROWEST.min(it.most), it.most).round();
        cx.notify();
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.resizing.take() else {
            return;
        };
        cx.notify();
        if it.now != it.was.round() {
            let _ = self.change_page(window, cx, |editor| {
                editor.set_width(it.key, Width::Text, Some(it.now))
            });
            self.reveal = false;
        }
    }
}

fn wants(
    wants: Wants,
    cx: &Context<RichText>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let this = cx.weak_entity();
    move |_, window, cx| {
        let _ = this.update(cx, |this, cx| {
            this.close_popup(window, cx);
            cx.emit(RichTextEvent::Wants(wants.clone()));
        });
    }
}

/// Follows the mouse while someone pulls, also outside of the picture.
pub(super) fn listen(this: &Entity<RichText>, window: &mut Window, cx: &App) {
    if this.read(cx).resizing.is_none() {
        return;
    }
    let view = this.downgrade();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let _ = view.update(cx, |this, cx| this.pull(event, window, cx));
        }
    });
    let view = this.downgrade();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let _ = view.update(cx, |this, cx| this.let_go(window, cx));
        }
    });
}
