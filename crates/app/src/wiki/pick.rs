//! A list to search and choose from, in a dialog: a status, a label, someone, an emoji.

use std::{collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, Hsla, IntoElement, Role, SharedString, Task,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, IndexPath, Sizable, WindowExt,
        dialog::{Dialog, DialogEntrance},
        h_flex,
        list::{List, ListDelegate, ListItem, ListState},
        live_region::LiveRegion,
        v_flex,
    },
    div,
    prelude::*,
    px,
};

use crate::{
    theme::{ActiveRoles, chosen_line},
    ui::{Titled, enter_bar, name, person},
};

/// How long after the last key Confluence is asked.
const REST: Duration = Duration::from_millis(250);

/// What stands in front of a choice.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    Icon(IconName),
    /// By the account id.
    Person(String),
    /// One that people chose, such as `#ffc400`.
    Colour(String),
    Emoji(SharedString),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// What tells it apart from the others.
    pub id: String,
    pub name: SharedString,
    /// Small and muted behind it.
    pub hint: Option<SharedString>,
    pub look: Look,
    /// It is what the content has now.
    pub is_on: bool,
}

/// The choices for a text, and a line below them.
#[derive(Default)]
pub struct Found {
    pub all: Vec<Choice>,
    pub note: Option<SharedString>,
}

type Known = Rc<dyn Fn(&str, &App) -> Found>;
type Ask = Arc<dyn Fn(&str) -> Result<Vec<Choice>, SharedString> + Send + Sync>;
type Choose = Rc<dyn Fn(Choice, &mut Window, &mut App)>;

/// What a list has.
#[derive(Clone)]
pub struct Source {
    pub hint: &'static str,
    /// What the list is for, such as "Labels".
    pub label: SharedString,
    /// At once, for every letter.
    pub known: Known,
    /// What only Confluence knows, on another thread. It comes below the others, so nothing moves
    /// under the pointer.
    pub ask: Option<Ask>,
    /// It stays open after a choice.
    pub stays: bool,
    pub choose: Choose,
}

pub struct Pick {
    source: Source,
    typed: String,
    found: Vec<Choice>,
    note: Option<SharedString>,
    /// Why Confluence didn't answer.
    trouble: Option<SharedString>,
    is_asking: bool,
    /// Ids of what is chosen already, next to what `known` says itself.
    chosen: HashSet<String>,
    selected: Option<IndexPath>,
    asking: Task<()>,
}

pub type PickList = Entity<ListState<Pick>>;

/// The list on its own, for a dialog with more in it.
pub fn list(source: Source, window: &mut Window, cx: &mut App) -> PickList {
    cx.new(|cx| {
        let mut pick = Pick {
            source,
            typed: String::new(),
            found: Vec::new(),
            note: None,
            trouble: None,
            is_asking: false,
            chosen: HashSet::new(),
            selected: None,
            asking: Task::ready(()),
        };
        pick.look(cx);
        let mut list = ListState::new(pick, window, cx).searchable(true);
        list.delegate_mut().ask(window, cx);
        list
    })
}

/// Puts a mark at what the dialog around it has already.
pub fn mark(list: &PickList, chosen: HashSet<String>, cx: &mut App) {
    list.update(cx, |list, cx| {
        list.delegate_mut().chosen = chosen;
        cx.notify();
    });
}

/// Looks again at what is known, because something changed. Every row keeps its place, so Enter and
/// a click stay on the same one, and what is new comes below.
pub fn refresh(list: &PickList, cx: &mut App) {
    list.update(cx, |list, cx| {
        let pick = list.delegate_mut();
        let old = std::mem::take(&mut pick.found);
        pick.look(cx);
        let mut new = std::mem::take(&mut pick.found);
        for it in old {
            let now = new.iter().position(|other| other.id == it.id);
            pick.found.push(match now {
                Some(at) => new.remove(at),
                // Such as a label that nothing has any more. It can be put back.
                None => Choice { is_on: false, ..it },
            });
        }
        pick.found.extend(new);
        cx.notify();
    });
}

impl Pick {
    fn has(&self, it: &Choice) -> bool {
        it.is_on || self.chosen.contains(&it.id)
    }

    fn look(&mut self, cx: &App) {
        let found = (self.source.known)(self.typed.trim(), cx);
        (self.found, self.note) = (found.all, found.note);
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(ask) = self.source.ask.clone() else {
            return;
        };
        let typed = self.typed.trim().to_string();
        self.is_asking = true;
        self.asking = cx.spawn_in(window, async move |list, cx| {
            cx.background_executor().timer(REST).await;
            let answer = cx.background_spawn(async move { ask(&typed) }).await;
            let _ = list.update_in(cx, |list, window, cx| {
                let pick = list.delegate_mut();
                let was_empty = pick.found.is_empty();
                pick.is_asking = false;
                match answer {
                    Ok(all) => {
                        pick.trouble = None;
                        for it in all {
                            if !pick.found.iter().any(|other| other.id == it.id) {
                                pick.found.push(it);
                            }
                        }
                    }
                    Err(why) => pick.trouble = Some(why),
                }
                if was_empty && !pick.found.is_empty() {
                    list.set_selected_index(Some(IndexPath::default()), window, cx);
                }
                cx.notify();
            });
        });
    }
}

/// A colour that people chose, as a square.
pub fn square(colour: &str, cx: &App) -> AnyElement {
    let colour: Hsla = chosen_line(colour, cx).unwrap_or(cx.roles().line_input);
    let square = div().size_3().flex_shrink_0().rounded(px(2.)).bg(colour);
    square.into_any_element()
}

pub fn look(it: &Choice, cx: &App) -> AnyElement {
    let inner = match &it.look {
        Look::Icon(icon) => Icon::new(*icon)
            .small()
            .text_color(cx.roles().text_muted)
            .into_any_element(),
        Look::Person(id) => person(Some(it.name.clone()), cx)
            .of(Some(id.clone()))
            .into_any_element(),
        Look::Colour(colour) => square(colour, cx),
        Look::Emoji(emoji) => div().child(emoji.clone()).into_any_element(),
    };
    let room = h_flex().w_6().flex_shrink_0().justify_center();
    room.child(inner).into_any_element()
}

impl ListDelegate for Pick {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.found.len()
    }

    fn perform_search(
        &mut self,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.typed = typed.to_string();
        self.look(cx);
        self.ask(window, cx);
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let it = self.found.get(at.row)?;
        let hint = it.hint.clone().map(|hint| {
            let hint = div().flex_1().min_w_0().child(name("hint", hint));
            hint.text_xs().text_color(cx.roles().text_muted)
        });
        let line = h_flex()
            .w_full()
            .relative()
            .min_h_6()
            .min_w_0()
            .gap_2()
            .text_sm()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .child(look(it, cx))
            .child(div().min_w_0().child(name("choice", it.name.clone())))
            .children(hint);
        let item = ListItem::new(at).h_8().px_2().rounded(cx.theme().radius);
        let item = item.confirmed(self.has(it)).check_icon(IconName::Check);
        Some(item.child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, _: &App) -> Option<SharedString> {
        let it = self.found.get(at.row)?;
        let mut label = it.name.to_string();
        if let Some(hint) = &it.hint {
            label += &format!(", {hint}");
        }
        if self.has(it) {
            label += ", chosen";
        }
        Some(label.into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let text = match self.is_asking {
            true => "Asking Confluence…",
            false => "Nothing found",
        };
        let line = div().py_3().px_2().text_sm();
        line.text_color(cx.roles().text_muted).child(text)
    }

    fn set_selected_index(
        &mut self,
        at: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = at;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let it = self.selected.and_then(|at| self.found.get(at.row));
        let Some(it) = it.cloned() else { return };
        let (choose, stays) = (self.source.choose.clone(), self.source.stays);
        window.defer(cx, move |window, cx| {
            if !stays {
                window.close_dialog(cx);
            }
            choose(it, window, cx);
        });
    }
}

/// A line that a screen reader hears when it changes.
pub fn says(id: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    let line = div().id(id).role(Role::Group).aria_label(text.clone());
    let line = line.test_support().min_w_0();
    line.child(LiveRegion::new((id, 0_usize), text))
}

/// The list as an element. It keeps its height, so nothing below it moves while someone types.
pub fn draw(list: &PickList, rows: f32, cx: &App) -> AnyElement {
    let pick = list.read(cx).delegate();
    let said = pick.trouble.clone().or_else(|| pick.note.clone());
    v_flex()
        .id("pick")
        .role(Role::Group)
        .aria_label(pick.source.label.clone())
        .test_support()
        .gap_1()
        .child(
            List::new(list)
                .search_placeholder(pick.source.hint)
                .h(px(48. + 32. * rows)),
        )
        // There is always room for it.
        .child(
            div()
                .min_h_5()
                .px_2()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(says("pick-note", said.unwrap_or_default())),
        )
        .into_any_element()
}

struct Alone(PickList);

impl Render for Alone {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        draw(&self.0, 8.5, cx)
    }
}

/// A dialog with only the list.
pub fn open(
    title: impl Into<SharedString>,
    source: Source,
    window: &mut Window,
    cx: &mut App,
) -> PickList {
    let title = title.into();
    let list = list(source, window, cx);
    let view = cx.new(|cx| {
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        Alone(list.clone())
    });
    dialog(title, 400., view, window, cx);
    let first = list.clone();
    window.defer(cx, move |window, cx| {
        first.focus_handle(cx).focus(window, cx);
    });
    list
}

/// A dialog with this in it. Its keyboard is for whoever opens it.
pub fn dialog(
    title: SharedString,
    width: f32,
    view: Entity<impl Render>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        look_of_dialog(dialog, &title, width, window, cx).child(view.clone())
    });
}

pub fn look_of_dialog(
    dialog: Dialog,
    title: &str,
    width: f32,
    window: &Window,
    cx: &App,
) -> Dialog {
    dialog
        .bg(cx.roles().menu)
        .titled(title, px(width), window, cx)
        .entrance(DialogEntrance::None)
        // Enter is for what is in it.
        .on_ok(|_, _, _| false)
}
