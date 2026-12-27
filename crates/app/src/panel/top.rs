//! The line at the top, with the key and what you can do with the panel itself.

use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::edits::is_new;

use super::{Content, Panel, PanelEvent, below, parent, people};
use crate::{
    board::card::{shown_key, work_type_of},
    edit::move_item::may_move,
    shell::Shell,
    theme::ActiveRoles,
    ui::WorkType,
    wiki::side_panel,
};

pub(super) fn render(panel: &Panel, cx: &mut Context<Panel>) -> impl IntoElement + use<> {
    let muted = cx.roles().text_muted;
    let back = (!panel.before.is_empty()).then(|| {
        Button::new("back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .tooltip("Back")
            .accessibility_label("Back")
            .on_click(cx.listener(|this, _, _, cx| this.back(cx)))
    });
    let content = panel.content();
    let kind = content.map(|it| {
        let id = it.item.fields["issuetype"]["id"].as_str();
        let names = panel.board_area.read(cx).names();
        let kind = id.zip(names);
        kind.map_or(WorkType::Other, |(id, names)| work_type_of(id, names))
    });
    let kind = kind.map(|kind| {
        let name = content.and_then(|it| it.item.fields["issuetype"]["name"].as_str());
        let name = name.unwrap_or(kind.name()).to_string();
        let can_change = content.is_some_and(|it| {
            it.closed.is_none() && (it.may.edit || may_move(&it.may)) && !is_new(it.item.id)
        });
        if !can_change {
            let icon = div().id("type").role(Role::Image).aria_label(name);
            return icon.child(kind.icon(cx)).into_any_element();
        }
        let place = panel.type_at.clone();
        let button = Button::new("type")
            .ghost()
            .xsmall()
            .tooltip("Change work type")
            .accessibility_label(format!("Work type: {name}"))
            .child(kind.icon(cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.menu_here(&this.type_at.clone(), Shell::choose_type, window, cx);
            }));
        div()
            .flex_shrink_0()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(button)
            .into_any_element()
    });
    let key = panel.open.as_ref().map(|open| shown_key(&open.key));
    let key = div()
        .id("key")
        .flex_shrink_0()
        .font_weight(FontWeight::SEMIBOLD)
        .children(key)
        .test_support();
    let (icon, label) = match panel.is_full {
        true => (IconName::Minimize2, "Show next to the board"),
        false => (IconName::Maximize2, "Full width"),
    };
    let is_there = !panel.item().is_some_and(is_new);
    let tools = content.is_some().then(|| {
        h_flex()
            .flex_shrink_0()
            .children(content.and_then(|content| people::eye(panel, content, cx)))
            .children(content.and_then(|content| lock(panel, content, cx)))
            .children(content.and_then(|content| mute_sign(panel, content, cx)))
            .children(
                content
                    .filter(|it| is_there && !panel.is_narrow && it.closed.is_none())
                    .map(|_| {
                        Button::new("share-item")
                            .ghost()
                            .small()
                            .icon(IconName::Share2)
                            .tooltip("Share")
                            .accessibility_label("Share")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.menu_here(&this.menu_at.clone(), Shell::share, window, cx);
                            }))
                    }),
            )
            .children((is_there && !panel.is_narrow).then(|| {
                Button::new("open-item-in-browser")
                    .ghost()
                    .small()
                    .icon(IconName::ExternalLink)
                    .tooltip("Open in browser")
                    .accessibility_label("Open in browser")
                    .on_click(cx.listener(|this, _, _, cx| cx.open_url(&this.url())))
            }))
            .child({
                let (at, place) = (panel.menu_at.clone(), panel.menu_at.clone());
                let button = Button::new("item-menu")
                    .ghost()
                    .small()
                    .icon(IconName::Ellipsis)
                    .tooltip("More actions")
                    .accessibility_label("More actions")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (shell, item) = (this.shell.clone(), this.item());
                        let at = below(&at);
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                if let Some(item) = item {
                                    let menu = Shell::open_card_menu;
                                    shell.choose_at(at, menu, item, window, cx);
                                }
                            });
                        });
                    }));
                div()
                    .on_prepaint(move |bounds, _, _| place.set(bounds))
                    .child(button)
            })
    });
    let full = panel.has_room.then(|| {
        Button::new("full-width")
            .ghost()
            .small()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_full(cx)))
    });
    let waiting = panel.shell.upgrade();
    let waiting = waiting.map_or(0, |it| it.read(cx).side_counts().0);
    let next = (waiting > 0).then(|| {
        side_panel::next(waiting, "Close this one and show the next")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close)))
    });
    let line = h_flex()
        .h(px(48.))
        // A button has room around its icon, and the icon is what lines up.
        .when(back.is_some(), |line| line.ml(px(-8.)))
        .mr(px(-8.))
        .gap_2()
        .text_xs()
        .text_color(muted)
        .children(back)
        .children(parent::render(panel, cx))
        .children(kind)
        .child(key)
        .child(div().flex_1())
        .child(
            h_flex()
                .flex_shrink_0()
                .children(tools)
                .children(full)
                .children(next)
                .child(
                    Button::new("close-panel")
                        .ghost()
                        .small()
                        .icon(IconName::X)
                        .tooltip("Close")
                        .accessibility_label("Close")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close))),
                ),
        );
    div()
        .flex_shrink_0()
        .px(panel.margin())
        .child(panel.centred(line))
}

/// Says that this work item is quiet, and ends that.
fn mute_sign(panel: &Panel, content: &Content, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let item = content.item.id;
    let muted = panel.copy.store.borrow().as_ref()?.muted().ok()?;
    if !muted.contains(&item) {
        return None;
    }
    let label = "Muted, except for mentions. Unmute";
    let button = Button::new("unmute")
        .ghost()
        .small()
        .icon(IconName::BellOff)
        .tooltip(label)
        .accessibility_label(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            let shell = this.shell.clone();
            // It draws this panel, which is busy now.
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.mute(item, false, cx));
            });
        }));
    Some(button.into_any_element())
}

/// Who can see the work item. Only there when someone can change that.
fn lock(panel: &Panel, content: &Content, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let field = content.lock()?;
    let button = panel.open.as_ref()?.fields.buttons.get(&field.id)?;
    let roles = cx.roles();
    let words = field.words();
    let (icon, colour, label) = match (&field.value, field.id == "security") {
        // The name of a level, which isn't who is in it.
        (Some(_), true) => (IconName::Lock, roles.text, words),
        (Some(_), false) => {
            let label = format!("Only {words} can see this");
            (IconName::Lock, roles.text, label.into())
        }
        (None, _) => {
            let label = "Everyone in the space can see this";
            (IconName::LockOpen, roles.text_muted, label.into())
        }
    };
    let label = SharedString::from(format!("{}: {label}", field.name));
    let id = field.id.clone();
    let lock = Button::new("lock")
        .ghost()
        .small()
        .icon(Icon::new(icon).text_color(colour))
        .track_focus(button)
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.edit(&id, window, cx);
        }));
    Some(lock.into_any_element())
}

/// The editor of who can see it, below the lock. It lies over the rest, so nothing moves.
pub(super) fn lock_editor(panel: &Panel) -> Option<AnyElement> {
    let field = panel.content()?.lock()?;
    let open = panel.open.as_ref()?.fields.in_place.as_ref()?;
    let editor = (open.field == field.id).then(|| open.editor.clone())?;
    let editor = div().absolute().right_0().w(px(280.)).child(editor);
    let place = div().absolute().top(px(44.)).left_0().right_0();
    let place = place.px(panel.margin());
    let inside = div().relative().child(editor);
    Some(place.child(panel.centred(inside)).into_any_element())
}
