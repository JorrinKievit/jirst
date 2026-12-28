//! Changing the content tree where it is: dragging a row to another place or doing that with a key,
//! selecting several rows, and another title in the row itself.

use std::{collections::BTreeSet, time::Duration};

use gpui_kit::{
    AnyElement, Context, Entity, Focusable, IntoElement, MouseButton, Pixels, Point, Render,
    SharedString, Subscription, Task, Window, actions, anchored,
    assets::IconName,
    base::{POPUP_PRIORITY, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable,
        input::{Escape, Input, InputEvent, InputState},
        menu::{PopupMenu, PopupMenuItem},
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    wiki::{
        Life,
        edits::{Agreed, Doing, LongTask, Target as Goal},
    },
};

use super::{
    actions::Target,
    keys::Keys,
    side::Side,
    tree::{Key, Order, Row, Shows, Spot, Step, title},
    tree_menu::{self, To},
    tree_view::{ROW, TreeView, indent, place},
};
use crate::{
    board::EdgeScroll,
    filter_bar::carried,
    shell::Shell,
    shortcuts::{Group, Place, Shortcut},
    theme::ActiveRoles,
    ui::problem,
};

/// How long something is held over a closed row before that opens.
const OPENS_AFTER: Duration = Duration::from_millis(500);

actions!(
    content_tree,
    [
        RenameRow,
        DeleteRow,
        MoveRowUp,
        MoveRowDown,
        MoveRowIn,
        MoveRowOut
    ]
);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "The content tree",
        shortcuts: &[
            key("Rename", &["f2"], || Box::new(RenameRow)),
            key("Delete", &["delete"], || Box::new(DeleteRow)),
            key("Move up", &["alt-up"], || Box::new(MoveRowUp)),
            key("Move down", &["alt-down"], || Box::new(MoveRowDown)),
            key("Move into the one above it", &["alt-right"], || {
                Box::new(MoveRowIn)
            }),
            key("Move out of what it is in", &["alt-left"], || {
                Box::new(MoveRowOut)
            }),
        ],
    },
    // The tree does them.
    act: |root, _| root,
};

const fn key(
    name: &'static str,
    keys: &'static [&'static str],
    action: fn() -> Box<dyn gpui_kit::Action>,
) -> Shortcut {
    Shortcut {
        name,
        side: Some(Side::Confluence),
        place: Place::ContentTree,
        keys,
        action,
    }
}

/// What the pointer carries.
#[derive(Clone)]
pub(super) struct Held(pub Key);

struct Carried {
    name: SharedString,
    /// Where someone took the row.
    at: Point<Pixels>,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Right below the pointer, so it doesn't cover the line.
        div()
            .pl(self.at.x + px(12.))
            .pt(self.at.y + px(12.))
            .child(carried(self.name.clone(), cx))
    }
}

pub(super) struct Drag {
    /// In the order of the tree, without what is in another one of them.
    ids: Vec<u64>,
    /// Under the pointer, whether it can go there or not.
    under: Option<Spot>,
    /// What the tree shows, and where it goes.
    pub over: Option<Spot>,
    /// The closed row under the pointer, which opens soon.
    opens: Option<(Key, Task<()>)>,
    edges: EdgeScroll,
    _keys: Subscription,
}

pub(super) struct Renaming {
    pub id: u64,
    was: String,
    input: Entity<InputState>,
    problem: Option<SharedString>,
    _typing: Subscription,
}

impl TreeView {
    // Several at once.

    /// What an action of this row is about: all that is selected when it is one of those.
    pub(super) fn about(&self, id: u64) -> Vec<u64> {
        match self.marked.contains(&id) {
            true => {
                let rows = self.rows.iter().filter_map(|it| content_in(it.key));
                rows.filter(|it| self.marked.contains(it)).collect()
            }
            false => vec![id],
        }
    }

    /// Selects everything from where someone started to this row.
    pub(super) fn mark_to(&mut self, key: Key, cx: &mut Context<Self>) {
        let from = self.anchor.or(self.cursor).unwrap_or(key);
        let (Some(from_at), Some(to_at)) = (place(&self.rows, from), place(&self.rows, key)) else {
            return;
        };
        self.anchor = Some(from);
        let range = from_at.min(to_at)..=from_at.max(to_at);
        let rows = self.rows[range].iter().filter_map(|it| content_in(it.key));
        self.marked = rows.collect();
        self.go_to(to_at, cx);
    }

    /// Adds this row to what is selected, or takes it out.
    pub(super) fn mark(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(id) = content_in(key) else { return };
        if !self.marked.remove(&id) {
            self.marked.insert(id);
        }
        self.anchor = Some(key);
        if let Some(at) = place(&self.rows, key) {
            self.go_to(at, cx);
        }
    }

    pub(super) fn unmark(&mut self, cx: &mut Context<Self>) {
        self.anchor = None;
        if !std::mem::take(&mut self.marked).is_empty() {
            cx.notify();
        }
    }

    /// Nothing is selected that nobody sees.
    pub(super) fn keep_marks_in_view(&mut self) {
        let there: BTreeSet<u64> = self
            .rows
            .iter()
            .filter_map(|it| content_in(it.key))
            .collect();
        self.marked.retain(|it| there.contains(it));
        self.anchor = self.anchor.filter(|it| place(&self.rows, *it).is_some());
    }

    /// The menu of several rows.
    pub(super) fn menu_of(&self, ids: Vec<u64>, menu: PopupMenu) -> PopupMenu {
        type Run = fn(&mut Shell, Vec<u64>, &mut Window, &mut Context<Shell>);
        let count = ids.len();
        let tops = self.tree.tops(&ids);
        type WhyNot = fn(&Target) -> Option<&'static str>;
        let all: [(String, IconName, WhyNot, Vec<u64>, Run); 4] = [
            (
                format!("Move {count} items…"),
                IconName::ArrowRight,
                tree_menu::no_move,
                tops,
                |shell, ids, window, cx| shell.open_move(ids, window, cx),
            ),
            (
                format!("Export {count} items…"),
                IconName::Download,
                |_| None,
                ids.clone(),
                |shell, ids, window, cx| shell.open_export(ids, window, cx),
            ),
            (
                format!("Archive {count} items…"),
                IconName::Archive,
                tree_menu::no_archive_of,
                ids.clone(),
                |shell, ids, window, cx| shell.ask_archive(ids, window, cx),
            ),
            (
                format!("Delete {count} items…"),
                IconName::Trash,
                tree_menu::no_trash_of,
                ids,
                |shell, ids, window, cx| shell.ask_trash(ids, window, cx),
            ),
        ];
        all.into_iter()
            .fold(menu, |menu, (name, icon, why_not, ids, run)| {
                if let Some(why) = self.why_not(&ids, why_not) {
                    let label = format!("{name}. {why}");
                    let item = PopupMenuItem::element(move |_, cx| {
                        let why = div().text_xs().child(why.clone());
                        let lines = v_flex().text_color(cx.roles().text_muted);
                        lines.child(name.clone()).child(why)
                    });
                    let item = item.icon(Icon::new(icon)).disabled(true);
                    return menu.item(item.accessibility_label(label));
                }
                let shell = self.shell.clone();
                let item = PopupMenuItem::new(name).icon(Icon::new(icon));
                menu.item(item.on_click(move |_, window, cx| {
                    let ids = ids.clone();
                    let act =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            run(shell, ids, window, cx);
                        };
                    super::links::with_shell(&shell, act, window, cx);
                }))
            })
    }

    /// The first reason why one of these can't do that, with its name when there are more.
    fn why_not(
        &self,
        ids: &[u64],
        why_not: fn(&Target) -> Option<&'static str>,
    ) -> Option<SharedString> {
        ids.iter().find_map(|id| {
            let target = self.copy.read(|store| Target::read(store, *id));
            let why = match target.ok().flatten().flatten() {
                Some(target) => why_not(&target)?,
                None => "This isn't in Jirst any more",
            };
            Some(match (ids.len(), self.tree.node(*id)) {
                (2.., Some(node)) => format!("{}: {why}", title(node)).into(),
                _ => why.into(),
            })
        })
    }

    // Dragging.

    /// Someone takes this row, and gets what to show at the pointer. Without a drag it says why.
    pub(super) fn pick_up(&mut self, key: Key, cx: &mut Context<Self>) -> SharedString {
        self.leave();
        self.drag = None;
        cx.notify();
        let Some(id) = content_in(key) else {
            return SharedString::default();
        };
        if self.look.order != Order::Tree {
            return "Choose the order Tree to move this".into();
        }
        if self.filter.is_some() {
            return "Clear the search to move this".into();
        }
        let ids = self.tree.tops(&self.about(id));
        if let Some(why) = self.why_not(&ids, tree_menu::no_move) {
            return why;
        }
        let name = match &ids[..] {
            [id] => self.tree.node(*id).map_or("", title).to_string().into(),
            all => format!("{} items", all.len()).into(),
        };
        self.drag = Some(Drag {
            ids,
            under: None,
            over: None,
            opens: None,
            edges: EdgeScroll::default(),
            _keys: cx.intercept_keystrokes(|event, window, cx| {
                if event.keystroke.key == "escape" && cx.has_active_drag() {
                    cx.stop_propagation();
                    cx.stop_active_drag(window);
                }
            }),
        });
        name
    }

    pub(super) fn is_held(&self, key: Key) -> bool {
        let held = self.drag.as_ref().zip(content_in(key));
        held.is_some_and(|(drag, id)| drag.ids.contains(&id))
    }

    /// Looks what is under the pointer. With each frame, because the rows can move below it.
    pub(super) fn aim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            self.drag = None;
        }
        let Some(drag) = &self.drag else { return };
        drag.edges
            .follow(self.scroll.as_ref(), window, cx.entity_id());
        let (at, list) = (window.mouse_position(), self.scroll.bounds());
        let mut under = None;
        if list.contains(&at) && !self.rows.is_empty() {
            let y = (at.y - list.top() - self.scroll.offset().y) / ROW;
            let last = self.rows.len() - 1;
            let row = (y.max(0.) as usize).min(last);
            // Below the last row counts as its lower edge.
            let height = (y - row as f32).min(1.);
            let level = ((at.x - list.left() - TO_TITLE) / super::tree_view::STEP).max(0.);
            under = self
                .tree
                .spot(&self.rows[row], height, level as usize, &drag.ids);
        }
        if drag.under != under {
            let over = under.filter(|it| self.takes(it.parent, &drag.ids));
            if let Some(drag) = &mut self.drag {
                (drag.under, drag.over) = (under, over);
            }
        }
        self.open_soon(cx);
    }

    /// Whether these can go into that.
    fn takes(&self, parent: Option<u64>, ids: &[u64]) -> bool {
        let Some(parent) = parent else { return true };
        let content = self.copy.read(|store| store.content(parent));
        let Some(content) = content.ok().flatten().flatten() else {
            return false;
        };
        // What Confluence has can't wait below a page that nobody published.
        let is_draft = is_new(content.id) && content.status == Life::Draft;
        content.may_make_below() && (!is_draft || ids.iter().all(|it| is_new(*it)))
    }

    fn open_soon(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else { return };
        let key = match drag.under {
            Some(Spot {
                shows: Shows::Into(key),
                ..
            }) => Some(key),
            _ => None,
        };
        let is_closed = |it: &Row| Some(it.key) == key && it.is_open == Some(false);
        let key = key.filter(|_| self.rows.iter().any(is_closed));
        if drag.opens.as_ref().map(|it| it.0) == key {
            return;
        }
        drag.opens = key.map(|key| {
            let soon = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(OPENS_AFTER).await;
                let _ = this.update(cx, |this, cx| {
                    if this.drag.is_some() {
                        this.set_open(key, true, cx);
                    }
                });
            });
            (key, soon)
        });
    }

    /// It goes where the line was, and not to what came below the pointer since.
    pub(super) fn drop_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        cx.notify();
        let (Some(over), Some(space)) = (drag.over, self.space()) else {
            return;
        };
        self.focus_handle(cx).focus(window, cx);
        self.cursor = drag.ids.first().map(|it| Key::Content(*it));
        let to = To::At(Goal {
            space,
            parent: over.parent,
            before: over.before,
        });
        self.in_shell(window, cx, move |shell, _, cx| {
            shell.move_content(drag.ids, to, Agreed::NotAsked, cx);
        });
    }

    pub(super) fn carry(
        at: Point<Pixels>,
        name: SharedString,
        cx: &mut gpui_kit::App,
    ) -> Entity<impl Render + use<>> {
        cx.new(|_| Carried { name, at })
    }

    /// The line above or below this row.
    pub(super) fn drop_line(&self, key: Key, cx: &Context<Self>) -> Option<AnyElement> {
        let row = self.rows.get(place(&self.rows, key)?)?;
        let (level, is_below) = match self.drag.as_ref()?.over?.shows {
            Shows::Above(it) if it == key => (row.level, false),
            Shows::Below(it, level) if it == key => (level, true),
            _ => return None,
        };
        let line = div()
            .id("drop-line")
            .test_support()
            .absolute()
            .left(px(8.) + indent(level, self.scroll.bounds().size.width))
            .right(px(8.))
            .h(px(2.))
            .rounded_full()
            .bg(cx.roles().accent_text);
        let line = match is_below {
            true => line.bottom(px(0.)),
            false => line.top(px(0.)),
        };
        Some(line.into_any_element())
    }

    pub(super) fn drops_into(&self, key: Key) -> bool {
        let over = self.drag.as_ref().and_then(|it| it.over);
        over.is_some_and(|it| it.shows == Shows::Into(key))
    }

    // The keyboard.

    fn at_keyboard(&self) -> Option<u64> {
        self.content_of(self.rows.get(self.at_cursor())?.key)
    }

    pub(super) fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.at_keyboard() else { return };
        self.leave();
        let why = match () {
            () if self.look.order != Order::Tree => {
                Some("Choose the order Tree to move this".into())
            }
            () if self.filter.is_some() => Some("Clear the search to move this".into()),
            () => None,
        };
        let ids = self.tree.tops(&self.about(id));
        let why = why.or_else(|| self.why_not(&ids, tree_menu::no_move));
        let into = self.tree.step(&ids, step).ok().map(|it| it.0);
        let why = why.or_else(|| {
            let is_full = step == Step::In && into.is_some_and(|it| !self.takes(it, &ids));
            is_full.then(|| "Confluence doesn't let you put something in the one above it".into())
        });
        self.in_shell(window, cx, move |shell, _, cx| match why {
            Some(why) => shell.say(why.to_string(), cx),
            None => shell.move_content(ids, To::Step(step), Agreed::NotAsked, cx),
        });
    }

    pub(super) fn delete_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Holding the key would delete row after row.
        if std::mem::replace(&mut self.holds_delete, true) {
            return;
        }
        let Some(id) = self.at_keyboard() else { return };
        self.leave();
        let ids = self.about(id);
        // A page that is only here has nothing that forbids it.
        let why = self.why_not(
            &ids,
            match ids.len() {
                1 => tree_menu::no_trash,
                _ => tree_menu::no_trash_of,
            },
        );
        self.in_shell(window, cx, move |shell, window, cx| match why {
            Some(why) => shell.say(why.to_string(), cx),
            None => shell.ask_trash(ids, window, cx),
        });
    }

    pub(super) fn rename_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.at_keyboard() else { return };
        self.leave();
        let why = self.why_not(&[id], tree_menu::no_rename);
        self.in_shell(window, cx, move |shell, window, cx| match why {
            Some(why) => shell.say(why.to_string(), cx),
            None => shell.start_rename(id, window, cx),
        });
    }

    /// These went to another place, so the row with the keyboard goes along, also into something
    /// that is closed.
    pub(super) fn moved(&mut self, id: u64, cx: &mut Context<Self>) {
        // What is on its way can still have the old place.
        self.forget_reading();
        self.cursor = Some(Key::Content(id));
        self.shows_soon = Some(id);
        self.read_again(cx);
    }

    // Another title.

    /// Puts a field in the row of this page.
    pub(super) fn start_rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_searching(window, cx);
        self.leave();
        self.reveal(id, cx);
        let Some(was) = self.tree.node(id).map(|it| it.title.clone()) else {
            let text = "This isn't in the tree, so open it to change its title";
            return self.in_shell(window, cx, move |shell, _, cx| shell.say(text.into(), cx));
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(was.clone()));
        let hear = |this: &mut Self,
                    _: &Entity<InputState>,
                    event: &InputEvent,
                    window: &mut Window,
                    cx: &mut Context<Self>| match event {
            InputEvent::PressEnter { .. } => this.save_name(true, window, cx),
            // It stays when someone only looks at another window.
            InputEvent::Blur if window.is_window_active() => this.save_name(false, window, cx),
            InputEvent::Change => {
                if let Some(it) = &mut this.renaming
                    && it.problem.take().is_some()
                {
                    cx.notify();
                }
            }
            _ => {}
        };
        let typing = cx.subscribe_in(&input, window, hear);
        self.renaming = Some(Renaming {
            id,
            was,
            input: input.clone(),
            problem: None,
            _typing: typing,
        });
        cx.notify();
        // After its first frame.
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        });
    }

    /// With Enter a title that can't be stays there to change. Someone who goes elsewhere hears why.
    fn save_name(&mut self, by_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = &self.renaming else { return };
        let (id, name) = (it.id, it.input.read(cx).value().trim().to_string());
        if name == it.was.trim() {
            return self.stop_rename(by_key, window, cx);
        }
        let shell = self.shell.clone();
        let this = cx.weak_entity();
        // The main window can be busy with this now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                let at = shell
                    .target(id)
                    .map(|it| (it.content.kind, it.content.space));
                let why = at.and_then(|at| shell.no_title(at, &name, id));
                let stays = why.is_some() && by_key;
                let shown = why.clone();
                let _ = this.update(cx, |this, cx| match stays {
                    true => {
                        if let Some(it) = &mut this.renaming {
                            it.problem = shown.map(Into::into);
                        }
                        cx.notify();
                    }
                    false => this.stop_rename(by_key, window, cx),
                });
                match why {
                    None => shell.rename_content(id, name, cx),
                    Some(why) if !stays => shell.say(format!("Nothing is renamed. {why}"), cx),
                    Some(_) => {}
                }
            });
        });
    }

    fn stop_rename(&mut self, takes_keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            if takes_keyboard {
                self.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        }
    }

    /// The field in place of the title of this row.
    pub(super) fn name_field(&self, key: Key, cx: &mut Context<Self>) -> Option<AnyElement> {
        let it = self.renaming.as_ref()?;
        if self.content_of(key) != Some(it.id) {
            return None;
        }
        let field = Input::new(&it.input)
            .id("rename-field")
            .xsmall()
            .aria_label("New title");
        let list = self.scroll.bounds();
        let top = ROW * (place(&self.rows, key)? + 1) as f32 + self.scroll.offset().y;
        let problem = it.problem.clone().map(|why| {
            let note = div()
                .id("rename-problem")
                .test_support()
                .max_w(px(320.))
                .px_3()
                .py_2()
                .rounded(cx.theme().radius)
                .bg(cx.roles().menu)
                .shadow(crate::theme::lifted_shadow(cx))
                .child(problem(why, cx));
            let at = point(list.left() + px(24.), list.top() + top);
            let note = anchored()
                .position(at)
                .snap_to_window_with_margin(px(8.))
                .child(note);
            deferred(note).with_priority(POPUP_PRIORITY)
        });
        let field = div()
            .flex_1()
            .min_w_0()
            // The row doesn't open, and isn't taken along.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.stop_rename(true, window, cx);
            }))
            .child(field)
            .children(problem);
        Some(field.into_any_element())
    }
}

/// Where the title of a row at the top starts.
const TO_TITLE: Pixels = px(52.);

fn content_in(key: Key) -> Option<u64> {
    match key {
        Key::Content(id) => Some(id),
        _ => None,
    }
}

/// What Confluence is busy with, such as "Copying 12 of 40".
pub(super) fn progress(it: &LongTask) -> SharedString {
    let what = match it.what {
        Doing::Copying => "Copying",
        Doing::Archiving => "Archiving",
        Doing::DeletingSpace => return "Deleting a space…".into(),
    };
    match it.of {
        Some(1) | None => format!("{what}…").into(),
        Some(of) => format!("{what} {} of {of}", it.done).into(),
    }
}
