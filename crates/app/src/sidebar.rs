//! What is in the sidebar, in which order, and what is folded or has a star there.

#[cfg(test)]
mod tests;

use gpui_kit::{
    BoxShadow, Context, Entity, FocusHandle, IntoElement, Render, Role, SharedString, Subscription,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogEntrance,
        h_flex, v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    model::RefKind,
    store::{Store, StoreError},
};

use crate::{
    shell::{Shell, Status},
    theme::{ActiveRoles, left_behind, lifted_shadow},
    wiki::side::Side,
};

/// The setting with the names of the parts in order, and whether each shows.
const PARTS: &str = "app.sidebar";
/// The same for the side of Confluence.
const WIKI_PARTS: &str = "app.sidebar.confluence";
/// The setting with the ids of the spaces that are folded.
pub const FOLDED: &str = "app.folded_spaces";

pub const STARRED: &str = "Starred";
pub const RECENT: &str = "Recent";
pub const SPACES: &str = "Spaces";

/// A screen or section of the sidebar, and whether it shows.
pub type Part = (String, bool);

/// The parts as someone arranged them. One that this version has and they never saw comes after
/// the part that it follows by default, and one that is gone is left out.
fn arrange(stored: Vec<Part>, all: &[&str]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for part in stored {
        let is_new = parts.iter().all(|it| it.0 != part.0);
        if is_new && all.contains(&&*part.0) {
            parts.push(part);
        }
    }
    for (at, name) in all.iter().enumerate() {
        if parts.iter().any(|it| it.0 == *name) {
            continue;
        }
        let before = at.checked_sub(1).map(|at| all[at]);
        let place = parts.iter().position(|it| Some(&*it.0) == before);
        parts.insert(place.map_or(0, |at| at + 1), (name.to_string(), true));
    }
    parts
}

/// The starred dashboards, with their names.
pub fn starred_dashboards(store: &Store) -> Result<Vec<(String, SharedString)>, StoreError> {
    let starred = store.starred_dashboards()?;
    let all = store.references(RefKind::Dashboard)?.into_iter();
    let all = all.filter(|it| starred.contains(&it.id));
    Ok(all.map(|it| (it.id, it.name.into())).collect())
}

impl Shell {
    /// By default the screens come first.
    fn default_parts(&self) -> Vec<&'static str> {
        let entries = self.screens.entries().iter().map(|it| it.name);
        match self.screens.side() {
            Side::Jira => entries.chain([STARRED, RECENT, SPACES]).collect(),
            Side::Confluence => entries.collect(),
        }
    }

    /// Each side has a sidebar of its own.
    fn parts_setting(&self) -> &'static str {
        match self.screens.side() {
            Side::Jira => PARTS,
            Side::Confluence => WIKI_PARTS,
        }
    }

    /// Every part of the sidebar, also the hidden ones.
    pub(crate) fn parts(&self) -> Vec<Part> {
        let store = self.copy.store.borrow();
        let stored = store
            .as_ref()
            .and_then(|it| it.setting(self.parts_setting()).ok()?);
        // It is a convenience, so a damaged one counts as never arranged.
        let stored = stored.and_then(|json| serde_json::from_str(&json).ok());
        arrange(stored.unwrap_or_default(), &self.default_parts())
    }

    fn set_parts(&mut self, parts: &[Part], cx: &mut Context<Self>) {
        self.set(
            self.parts_setting(),
            &serde_json::json!(parts).to_string(),
            cx,
        );
        self.rows = self.make_rows();
    }

    pub(crate) fn is_folded(&self, space: &str) -> bool {
        self.folded.iter().any(|it| it == space)
    }

    pub(crate) fn fold(&mut self, space: &str, is_folded: bool, cx: &mut Context<Self>) {
        if self.is_folded(space) == is_folded {
            return;
        }
        match is_folded {
            true => self.folded.push(space.into()),
            false => self.folded.retain(|it| it != space),
        }
        let folded = serde_json::json!(self.folded).to_string();
        self.set(FOLDED, &folded, cx);
        self.rows = self.make_rows();
    }

    /// Gives a space a star or takes it away. Jira says which ones have one, but has no public API
    /// to change that, so it is only on this computer.
    pub(crate) fn star_space(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.space(id).is_none() {
            return;
        }
        let on = !self.starred_spaces.iter().any(|it| it == id);
        self.save_star(|store| store.star_space(id, on), cx);
    }

    /// The same for a dashboard.
    pub(crate) fn star_dashboard(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        self.save_star(|store| store.star_dashboard(id, on), cx);
        // One of them can be what asked for this, and then it is busy.
        let (list, pages) = (
            self.screens.dashboard_list(),
            self.screens.dashboard_pages().collect::<Vec<_>>(),
        );
        cx.defer(move |cx| {
            if let Some(list) = list {
                list.update(cx, |list, cx| list.read(cx));
            }
            for page in pages {
                page.update(cx, |page, cx| page.read_star(cx));
            }
        });
    }

    fn save_star(
        &mut self,
        save: impl FnOnce(&mut Store) -> Result<(), StoreError>,
        cx: &mut Context<Self>,
    ) {
        let saved = self.copy.store.borrow_mut().as_mut().map(save);
        if let Some(Err(error)) = saved {
            self.status = Status::CopyFailed {
                reason: error.to_string(),
            };
        }
        self.read_stars();
        self.tell_for_you(cx);
        cx.notify();
    }

    /// Reads which spaces and dashboards have a star.
    pub(crate) fn read_stars(&mut self) {
        let copy = self.copy.clone();
        let store = copy.store.borrow();
        if let Some(store) = store.as_ref() {
            // Unreadable ones are only missing.
            self.starred_spaces = store.starred_spaces().unwrap_or_default();
            self.starred_dashboards = starred_dashboards(store).unwrap_or_default();
        }
        drop(store);
        self.rows = self.make_rows();
    }

    pub(crate) fn customize_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = cx.entity();
        let form = cx.new(|cx| Customize {
            shell: shell.downgrade(),
            _following: cx.observe(&shell, |_, _, cx| cx.notify()),
            moving: None,
            _keys: None,
            focus: cx.focus_handle(),
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Customize sidebar")
                .entrance(DialogEntrance::None)
                .w(px(400.))
                .child(form.clone())
        });
    }
}

/// The dialog. Every change counts at once.
struct Customize {
    shell: WeakEntity<Shell>,
    _following: Subscription,
    /// The part in the hand, by its name.
    moving: Option<String>,
    /// Escape puts back what is in the hand, and leaves the dialog open.
    _keys: Option<Subscription>,
    /// On the list, for when the button below it goes away.
    focus: FocusHandle,
}

/// A part in the hand.
#[derive(Clone)]
struct Held {
    name: String,
    title: SharedString,
    at: usize,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        div()
            .px_3()
            .py_1p5()
            .rounded(cx.theme().radius)
            .bg(roles.raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .text_color(roles.text)
            .child(self.title.clone())
    }
}

impl Customize {
    fn change(&self, act: impl FnOnce(&mut Vec<Part>), cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |shell, cx| {
            let mut parts = shell.parts();
            act(&mut parts);
            shell.set_parts(&parts, cx);
        });
    }

    fn put(&self, name: &str, to: usize, cx: &mut Context<Self>) {
        let put = |parts: &mut Vec<Part>| {
            if let Some(from) = parts.iter().position(|it| it.0 == name) {
                let part = parts.remove(from);
                parts.insert(to.min(parts.len()), part);
            }
        };
        self.change(put, cx);
    }

    fn pick_up(&mut self, name: &str, cx: &mut Context<Self>) {
        self.moving = Some(name.into());
        self._keys = Some(cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
            }
        }));
    }

    fn row(
        &self,
        at: usize,
        count: usize,
        (name, is_shown): Part,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let shell = self.shell.upgrade();
        let is_jira = shell.is_none_or(|it| it.read(cx).screens.side() == Side::Jira);
        // Starred spaces, filters and dashboards are in other parts.
        let title = SharedString::from(match &*name {
            STARRED if is_jira => "Starred boards".into(),
            _ => name.clone(),
        });
        let (this, to_hide) = (cx.weak_entity(), name.clone());
        let show = Checkbox::new(SharedString::from(format!("show-{name}")))
            .label(title.clone())
            .checked(is_shown)
            .on_click(cx.listener(move |this, is_on: &bool, _, cx| {
                let set = |parts: &mut Vec<Part>| {
                    let mut parts = parts.iter_mut();
                    if let Some(part) = parts.find(|it| it.0 == to_hide) {
                        part.1 = *is_on;
                    }
                };
                this.change(set, cx);
            }));
        // At an end they stay buttons, or the keyboard would lose its place there.
        let step = |word: &'static str, icon, to: Option<usize>, cx: &mut Context<Self>| {
            let colour = if to.is_some() {
                roles.text_muted
            } else {
                roles.line_input
            };
            let (name, title) = (name.clone(), title.clone());
            Button::new(SharedString::from(format!("{word}-{name}")))
                .ghost()
                .small()
                .icon(Icon::new(icon).text_color(colour))
                .tooltip(format!("Move {word}"))
                .accessibility_label(match to {
                    Some(_) => format!("Move {title} {word}"),
                    None => format!("Move {title} {word}, not possible from here"),
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(to) = to {
                        this.put(&name, to, cx);
                    }
                }))
        };
        let up = step("up", IconName::ArrowUp, at.checked_sub(1), cx);
        let below = Some(at + 1).filter(|at| *at < count);
        let down = step("down", IconName::ArrowDown, below, cx);
        let line = move |after: bool| BoxShadow {
            color: roles.accent_text,
            offset: point(px(0.), px(if after { -2. } else { 2. })),
            blur_radius: px(0.),
            spread_radius: px(0.),
            // Outside, the next row covers it.
            inset: true,
        };
        let is_in_hand = cx.has_active_drag() && self.moving.as_ref() == Some(&name);
        let held = Held {
            name: name.clone(),
            title: title.clone(),
            at,
        };
        h_flex()
            .id(SharedString::from(format!("part-{name}")))
            .role(Role::ListItem)
            .aria_label(match is_shown {
                true => title.to_string(),
                false => format!("{title}, hidden"),
            })
            .test_support()
            .h_9()
            .gap_2()
            .px_1()
            .rounded(cx.theme().radius)
            .hover(|row| row.bg(roles.hover))
            .when(is_in_hand, left_behind)
            .on_drag(held, move |held, _, _, cx| {
                let _ = this.update(cx, |this, cx| this.pick_up(&held.name, cx));
                cx.new(|_| held.clone())
            })
            .drag_over::<Held>(move |style, held, _, _| match held.at == at {
                true => style,
                false => style.shadow(vec![line(held.at < at)]),
            })
            .on_drop(cx.listener(move |this, held: &Held, _, cx| {
                this._keys = None;
                this.put(&held.name, at, cx);
            }))
            .child(
                Icon::new(IconName::GripVertical)
                    .xsmall()
                    .text_color(roles.text_muted),
            )
            .child(div().flex_1().min_w_0().child(show))
            .child(up)
            .child(down)
    }
}

impl Render for Customize {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell: Option<Entity<Shell>> = self.shell.upgrade();
        let (parts, default) = shell.map_or_else(Default::default, |shell| {
            let shell = shell.read(cx);
            (shell.parts(), arrange(Vec::new(), &shell.default_parts()))
        });
        let is_default = parts == default;
        let count = parts.len();
        let rows = parts.into_iter().enumerate();
        let rows: Vec<_> = rows.map(|(at, it)| self.row(at, count, it, cx)).collect();
        let reset = Button::new("reset-sidebar")
            .small()
            .label("Back to default")
            .on_click(cx.listener(move |this, _, window, cx| {
                // The button goes away, and the keyboard would go with it.
                this.focus.focus(window, cx);
                this.change(|parts| parts.clone_from(&default), cx);
            }));
        let hint = "Search still finds what is hidden here.";
        v_flex()
            .gap_3()
            .text_sm()
            .child(
                v_flex()
                    .id("parts")
                    .track_focus(&self.focus)
                    .role(Role::List)
                    .aria_label("Parts of the sidebar")
                    .test_support()
                    .children(rows),
            )
            .child(
                h_flex()
                    // The button comes and goes, and nothing moves.
                    .min_h_6()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.roles().text_muted)
                            .child(hint),
                    )
                    .when(!is_default, |line| line.child(reset)),
            )
    }
}
