//! Who watches a work item, and who voted for it.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, IntoElement, KeyDownEvent, Pixels, Render, Role,
    ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::edits::{Change, Edit, EditState, Person};

use super::{People, What, ask, assignee::Choose, note, why};
use crate::{
    panel::scroll_with,
    shell::Shell,
    theme::ActiveRoles,
    ui::{name, person, section},
};

const ROW: Pixels = px(32.);
/// More than these scroll. Then the last one shows for a half, so people see that there is more.
const ROWS: usize = 8;

/// How high the list is with this many people.
fn room_for(count: usize) -> Pixels {
    match count > ROWS {
        true => ROW * (ROWS as f32 + 0.5),
        false => ROW * count.max(1) as f32,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Watching,
    Voting,
}

/// A list that floats, with what someone may change about it.
pub(super) struct Involved {
    shell: WeakEntity<Shell>,
    item: u64,
    part: Part,
    /// `None` until Jira answered. The error says why it didn't.
    heard: Option<Result<Vec<Person>, SharedString>>,
    /// Who came or went since Jira was asked, or just before that. The last one counts.
    changes: Vec<(Person, bool)>,
    /// Of its first control, or of the list itself without one.
    pub first: FocusHandle,
    add: FocusHandle,
    /// Per person, of the button that removes them.
    crosses: HashMap<String, FocusHandle>,
    /// The row whose button had the keyboard, to scroll to a new one only once.
    had_focus: Option<usize>,
    scroll: ScrollHandle,
    _asking: Task<()>,
    _following: Subscription,
}

/// Whom it is about, and whether they watch or voted.
fn change_of(edit: &Edit, part: Part, me: &Person) -> Option<(Person, bool)> {
    match (&edit.change, part) {
        (Change::Watch { person, on }, Part::Watching) => Some((person.clone(), *on)),
        (Change::Vote { on }, Part::Voting) => Some((me.clone(), *on)),
        _ => None,
    }
}

impl Involved {
    pub fn label(&self) -> &'static str {
        match self.part {
            Part::Watching => "Watchers",
            Part::Voting => "Voters",
        }
    }

    /// Who it is now. `None` without an answer from Jira.
    fn people(&self, shell: &Shell) -> Option<Vec<Person>> {
        let mut all = self.heard.as_ref()?.as_ref().ok()?.clone();
        let refused = shell.changes_of(self.item, self.part, true);
        for change in self.changes.iter().filter(|it| !refused.contains(it)) {
            let (person, on) = change;
            all.retain(|it| it.id != person.id);
            if *on {
                all.push(person.clone());
            }
        }
        Some(all)
    }

    fn set(&mut self, person: Person, on: bool, cx: &mut Context<Self>) {
        let change = Change::Watch {
            person: person.clone(),
            on,
        };
        let item = self.item;
        let saved = self
            .shell
            .update(cx, |shell, cx| shell.edit(item, change, cx));
        if saved.unwrap_or(false) {
            self.changes.push((person, on));
        }
        cx.notify();
    }

    pub fn is_watching(&self) -> bool {
        self.part == Part::Watching
    }

    /// The row whose button has the keyboard.
    fn focused(&self, people: &[Person], window: &Window) -> Option<usize> {
        let has_focus = |it: &Person| {
            let cross = self.crosses.get(&it.id);
            cross.is_some_and(|it| it.is_focused(window))
        };
        people.iter().position(has_focus)
    }

    /// Goes to the button of another row, or scrolls when no row has the keyboard. So nobody
    /// removes someone they don't see.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let people = self.shell.upgrade();
        let people = people.and_then(|shell| self.people(shell.read(cx)));
        let people = people.unwrap_or_default();
        if let Some(at) = self.focused(&people, window) {
            let last = people.len() - 1;
            let to = match key.key.as_str() {
                _ if key.modifiers.modified() => return,
                "down" => at + 1,
                "up" => at.saturating_sub(1),
                "pagedown" => at + ROWS,
                "pageup" => at.saturating_sub(ROWS),
                "end" => last,
                "home" => 0,
                _ => return,
            };
            if let Some(cross) = self.crosses.get(&people[to.min(last)].id) {
                cross.focus(window, cx);
            }
        } else if !scroll_with(&self.scroll, key, ROW) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Removes someone, and has the keyboard go to who comes next.
    fn remove(&mut self, who: Person, window: &mut Window, cx: &mut Context<Self>) {
        let people = self.shell.upgrade();
        let people = people.and_then(|shell| self.people(shell.read(cx)));
        let people = people.unwrap_or_default();
        let at = people.iter().position(|it| it.id == who.id).unwrap_or(0);
        let next = people.get(at + 1).or(people.get(at.wrapping_sub(1)));
        let next = next.and_then(|it| self.crosses.get(&it.id));
        next.unwrap_or(&self.add).focus(window, cx);
        self.set(who, false, cx);
    }

    fn row(&self, who: &Person, can_remove: bool, cx: &mut Context<Self>) -> AnyElement {
        let shown = SharedString::from(who.name.clone());
        let remove = can_remove.then(|| {
            let gone = who.clone();
            Button::new(SharedString::from(format!("remove-{}", who.id)))
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .when_some(self.crosses.get(&who.id), |button, focus| {
                    button.track_focus(focus)
                })
                .tooltip("Remove")
                .accessibility_label(format!("Remove {shown}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.remove(gone.clone(), window, cx);
                }))
        });
        h_flex()
            .id(SharedString::from(who.id.clone()))
            .role(Role::ListItem)
            .aria_label(shown.clone())
            .test_support()
            .h(ROW)
            .flex_shrink_0()
            .px_2()
            .gap_2()
            .text_sm()
            .child(person(Some(shown.clone()), cx))
            .child(div().flex_1().min_w_0().child(name("name", shown)))
            .children(remove)
            .into_any_element()
    }
}

impl Render for Involved {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = v_flex().p_1().gap_1();
        let Some(shell) = self.shell.upgrade() else {
            return list;
        };
        let shell = shell.read(cx);
        // Someone can have deleted it.
        let Some(item) = shell.item(self.item) else {
            return list.child(note("This work item is gone", cx));
        };
        let (me, may) = (shell.me(), shell.may_with(&item));
        let people = self.people(shell);
        for person in people.iter().flatten() {
            let cross = self.crosses.entry(person.id.clone());
            cross.or_insert_with(|| cx.focus_handle());
        }
        let focused = people.as_ref().and_then(|it| self.focused(it, window));
        if let Some(at) = focused.filter(|_| focused != self.had_focus) {
            // Tab doesn't scroll by itself.
            self.scroll.scroll_to_item(at);
        }
        self.had_focus = focused;
        let is_watching = self.part == Part::Watching;
        let is_on = item.fields["watches"]["isWatching"] == true;
        let count = match self.part {
            Part::Watching => &item.fields["watches"]["watchCount"],
            Part::Voting => &item.fields["votes"]["votes"],
        };
        // The room is there before the names are.
        let count = count.as_u64().unwrap_or(0) as usize;
        let count = people.as_ref().map_or(count, Vec::len);

        let toggle = is_watching.then(|| {
            let (icon, label) = match is_on {
                true => (IconName::EyeOff, "Stop watching"),
                false => (IconName::Eye, "Start watching"),
            };
            let toggle = Button::new("toggle-watch").ghost().small();
            toggle
                .icon(icon)
                .label(label)
                .track_focus(&self.first)
                .on_click(cx.listener(move |this, _, _, cx| this.set(me.clone(), !is_on, cx)))
        });
        let muted = cx.roles().text_muted;
        let say = |text: &'static str| {
            h_flex()
                .id("note")
                .role(Role::Note)
                .aria_label(text)
                .test_support()
                .h(ROW)
                .px_2()
                .text_sm()
                .text_color(muted)
                .child(text)
                .into_any_element()
        };
        let content = match (&self.heard, people) {
            _ if !may.see_watchers => None,
            (None, _) => Some(say("Asking Jira…")),
            (Some(Err(why)), _) => Some(
                div()
                    .mx_neg_1()
                    .child(note(why.clone(), cx))
                    .into_any_element(),
            ),
            (_, Some(people)) if people.is_empty() => Some(say(match self.part {
                Part::Watching => "Nobody watches this",
                Part::Voting => "Nobody voted for this",
            })),
            (_, Some(people)) => {
                let can_remove = is_watching && may.manage_watchers;
                let rows = people.iter().map(|it| self.row(it, can_remove, cx));
                let rows: Vec<_> = rows.collect();
                let rows = v_flex()
                    .id("people")
                    .role(Role::List)
                    .aria_label(self.label())
                    .test_support()
                    .max_h(room_for(count))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows);
                Some(rows.into_any_element())
            }
            (_, None) => None,
        };
        let content = content.map(|content| {
            let heading = match count {
                0 => self.label().to_string(),
                count => format!("{} ({count})", self.label()),
            };
            v_flex()
                .child(div().px_2().pt_2().pb_1().child(section(heading, cx)))
                .child(div().min_h(room_for(count)).child(content))
        });
        let add = (is_watching && may.manage_watchers).then(|| {
            Button::new("add-watchers")
                .ghost()
                .small()
                .track_focus(&self.add)
                .icon(IconName::UserPlus)
                .label("Add watchers")
                .on_click(cx.listener(move |this, _, window, cx| {
                    if may.see_watchers && this.heard.is_none() {
                        // Until then the choices would have those who watch already.
                        return;
                    }
                    let (shell, item) = (this.shell.clone(), this.item);
                    let there = shell.upgrade();
                    let there = there.and_then(|shell| this.people(shell.read(cx)));
                    let there = there.unwrap_or_default().into_iter().map(|it| it.id);
                    let there: HashSet<String> = there.collect();
                    // This list makes way for that one.
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            shell.choose_watcher(item, there, window, cx);
                        });
                    });
                }))
        });
        list.when(!is_watching, |list| list.track_focus(&self.first))
            .on_key_down(cx.listener(Self::on_key))
            .children(toggle.map(|toggle| h_flex().child(toggle)))
            .children(content)
            .children(add.map(|add| h_flex().child(add)))
    }
}

impl Shell {
    /// The edits of a work item about who watches or voted: those that Jira refused, or else those
    /// that it still gets.
    fn changes_of(&self, item: u64, part: Part, is_refused: bool) -> Vec<(Person, bool)> {
        let me = self.me();
        let edits = self.editing.edits.iter().filter(|it| it.item == item);
        let edits = edits.filter(|it| matches!(it.state, EditState::Refused { .. }) == is_refused);
        edits.filter_map(|it| change_of(it, part, &me)).collect()
    }

    pub(crate) fn show_watchers(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_involved(item, Part::Watching, window, cx);
    }

    /// The eye closes its own list.
    pub(crate) fn toggle_watchers(
        &mut self,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(What::Involved(open)) = self.editing.floating.as_ref().map(|it| &it.what)
            && open.read(cx).part == Part::Watching
        {
            return self.close_floating(window, cx);
        }
        self.show_watchers(item, window, cx);
    }

    pub(crate) fn show_voters(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_involved(item, Part::Voting, window, cx);
    }

    fn show_involved(
        &mut self,
        item: u64,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = self.id_now(item);
        let Some(now) = self.item(item) else { return };
        let may_see = self.may_with(&now).see_watchers;
        let changes = self.changes_of(item, part, false);
        let questions = self.editing.questions.clone();
        let shell = cx.entity();
        let involved = cx.new(|cx| {
            let asking = may_see.then(|| {
                let asking = ask(
                    questions,
                    move |it| match part {
                        Part::Watching => it.watchers(item),
                        Part::Voting => it.voters(item),
                    },
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    let answer = asking.await;
                    let _ = this.update(cx, |this: &mut Involved, cx| {
                        this.heard = Some(answer.map_err(|error| why(&error).into()));
                        cx.notify();
                    });
                })
            });
            Involved {
                shell: shell.downgrade(),
                item,
                part,
                heard: None,
                changes,
                first: cx.focus_handle(),
                add: cx.focus_handle(),
                crosses: HashMap::new(),
                had_focus: None,
                scroll: ScrollHandle::new(),
                _asking: asking.unwrap_or(Task::ready(())),
                _following: cx.observe(&shell, |_, _, cx| cx.notify()),
            }
        });
        self.float(What::Involved(involved), window, cx);
    }

    /// Opens the people who can see the work item and aren't in `there`, to have one watch it.
    fn choose_watcher(
        &mut self,
        item: u64,
        there: HashSet<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.item(item) else { return };
        let shell = cx.weak_entity();
        let choose: Choose = std::rc::Rc::new(move |who: Option<Person>, window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                if let Some(person) = who {
                    shell.edit(item, Change::Watch { person, on: true }, cx);
                }
                // Back to the list, which has them now.
                shell.show_watchers(item, window, cx);
                let open = shell.editing.floating.as_ref().map(|it| &it.what);
                if let Some(What::Involved(open)) = open {
                    open.read(cx).add.clone().focus(window, cx);
                }
            });
        });
        let list = People::list(self, now.key, None, Some(there), choose, window, cx);
        // The line below the list is drawn here.
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        self.float(What::Assignee(list), window, cx);
    }
}
