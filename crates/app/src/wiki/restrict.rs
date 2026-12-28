//! Who may see and edit something. What a parent limits counts too, so that is on top.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, IntoElement, KeyDownEvent, Role, ScrollHandle,
    SharedString, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogId,
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        radio::{Radio, RadioGroup},
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    wiki::{
        Access, Allowed, Asked, Limits, Principal, Restrictions,
        edits::{NotNow, Undo},
    },
};

use super::{
    actions::{AskAround, Refusal, Target, ask, plainly},
    copy::WikiCopy,
    owner,
    pick::{self, Look, PickList},
    rows::Rows,
};
use crate::{shell::Shell, shortcuts, theme::ActiveRoles, ui};

const CHOICES: [(Access, &str, &str); 3] = [
    (
        Access::Everyone,
        "everyone",
        "Everyone in the space can see and edit this",
    ),
    (
        Access::OnlySee,
        "only-see",
        "Everyone can see this, and only some people can edit it",
    ),
    (
        Access::Nothing,
        "nothing",
        "Only some people can see or edit this",
    ),
];

struct Restricting {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    around: Option<Arc<dyn AskAround>>,
    me: String,
    target: Target,
    /// How it was when this opened. `None` while Confluence is asked.
    from: Option<Result<Restrictions, Asked>>,
    to: Restrictions,
    /// Of people and groups, by their ids.
    names: HashMap<String, SharedString>,
    /// Nothing changes and the dialog stays until the answer is there, so nothing gets lost.
    is_saving: bool,
    dialog: Option<DialogId>,
    /// Why this person can only look at it.
    why_not: Option<&'static str>,
    /// The buttons of the rows: what someone may, and to take them off.
    rows: [Rows; 2],
    adding: PickList,
    /// Around the list, for when the row with the keyboard goes.
    list: FocusHandle,
    scroll: ScrollHandle,
}

fn id_of(who: &Principal) -> &str {
    match who {
        Principal::Person(id) | Principal::Group(id) => id,
    }
}

/// Whether what is above shuts someone out. `Some(true)` when a group there can still have them.
fn shuts_out(limits: &Limits, who: &Principal) -> Option<bool> {
    let view = &limits.view;
    if view.is_everyone() {
        return None;
    }
    match who {
        Principal::Person(id) => (!view.people.contains(id)).then_some(!view.groups.is_empty()),
        Principal::Group(id) => (!view.groups.contains(id)).then_some(false),
    }
}

pub fn open(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    if let Some(target) = shell.target(id) {
        open_for(shell, target, window, cx);
    }
}

/// For a draft, with what is above it where it goes.
pub fn open_for(shell: &mut Shell, target: Target, window: &mut Window, cx: &mut Context<Shell>) {
    let title = SharedString::from(format!("Who can see “{}”", target.content.title));
    // The lock of a page is for everyone, and so is the list of what is above it.
    let why_not = target.no_change();
    let me = shell.session().account.account_id.clone();
    let (copy, around, weak) = (
        shell.wiki.copy.clone(),
        shell.ask_around(),
        cx.weak_entity(),
    );
    let view = cx.new(|cx: &mut Context<Restricting>| {
        let this = cx.weak_entity();
        let choose = move |it: pick::Choice, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.add(it, cx));
        };
        let source = owner::people(shell, "Add people and groups", true, true, choose);
        let adding = pick::list(source, window, cx);
        cx.observe(&adding, |_, _, cx| cx.notify()).detach();
        let mut view = Restricting {
            shell: weak,
            copy,
            around,
            me,
            target,
            from: None,
            to: Restrictions::default(),
            names: HashMap::new(),
            is_saving: false,
            dialog: None,
            why_not,
            rows: Default::default(),
            adding,
            list: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        };
        view.load(cx);
        view
    });
    let shown = view.clone();
    let dialog = window.open_dialog(cx, move |dialog, window, cx| {
        let can_close = !shown.read(cx).is_saving;
        pick::look_of_dialog(dialog, &title, 520., window, cx)
            .keyboard(can_close)
            .overlay_closable(can_close)
            .close_button(can_close)
            .child(shown.clone())
    });
    view.update(cx, |it, _| it.dialog = Some(dialog));
}

impl Restricting {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.from = None;
        let (id, kind) = (self.target.content.id, self.target.content.kind);
        let around = self.around.clone();
        let asking = cx.background_spawn(async move {
            if is_new(id) {
                // Confluence doesn't have it yet.
                return (Ok(Restrictions::default()), Vec::new(), Vec::new());
            }
            let Some(around) = around else {
                return (Err(Asked::Offline), Vec::new(), Vec::new());
            };
            let answer = around.restrictions(kind, id);
            let (mut names, mut accounts) = (Vec::new(), Vec::new());
            if let Ok(it) = &answer {
                let mut people = Vec::new();
                for who in it.all.iter().map(|it| &it.who) {
                    match who {
                        Principal::Person(id) => people.push(id.clone()),
                        // One that is gone has no name.
                        Principal::Group(id) => {
                            names.extend(around.group(id).ok().map(|it| (id.clone(), it)));
                        }
                    }
                }
                accounts = around.accounts(&people).unwrap_or_default();
            }
            (answer, names, accounts)
        });
        cx.spawn(async move |this, cx| {
            let (answer, mut names, accounts) = asking.await;
            let _ = this.update(cx, |this, cx| {
                names.extend(this.copy.names_of(&accounts));
                let names = names.into_iter().map(|(id, name)| (id, name.into()));
                this.names.extend(names);
                let from = answer.and_then(|it| {
                    let now = this.copy.read(|store| store.restrictions_now(id, it));
                    // Without what waits, saving could take it back.
                    now.ok().flatten().ok_or(Asked::Gone)
                });
                if let Ok(from) = &from {
                    this.to = from.clone();
                }
                this.from = Some(from);
                this.changed(cx);
            });
        })
        .detach();
    }

    fn name(&self, who: &Principal) -> SharedString {
        let id = id_of(who);
        if let Some(name) = self.names.get(id) {
            return name.clone();
        }
        match who {
            Principal::Person(id) if *id == self.me => "You".into(),
            Principal::Person(id) => {
                let name = self.copy.read(|store| store.person(id));
                let name = name.ok().flatten().flatten();
                name.map_or_else(|| "Someone".into(), SharedString::from)
            }
            Principal::Group(_) => "A group".into(),
        }
    }

    fn is_fixed(&self) -> bool {
        self.why_not.is_some() || self.is_saving
    }

    fn add(&mut self, it: pick::Choice, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        let who = match it.look {
            Look::Person(id) => Principal::Person(id),
            _ => Principal::Group(it.id.clone()),
        };
        self.names.insert(it.id, it.name);
        if !self.to.all.iter().any(|it| it.who == who) {
            self.to.all.push(Allowed {
                who,
                may_edit: true,
            });
        }
        self.changed(cx);
        cx.notify();
    }

    fn choose(&mut self, access: Access, cx: &mut Context<Self>) {
        self.to.access = access;
        // Who closes it stays on the list, so that shows at once.
        let me = Principal::Person(self.me.clone());
        let from = self.from.as_ref().and_then(|it| it.as_ref().ok());
        let was_open = from.is_some_and(|it| it.access == Access::Everyone);
        if access != Access::Everyone && was_open && !self.to.all.iter().any(|it| it.who == me) {
            self.to.all.insert(
                0,
                Allowed {
                    who: me,
                    may_edit: true,
                },
            );
        }
        self.changed(cx);
    }

    /// The list to search marks who is on it.
    fn changed(&self, cx: &mut Context<Self>) {
        let all = self.to.all.iter().map(|it| id_of(&it.who).to_string());
        pick::mark(&self.adding, all.collect(), cx);
        cx.notify();
    }

    /// Asks first when this person would lose the right to edit it. The dialog stays open until it is
    /// done, so nobody has to make the list again.
    fn save(&mut self, locks_out: bool, cx: &mut Context<Self>) {
        let (Some(Ok(from)), false) = (self.from.clone(), self.is_saving) else {
            return;
        };
        let (id, to, me) = (self.target.content.id, self.to.clone(), self.me.clone());
        let act = move |store: &mut jirst_core::wiki::Store, now| {
            plainly(store.restrict(id, (&from, &to), &me, locks_out, now))
        };
        let changing = self.shell.update(cx, |shell, cx| {
            (shell.change_around(id, act, cx), shell.window)
        });
        let Ok((changing, window)) = changing else {
            return;
        };
        self.is_saving = true;
        cx.notify();
        // The answer is said whatever happens to the dialog.
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let done = changing.await;
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.saved(done, window, cx));
            });
        })
        .detach();
    }

    fn saved(&mut self, done: Result<Undo, Refusal>, window: &mut Window, cx: &mut Context<Self>) {
        self.is_saving = false;
        cx.notify();
        let id = self.target.content.id;
        match done {
            Ok(undo) => {
                if let Some(dialog) = self.dialog {
                    window.close_dialog_by_id(dialog, cx);
                }
                let said = "Changed who can see and edit this".into();
                let _ = self
                    .shell
                    .update(cx, |shell, cx| shell.say_changed(id, said, undo, cx));
            }
            Err(Refusal::NotNow(NotNow::LocksYouOut)) => {
                let this = cx.entity();
                ask(
                    "Take away your own right to edit this?".into(),
                    "You aren't on the list as someone who can edit. Only the others on it, or an \
                     administrator, can give it back to you.",
                    "Save anyway",
                    move |_, cx| {
                        this.update(cx, |this, cx| this.save(true, cx));
                    },
                    window,
                    cx,
                );
            }
            Err(why) => {
                let _ = self
                    .shell
                    .update(cx, |shell, cx| shell.say_not_changed(&why, cx));
            }
        }
    }

    fn scroll_by(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let (at, end) = (self.scroll.offset(), self.scroll.max_offset().y);
        let y = match event.keystroke.key.as_str() {
            "up" => at.y + px(32.),
            "down" => at.y - px(32.),
            "home" => px(0.),
            "end" => -end,
            _ => return,
        };
        self.scroll.set_offset(point(at.x, y.clamp(-end, px(0.))));
        cx.stop_propagation();
        cx.notify();
    }

    /// Who is on the list and can't see something above it.
    fn warnings(&self) -> Vec<String> {
        if self.to.access == Access::Everyone {
            return Vec::new();
        }
        let mut all = Vec::new();
        for (_, title, limits) in self.target.limits.iter().skip(1) {
            let Some(limits) = limits else { continue };
            for has_groups in [false, true] {
                let out = self.to.all.iter().map(|it| &it.who);
                let out = out.filter(|it| shuts_out(limits, it) == Some(has_groups));
                let names: Vec<String> = out.map(|it| self.name(it).to_string()).collect();
                if names.is_empty() {
                    continue;
                }
                let but = match has_groups {
                    true => " Unless they are in one of the groups there.",
                    false => "",
                };
                all.push(format!(
                    "Not on the list of “{title}”, so they can't see this either: {}.{but}",
                    names.join(", ")
                ));
            }
        }
        all
    }

    /// What is limited above it, with the way there.
    fn above(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let muted = cx.roles().text_muted;
        let note = |text: String| {
            div()
                .id("limited-by")
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .flex_1()
                .min_w_0()
                .child(text)
        };
        let Some((id, title, _)) = self.target.limited_by() else {
            let is_known = self.target.limits.iter().skip(1).all(|it| it.2.is_some());
            let text =
                "Jirst doesn't know who can see everything above this. That can limit it too.";
            let line = note(text.into()).text_sm().text_color(muted);
            return (!is_known).then(|| line.into_any_element());
        };
        let id = *id;
        let text =
            format!("Only people who can see “{title}” can see this, because it is in there.");
        let to = Button::new("open-parent-restrictions")
            .small()
            .label("Open its list")
            .disabled(self.is_saving)
            .accessibility_label(format!("Who can see “{title}”"))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.close_dialog(cx);
                let shell = this.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| open(shell, id, window, cx));
                });
            }));
        let row = h_flex()
            .p_2()
            .gap_2()
            .rounded(cx.theme().radius)
            .bg(cx.roles().sunken)
            .text_sm()
            .child(
                Icon::new(IconName::Lock)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(muted),
            )
            .child(note(text))
            .child(to);
        Some(row.into_any_element())
    }

    fn row(&self, at: usize, it: &Allowed, cx: &mut Context<Self>) -> AnyElement {
        let name = self.name(&it.who);
        let picture = match &it.who {
            Principal::Person(id) => ui::person(Some(name.clone()), cx)
                .of(Some(id.clone()))
                .tiny()
                .into_any_element(),
            Principal::Group(_) => Icon::new(IconName::Users)
                .size_4()
                .text_color(cx.roles().text_muted)
                .into_any_element(),
        };
        let word = |may_edit: bool| if may_edit { "Can edit" } else { "Can see" };
        let (this, who, may_edit) = (cx.weak_entity(), it.who.clone(), it.may_edit);
        let right = self.rows[0]
            .button(at, Button::new(("may", at)))
            .disabled(self.is_fixed())
            .ghost()
            .small()
            .label(word(may_edit))
            .dropdown_caret(true)
            .accessibility_label(format!("{name}: {}", word(may_edit)))
            .dropdown_menu(move |menu: PopupMenu, _, _| {
                [true, false].into_iter().fold(menu, |menu, choice| {
                    let (this, who) = (this.clone(), who.clone());
                    let item = PopupMenuItem::new(word(choice)).checked(choice == may_edit);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            let mut all = this.to.all.iter_mut();
                            if let Some(it) = all.find(|it| it.who == who) {
                                it.may_edit = choice;
                            }
                            cx.notify();
                        });
                    }))
                })
            });
        let who = it.who.clone();
        let remove = self.rows[1]
            .button(at, Button::new(("disallow", at)))
            .disabled(self.is_fixed())
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Remove")
            .accessibility_label(format!("Remove {name}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                // The row goes away.
                this.list.focus(window, cx);
                this.to.all.retain(|it| it.who != who);
                this.changed(cx);
            }));
        h_flex()
            .id(("allowed", at))
            .role(Role::ListItem)
            .aria_label(format!("{name}, {}", word(may_edit)))
            .test_support()
            .h_8()
            .gap_2()
            .child(h_flex().w_5().justify_center().child(picture))
            .child(div().flex_1().min_w_0().child(match &it.who {
                Principal::Person(id) => super::profile::named(
                    "allowed-name",
                    Some(id),
                    &name,
                    super::profile::Tab::Not,
                    div().truncate().child(name.clone()),
                    cx,
                ),
                Principal::Group(_) => ui::name("allowed", name),
            }))
            .child(right)
            .child(remove)
            .into_any_element()
    }
}

impl Render for Restricting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let all = v_flex()
            .id("restrictions")
            .test_support()
            .gap_4()
            .children(self.above(cx));
        let from = match &self.from {
            Some(Ok(from)) => from,
            other => {
                let text = match other {
                    Some(Err(why)) => format!("Can't get who can see this: {why}."),
                    _ => "Asking Confluence…".into(),
                };
                let again = Button::new("ask-restrictions-again").small();
                let again = again
                    .label("Try again")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load(cx);
                        cx.notify();
                    }));
                let line = pick::says("restrictions-note", text);
                return all
                    .child(div().text_sm().text_color(roles.text_muted).child(line))
                    .children(other.is_some().then(|| h_flex().child(again)));
            }
        };
        let is_same = *from == self.to;
        let keys = self
            .to
            .all
            .iter()
            .map(|it| SharedString::from(id_of(&it.who).to_string()));
        let keys: Vec<_> = keys.collect();
        for rows in &mut self.rows {
            // The keyboard went to the list before a row left.
            rows.fit(keys.iter().cloned(), cx);
        }
        let access = self.to.access;
        let radios = CHOICES.map(|(_, id, label)| Radio::new(id).label(label));
        let choice = RadioGroup::vertical("access")
            .disabled(self.is_fixed())
            .children(radios)
            .selected_index(CHOICES.iter().position(|it| it.0 == access))
            .on_change(cx.listener(|this, at: &usize, _, cx| this.choose(CHOICES[*at].0, cx)));
        let rows: Vec<_> = self.to.all.iter().enumerate().collect();
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(at, it)| self.row(at, it, cx))
            .collect();
        let people = (access != Access::Everyone).then(|| {
            let nobody = rows.is_empty().then(|| {
                let line = div().text_sm().text_color(roles.text_muted);
                line.child("Nobody is on the list yet.")
            });
            v_flex()
                .gap_2()
                .child(
                    v_flex()
                        .id("allowed-list")
                        .role(Role::List)
                        .aria_label("Who is on the list")
                        .test_support()
                        .track_focus(&self.list)
                        .key_context(shortcuts::LIST)
                        // The buttons scroll it, and here they are all off.
                        .tab_stop(self.why_not.is_some())
                        .track_scroll(&self.scroll)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if this.why_not.is_some() {
                                this.scroll_by(event, cx);
                                return;
                            }
                            if this.rows.iter_mut().any(|it| it.press(event, window, cx)) {
                                cx.notify();
                            }
                        }))
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .children(rows)
                        .children(nobody),
                )
                .children(
                    self.why_not
                        .is_none()
                        .then(|| pick::draw(&self.adding, 3.5, cx)),
                )
        });
        let warnings = self.warnings().join(" ");
        // There is room for one from the start, so the buttons stay where they are.
        let can_warn = access != Access::Everyone && self.target.limited_by().is_some();
        let warning = (!warnings.is_empty()).then(|| {
            let icon = Icon::new(IconName::TriangleAlert).size_4().flex_shrink_0();
            let line = h_flex().items_start().gap_2().text_sm();
            line.child(icon.text_color(roles.warning))
                .child(pick::says("restrictions-warning", warnings))
        });
        let why_not = self.why_not.map(|why| {
            let line = div().text_sm().text_color(roles.text_muted);
            line.child(pick::says("restrictions-why-not", format!("{why}.")))
        });
        let cancel = Button::new("cancel-restrictions")
            .label(if self.why_not.is_some() {
                "Close"
            } else {
                "Cancel"
            })
            .disabled(self.is_saving)
            .on_click(|_, window, cx| window.close_dialog(cx));
        let save = Button::new("save-restrictions")
            .primary()
            .label("Save")
            .disabled(is_same || self.is_saving)
            .on_click(cx.listener(|this, _, _, cx| this.save(false, cx)));
        all.child(choice)
            .children(people)
            .children(can_warn.then(|| div().min_h_10().children(warning)))
            .children(why_not)
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(cancel)
                    .children(self.why_not.is_none().then_some(save)),
            )
    }
}

#[cfg(test)]
mod tests {
    use jirst_core::wiki::Who;

    use super::*;

    #[test]
    fn who_a_parent_shuts_out() {
        let some = |people: &[&str], groups: &[&str]| Limits {
            view: Who {
                people: people.iter().map(|it| it.to_string()).collect(),
                groups: groups.iter().map(|it| it.to_string()).collect(),
            },
            edit: Who::default(),
        };
        let kim = Principal::Person("kim".into());
        let team = Principal::Group("team".into());
        assert_eq!(shuts_out(&some(&[], &[]), &kim), None);
        assert_eq!(shuts_out(&some(&["kim"], &[]), &kim), None);
        assert_eq!(shuts_out(&some(&["sam"], &[]), &kim), Some(false));
        // A group can have them in it.
        assert_eq!(shuts_out(&some(&["sam"], &["team"]), &kim), Some(true));
        assert_eq!(shuts_out(&some(&["sam"], &["team"]), &team), None);
        assert_eq!(shuts_out(&some(&["kim"], &[]), &team), Some(false));
    }
}
