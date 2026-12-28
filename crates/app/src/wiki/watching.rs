//! Watching a page or its space, and who else does.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Focusable, IntoElement, Role, SharedString, WeakEntity,
    Window, actions,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        radio::{Radio, RadioGroup},
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::{Asked, Store, Watched, calls::people::Account};

use super::{
    actions::{AskAround, Target, plainly},
    copy::WikiCopy,
    keys::Keys,
    links::look_of,
    owner,
    pick::{self, PickList},
    profile::{Tab, named},
    rows::Rows,
    side::Side,
    usual_keys,
};
use crate::{
    shell::Shell,
    shortcuts::{self, Group, Place, Shortcut},
    theme::ActiveRoles,
    ui,
};

actions!(jirst, [Watch]);

#[derive(Clone, Copy, PartialEq)]
enum Of {
    This,
    Space,
}

/// What Confluence said, with what this person changed since.
struct Said {
    is_on: Result<bool, Asked>,
    all: Result<Vec<String>, Asked>,
}

pub struct Watching {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    around: Option<Arc<dyn AskAround>>,
    me: String,
    target: Target,
    /// Such as "page".
    kind: String,
    of: Of,
    /// `None` while Confluence is asked.
    said: [Option<Said>; 2],
    names: HashMap<String, SharedString>,
    adding: Option<PickList>,
    rows: Rows,
    /// Around the list, for when the row with the keyboard goes.
    list: FocusHandle,
    heard: SharedString,
}

pub fn open(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let me = shell.session().account.account_id.clone();
    let (copy, around, weak) = (
        shell.wiki.copy.clone(),
        shell.ask_around(),
        cx.weak_entity(),
    );
    let kind = look_of(target.content.kind, target.content.live).1;
    let view = cx.new(|cx| {
        let mut view = Watching {
            shell: weak,
            copy,
            around,
            me,
            target,
            kind: kind.to_lowercase(),
            of: Of::This,
            said: [None, None],
            names: HashMap::new(),
            adding: None,
            list: cx.focus_handle(),
            rows: Rows::default(),
            heard: SharedString::default(),
        };
        view.load(cx);
        view
    });
    pick::dialog("Watch".into(), 440., view, window, cx);
}

impl Watching {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.said = [None, None];
        let id = self.target.content.id;
        let key = self.target.space.as_ref().map(|it| it.key.clone());
        let around = self.around.clone();
        // Those who were added and aren't in Confluence yet have a name too.
        let mut waiting = Vec::new();
        for (id, _) in [Of::This, Of::Space]
            .iter()
            .filter_map(|of| self.watched(*of))
        {
            let more = self.copy.read(|store| store.watchers(id, &[], &self.me));
            waiting.extend(more.ok().flatten().unwrap_or_default());
        }
        let asking = cx.background_spawn(async move {
            let Some(around) = around else {
                let none = || Said {
                    is_on: Err(Asked::Offline),
                    all: Err(Asked::Offline),
                };
                return ([none(), none()], Vec::new());
            };
            let page = Said {
                is_on: around.watches(id),
                all: around.watchers(id),
            };
            let key = key.ok_or(Asked::Gone);
            let space = Said {
                is_on: key.clone().and_then(|key| around.watches_space(&key)),
                all: key.and_then(|key| around.watchers_of_space(&key)),
            };
            let all = [&page, &space].into_iter().flat_map(|it| &it.all);
            let mut all: Vec<String> = all.flatten().cloned().chain(waiting).collect();
            all.sort();
            all.dedup();
            // Without them the list still says how many there are.
            let accounts = around.accounts(&all).unwrap_or_default();
            ([page, space], accounts)
        });
        cx.spawn(async move |this, cx| {
            let (said, accounts) = asking.await;
            let _ = this.update(cx, |this, cx| this.take(said, &accounts, cx));
        })
        .detach();
    }

    fn take(&mut self, said: [Said; 2], accounts: &[Account], cx: &mut Context<Self>) {
        let names = self.copy.names_of(accounts);
        self.names
            .extend(names.into_iter().map(|(id, name)| (id, name.into())));
        let me = self.me.clone();
        let all = said.iter().flat_map(|it| &it.all).flatten().chain([&me]);
        for id in all {
            if !self.names.contains_key(id)
                && let Ok(Some(Some(name))) = self.copy.read(|store| store.person(id))
            {
                self.names.insert(id.clone(), name.into());
            }
        }
        self.said = [Of::This, Of::Space].map(|_| None);
        for (of, mut said) in [Of::This, Of::Space].into_iter().zip(said) {
            if let Some((id, watched)) = self.watched(of) {
                // What waits is newer.
                let read = self.copy.read(|store| {
                    let all = said.all.as_ref().ok();
                    let all = all.map(|all| store.watchers(id, all, &me)).transpose()?;
                    Ok((store.watching(&watched)?, all))
                });
                if let Ok(Some((is_on, all))) = read {
                    said.is_on = said.is_on.map(|it| is_on.unwrap_or(it));
                    said.all = said.all.map(|it| all.unwrap_or(it));
                }
            }
            self.said[of as usize] = Some(said);
        }
        cx.notify();
    }

    /// The id that the store has for it.
    fn watched(&self, of: Of) -> Option<(u64, Watched)> {
        Some(match of {
            Of::This => {
                let id = self.target.content.id;
                (id, Watched::Content(id))
            }
            Of::Space => {
                let id = self.target.space.as_ref()?.id;
                (id, Watched::Space(id))
            }
        })
    }

    /// Someone watches it from now on, or not any more.
    fn set(&mut self, person: String, on: bool, cx: &mut Context<Self>) {
        let of = self.of;
        let Some((id, watched)) = self.watched(of) else {
            return;
        };
        let is_me = person == self.me;
        let name = self.name(&person);
        if let Some(said) = &mut self.said[of as usize] {
            if is_me {
                said.is_on = Ok(on);
            }
            if let Ok(all) = &mut said.all {
                all.retain(|it| *it != person);
                all.extend(on.then(|| person.clone()));
            }
        }
        self.heard = match on {
            true => format!("{name} watches this").into(),
            false => format!("{name} doesn't watch this any more").into(),
        };
        cx.notify();
        let content = self.target.content.id;
        let changing = self.shell.update(cx, |shell, cx| {
            let act = move |store: &mut Store, now| {
                plainly(match is_me {
                    true => store.watch(&watched, on, now),
                    false => store.set_watcher(id, &person, on, now),
                })
            };
            shell.change_around(content, act, cx)
        });
        let Ok(changing) = changing else { return };
        cx.spawn(async move |this, cx| {
            let Err(why) = changing.await else { return };
            let _ = this.update(cx, |this, cx| {
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.say_not_changed(&why, cx);
                });
                this.load(cx);
            });
        })
        .detach();
    }

    fn name(&self, person: &str) -> SharedString {
        if person == self.me {
            return "You".into();
        }
        self.known_name(person).unwrap_or_else(|| "Someone".into())
    }

    fn known_name(&self, person: &str) -> Option<SharedString> {
        self.names.get(person).cloned()
    }

    fn may_change_others(&self) -> bool {
        let space = self.target.space.as_ref();
        space.is_some_and(|it| it.may_administer())
    }

    fn add_someone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let choose = move |it: pick::Choice, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.names.insert(it.id.clone(), it.name);
                this.set(it.id, true, cx);
            });
        };
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let source = owner::people(shell.read(cx), "Add someone", false, true, choose);
        let list = pick::list(source, window, cx);
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        let said = self.said[self.of as usize].as_ref();
        let all = said.and_then(|it| it.all.as_ref().ok());
        pick::mark(&list, all.into_iter().flatten().cloned().collect(), cx);
        list.focus_handle(cx).focus(window, cx);
        self.adding = Some(list);
        cx.notify();
    }

    fn row(&self, at: usize, person: &str, cx: &mut Context<Self>) -> AnyElement {
        let name = self.name(person);
        let may_remove = person == self.me || self.may_change_others();
        let remove = may_remove.then(|| {
            let person = person.to_string();
            self.rows
                .button(at, Button::new(("stop-watching", at)))
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip("Remove")
                .accessibility_label(format!("Remove {name} from who watches"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    // The row goes away.
                    this.list.focus(window, cx);
                    this.set(person.clone(), false, cx);
                }))
        });
        h_flex()
            .id(("watcher", at))
            .role(Role::ListItem)
            .aria_label(name.clone())
            .test_support()
            .h_8()
            .gap_2()
            .child(
                ui::person(self.known_name(person), cx)
                    .of(Some(person.to_string()))
                    .tiny(),
            )
            .child(div().flex_1().min_w_0().child(named(
                "watcher-name",
                Some(person),
                &name,
                Tab::Not,
                div().truncate().child(name.clone()),
                cx,
            )))
            .children(remove)
            .into_any_element()
    }
}

impl Render for Watching {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let note = |text: SharedString| div().text_sm().text_color(muted).child(text);
        let space = self.target.space.as_ref().map(|it| it.name.clone());
        let which = RadioGroup::horizontal("watch-what")
            .child(Radio::new("this").label(format!("This {}", self.kind)))
            .children(space.map(|name| Radio::new("space").label(format!("Space {name}"))))
            .selected_index(Some(self.of as usize))
            .on_change(cx.listener(|this, at: &usize, _, cx| {
                this.of = if *at == 0 { Of::This } else { Of::Space };
                this.adding = None;
                cx.notify();
            }));
        let all = self.said[self.of as usize].as_ref();
        let all = all.and_then(|it| it.all.as_ref().ok());
        let mut sorted = all.cloned().unwrap_or_default();
        sorted.sort_by_cached_key(|it| (*it != self.me, self.name(it).to_lowercase()));
        self.rows
            .fit(sorted.iter().map(|it| SharedString::from(it.clone())), cx);
        let said = self.said[self.of as usize].as_ref();
        let is_on = said.and_then(|it| it.is_on.as_ref().ok()).copied();
        let (label, about) = match self.of {
            Of::This => (
                format!("Watch this {}", self.kind),
                format!(
                    "You get news about this {} and its comments, and not about what is below it.",
                    self.kind
                ),
            ),
            Of::Space => (
                "Watch everything in this space".to_string(),
                "You get news about every page, blog post and comment in it.".to_string(),
            ),
        };
        let me = self.me.clone();
        let switch = Switch::new("watch")
            .label(label)
            .checked(is_on == Some(true))
            .disabled(is_on.is_none())
            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                this.set(me.clone(), *on, cx);
            }));
        let whole = self.said[Of::Space as usize].as_ref();
        let by_space = self.of == Of::This && whole.is_some_and(|it| it.is_on == Ok(true));
        let trouble = said.and_then(|it| it.is_on.as_ref().err());
        let below: SharedString = match (said, trouble) {
            (None, _) => "Asking Confluence…".into(),
            (_, Some(why)) => format!("{why}.").into(),
            _ if by_space => "You watch the whole space, so you get news about this too.".into(),
            _ => about.into(),
        };
        let again = trouble.is_some().then(|| {
            let again = Button::new("ask-watching-again").small().label("Try again");
            again.on_click(cx.listener(|this, _, _, cx| {
                this.load(cx);
                cx.notify();
            }))
        });
        let watchers = said.filter(|_| trouble.is_none()).map(|it| match &it.all {
            Err(why) => {
                let text = match why {
                    Asked::NotAllowed | Asked::Gone => {
                        "Confluence doesn't show you who watches this.".into()
                    }
                    why => format!("Can't get who watches this: {why}."),
                };
                note(text.into()).into_any_element()
            }
            Ok(all) if all.is_empty() => note("Nobody watches this.".into()).into_any_element(),
            Ok(_) => {
                let rows: Vec<_> = sorted
                    .iter()
                    .enumerate()
                    .map(|(at, it)| self.row(at, it, cx))
                    .collect();
                v_flex()
                    .id("watchers")
                    .role(Role::List)
                    .aria_label("Who watches this")
                    .test_support()
                    .track_focus(&self.list)
                    .key_context(shortcuts::LIST)
                    .on_key_down(cx.listener(|this, event, window, cx| {
                        if this.rows.press(event, window, cx) {
                            cx.notify();
                        }
                    }))
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .children(rows)
                    .into_any_element()
            }
        });
        let has_list = said.is_some_and(|it| it.all.is_ok());
        let add = (has_list && self.adding.is_none()).then(|| {
            let may = self.may_change_others();
            let button = Button::new("add-watcher")
                .small()
                .icon(IconName::UserPlus)
                .label("Add someone")
                .disabled(!may)
                .on_click(cx.listener(|this, _, window, cx| this.add_someone(window, cx)));
            let why = (!may).then(|| {
                let why = "Only administrators of the space can add and remove others.";
                div().text_xs().text_color(muted).child(why)
            });
            v_flex().gap_1().items_start().child(button).children(why)
        });
        v_flex()
            .id("watching")
            .test_support()
            .gap_4()
            .child(which)
            .child(
                v_flex()
                    .gap_1p5()
                    .items_start()
                    .child(switch)
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(pick::says("watch-note", below)),
                    )
                    .children(again),
            )
            .children(trouble.is_none().then(|| {
                v_flex()
                    .gap_1p5()
                    .child(ui::section("Who watches this", cx))
                    // Room for the first one, before Confluence answers.
                    .child(div().min_h_8().children(watchers))
            }))
            .children(add)
            .children(self.adding.as_ref().map(|it| pick::draw(it, 4.5, cx)))
            .child(
                div()
                    .absolute()
                    .size_0()
                    .overflow_hidden()
                    .child(LiveRegion::new("watch-heard", self.heard.clone())),
            )
    }
}

/// Its name in the list of shortcuts and in the palette.
pub const NAME: &str = "Watch the page";

pub const KEYS: Keys = Keys {
    group: Group {
        name: "A page",
        shortcuts: &[Shortcut {
            name: NAME,
            side: Some(Side::Confluence),
            place: Place::Main,
            keys: &["w", "secondary-alt-w"],
            action: || Box::new(Watch),
        }],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &Watch, window, cx| {
            usual_keys::press(IconName::Eye, shell, window, cx);
        }))
    },
};
