//! Making a space, and what a space says about itself: one form for both. And what happens when
//! Confluence has the new space, which can take a while.

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    SharedString, Subscription, WeakEntity, Window,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        radio::{Radio, RadioGroup},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::{
    NewSpace, Space, SpaceChange, Store,
    edits::{NotNow, WikiEdit, WikiState},
};

use super::{actions::plainly, edit::NOT_NOW, links::with_shell, space::overview};
use crate::{
    edit::comment::{DISCARD, confirm},
    message::Notification,
    screens::Spot,
    shell::Shell,
    theme::ActiveRoles,
    ui::{problem, wrong},
};

/// Longer than Confluence takes.
const LONGEST: usize = 200;
const LONGEST_KEY: usize = 255;

/// A new space that Confluence doesn't have yet, and where someone was when they made it.
pub struct Coming {
    name: SharedString,
    here: Option<Spot>,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Key,
}

struct SpaceForm {
    shell: WeakEntity<Shell>,
    /// The space that it changes. `None` for a new one.
    old: Option<Space>,
    /// The edit of a new space that Confluence refused. This one takes its place.
    instead_of: Option<i64>,
    name: Entity<InputState>,
    key: Entity<InputState>,
    about: Entity<TextareaState>,
    private: bool,
    /// How it was filled in when it opened.
    start: [String; 3],
    was_private: bool,
    problem: Option<(Field, SharedString)>,
    is_busy: bool,
    _typing: Vec<Subscription>,
}

/// What someone filled in for a space that Confluence refused.
fn filled_in(edit: &WikiEdit) -> NewSpace {
    let text = |name: &str| edit.data[name].as_str().unwrap_or_default().to_string();
    // A key that Jirst made is no choice of anyone.
    let key = Some(text("key")).filter(|it| !it.is_empty() && edit.data["picked"] != true);
    NewSpace {
        name: text("name"),
        key,
        description: text("description"),
        private: edit.data["private"] == true,
    }
}

impl SpaceForm {
    fn open(
        old: Option<Space>,
        (new, instead_of): (NewSpace, Option<i64>),
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let shell = cx.weak_entity();
        let title = match old {
            Some(_) => "Space details",
            None => "Create space",
        };
        let start = match &old {
            Some(old) => [old.name.clone(), String::new(), old.description.clone()],
            None => [
                new.name.clone(),
                new.key.clone().unwrap_or_default(),
                new.description.clone(),
            ],
        };
        let form = cx.new(|cx: &mut Context<SpaceForm>| {
            let [name, key, about] = start.clone();
            let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
            let key = cx.new(|cx| {
                let input = InputState::new(window, cx).default_value(key);
                input.placeholder("Made from the name")
            });
            let about = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .default_value(about)
            });
            let typing = [&name, &key].map(|it| {
                cx.subscribe_in(
                    it,
                    window,
                    |this: &mut Self, _, event, window, cx| match event {
                        InputEvent::Change if this.problem.take().is_some() => cx.notify(),
                        InputEvent::PressEnter { .. } => this.save(window, cx),
                        _ => {}
                    },
                )
            });
            SpaceForm {
                shell,
                old,
                instead_of,
                name,
                key,
                about,
                private: new.private,
                was_private: new.private,
                start,
                problem: None,
                is_busy: false,
                _typing: typing.into(),
            }
        });
        let first = form.read(cx).name.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let leaving = form.clone();
            dialog
                .bg(cx.roles().menu)
                .title(title)
                .entrance(DialogEntrance::None)
                .overlay_closable(false)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, window, cx| {
                    leaving.update(cx, |form, cx| form.may_leave(window, cx))
                })
                .w(px(480.))
                .child(form.clone())
        });
        window.defer(cx, move |window, cx| {
            first.focus_handle(cx).focus(window, cx)
        });
    }

    fn now(&self, cx: &App) -> [String; 3] {
        [
            self.name.read(cx).value().to_string(),
            self.key.read(cx).value().to_string(),
            self.about.read(cx).value().to_string(),
        ]
    }

    /// Asks first when there is something to lose.
    fn may_leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_busy {
            return false;
        }
        if self.now(cx) == self.start && self.private == self.was_private {
            return true;
        }
        let close = |window: &mut Window, cx: &mut App| window.close_dialog(cx);
        let title = match self.old {
            Some(_) => "Discard your changes?",
            None => "Discard this new space?",
        };
        confirm(title, DISCARD, close, window, cx);
        false
    }

    fn fail(&mut self, (field, why): (Field, String), window: &mut Window, cx: &mut Context<Self>) {
        self.problem = Some((field, why.into()));
        let input = match field {
            Field::Name => &self.name,
            Field::Key => &self.key,
        };
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let [name, key, about] = self.now(cx).map(|it| it.trim().to_string());
        if name.is_empty() {
            return self.fail((Field::Name, NotNow::NoName.to_string()), window, cx);
        }
        if name.chars().count() > LONGEST {
            let why = format!("A name has at most {LONGEST} characters");
            return self.fail((Field::Name, why), window, cx);
        }
        if key.len() > LONGEST_KEY {
            let why = format!("A key has at most {LONGEST_KEY} characters");
            return self.fail((Field::Key, why), window, cx);
        }
        if let Some(old) = &self.old {
            // Only what this person changed goes out.
            let changed = |to: &String, from: &String| (to != from.trim()).then(|| to.clone());
            let change = SpaceChange {
                name: changed(&name, &self.start[0]),
                description: changed(&about, &self.start[2]),
                home: None,
            };
            if change == SpaceChange::default() {
                return window.close_dialog(cx);
            }
            return self.save_details(old.id, change, window, cx);
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        self.is_busy = true;
        cx.notify();
        let (new, instead_of) = (
            NewSpace {
                name: name.clone(),
                key: Some(key).filter(|it| !it.is_empty()),
                description: about,
                private: self.private,
            },
            self.instead_of,
        );
        let copy = shell.read(cx).wiki.copy.clone();
        let making = copy.write(
            move |store| {
                if let Some(key) = &new.key {
                    let all = store.spaces()?;
                    let mut all = all.iter();
                    if let Some(it) = all.find(|it| it.key.eq_ignore_ascii_case(key)) {
                        let why = format!("{} has this key already", it.name);
                        return Ok(Err((Field::Key, why)));
                    }
                }
                let made = match instead_of {
                    Some(old) => store.make_space_again(old, &new)?,
                    None => store.make_space(&new, Utc::now())?,
                };
                Ok(made.map_err(|why| {
                    let field = match why {
                        NotNow::InKey(_) => Field::Key,
                        _ => Field::Name,
                    };
                    (field, why.to_string())
                }))
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let done = making.await;
            if let Some(Ok(Ok(id))) = &done {
                let id = *id;
                shell.update(cx, |shell, cx| {
                    shell.space_starts(id, name.into(), instead_of, cx)
                });
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match done {
                    Some(Ok(Ok(_))) => window.close_dialog(cx),
                    Some(Ok(Err(why))) => this.fail(why, window, cx),
                    _ => this.fail((Field::Name, NOT_NOW.into()), window, cx),
                }
            });
        })
        .detach();
    }

    /// The dialog stays until the copy has it, so nothing that someone typed gets lost.
    fn save_details(
        &mut self,
        id: u64,
        change: SpaceChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        self.is_busy = true;
        cx.notify();
        let act = move |store: &mut Store, now| plainly(store.change_space(id, &change, now));
        let changing = shell.update(cx, |shell, cx| shell.change_around(id, act, cx));
        cx.spawn_in(window, async move |this, cx| {
            let done = changing.await.map(|undo| {
                shell.update(cx, |shell, cx| {
                    shell.space_changed(id, "Changed the space details".into(), undo, cx);
                });
            });
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match done {
                    Ok(()) => window.close_dialog(cx),
                    Err(why) => this.fail((Field::Name, why.to_string()), window, cx),
                }
            });
        })
        .detach();
    }

    fn field(
        &self,
        (name, id, which): (&'static str, &'static str, Field),
        input: &Entity<InputState>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let why = self.problem.as_ref().filter(|it| it.0 == which);
        let why = why.map(|it| it.1.clone());
        let said = match &why {
            Some(why) => format!("{name}, {why}"),
            None => name.into(),
        };
        let is_focused = input.focus_handle(cx).is_focused(window);
        let input = Input::new(input).id(id).aria_label(said);
        let input = input.disabled(self.is_busy);
        let input = match why.is_some() {
            true => wrong(input, is_focused, cx).into_any_element(),
            false => input.into_any_element(),
        };
        v_flex()
            .gap_1()
            .child(label(name))
            .child(input)
            // Room for it, so nothing moves.
            .child(div().min_h_5().children(why.map(|it| problem(it, cx))))
            .into_any_element()
    }
}

fn label(name: &'static str) -> impl IntoElement {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(name)
}

impl Render for SpaceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_new = self.old.is_none();
        let name = self.field(("Name", "space-name", Field::Name), &self.name, window, cx);
        let key = is_new.then(|| {
            self.field(
                ("Key, in the address of every page", "space-key", Field::Key),
                &self.key,
                window,
                cx,
            )
        });
        let about = v_flex().gap_1().child(label("Description")).child(
            Textarea::new(&self.about)
                .aria_label("Description")
                .disabled(self.is_busy),
        );
        let access = is_new.then(|| {
            let radios = [
                ("as-usual", "Everyone who gets into new spaces on this site"),
                ("only-me", "Only you, until you add others"),
            ];
            let radios = radios.map(|(id, label)| Radio::new(id).label(label));
            let choice = RadioGroup::vertical("space-access")
                .disabled(self.is_busy)
                .children(radios)
                .selected_index(Some(usize::from(self.private)))
                .on_change(cx.listener(|this, at: &usize, _, cx| {
                    this.private = *at == 1;
                    cx.notify();
                }));
            v_flex()
                .gap_1()
                .child(label("Who can use it"))
                .child(choice)
        });
        let cancel = Button::new("cancel-space")
            .ghost()
            .label("Cancel")
            .disabled(self.is_busy)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.may_leave(window, cx) {
                    window.close_dialog(cx);
                }
            }));
        let save = Button::new("save-space")
            .primary()
            .label(if is_new { "Create" } else { "Save" })
            .disabled(self.is_busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        v_flex()
            .gap_2()
            .child(name)
            .children(key)
            .child(about)
            .children(access)
            .child(
                h_flex()
                    .pt_2()
                    .justify_end()
                    .gap_2()
                    .child(cancel)
                    .child(save),
            )
    }
}

impl Shell {
    pub(crate) fn create_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        SpaceForm::open(None, (NewSpace::default(), None), window, cx);
    }

    /// The same form for one that Confluence refused, such as for its key.
    pub(super) fn change_new_space(
        &mut self,
        edit: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.wiki.copy.read(|store| store.edit(edit));
        match read.ok().flatten().flatten() {
            Some(it) if matches!(it.state, WikiState::Refused(_)) => {
                SpaceForm::open(None, (filled_in(&it), Some(edit)), window, cx);
            }
            _ => self.say(NotNow::NotRefused.to_string(), cx),
        }
    }

    pub(super) fn change_space_details(
        &mut self,
        space: Space,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        SpaceForm::open(Some(space), (NewSpace::default(), None), window, cx);
    }

    /// A new space is in the queue.
    fn space_starts(
        &mut self,
        id: u64,
        name: SharedString,
        again: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        let said = match self.is_offline() {
            true => format!("{name} is made when there is a connection"),
            false => format!("Making {name}. It opens when Confluence has it"),
        };
        self.say(said, cx);
        let here = self.screens.here.clone();
        self.wiki.coming.insert(id, Coming { name, here });
        // It is the same edit, and a second refusal has to be said too. That can be there already.
        if let Some(edit) = again {
            self.wiki.told.remove(&edit);
            self.tell_refused(cx);
        }
        self.send_wiki_edits(cx);
    }

    /// Confluence made something. A space opens when the person who made it is still in the same
    /// place and not busy with something, and otherwise a message has the way to it.
    pub(super) fn space_is_made(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        let Some(it) = self.wiki.coming.remove(&was) else {
            return;
        };
        self.wiki.fresh.insert(id);
        let (shell, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let has_dialog = window.has_active_dialog(cx);
                shell.update(cx, |shell, cx| {
                    let pages = shell.shown_pages().into_iter().flatten();
                    // In the page itself, or in a comment on it.
                    let is_writing = pages.into_iter().any(|it| {
                        let page = it.read(cx);
                        let halves = shell.wiki.halves.read(cx);
                        page.editor.is_some() || !halves.places(page.id).is_empty()
                    });
                    if shell.screens.here == it.here && !has_dialog && !is_writing {
                        return shell.go(overview(id), window, cx);
                    }
                    struct Made;
                    let shown = cx.weak_entity();
                    let said = Notification::success(format!("{} is there now", it.name));
                    let said = said.id1::<Made>(id).action(move |_, _, cx| {
                        let shell = shown.clone();
                        Button::new("open-made-space")
                            .small()
                            .label("Open")
                            .on_click(cx.listener(move |note, _, window, cx| {
                                note.dismiss(window, cx);
                                let open = move |shell: &mut Shell,
                                                 window: &mut Window,
                                                 cx: &mut Context<Shell>| {
                                    shell.go(overview(id), window, cx);
                                };
                                with_shell(&shell, open, window, cx);
                            }))
                    });
                    shell.notify(said, cx);
                })
            });
        });
    }
}

/// The dialog that asks for the key before a space goes for good.
pub(super) struct DeleteSpace {
    shell: WeakEntity<Shell>,
    space: Space,
    typed: Entity<InputState>,
    _typing: Subscription,
}

impl DeleteSpace {
    pub fn open(space: Space, window: &mut Window, cx: &mut Context<Shell>) {
        let shell = cx.weak_entity();
        let title = SharedString::from(format!("Delete {}?", space.name));
        let view = cx.new(|cx: &mut Context<DeleteSpace>| {
            let typed = cx.new(|cx| InputState::new(window, cx));
            let typing = cx.subscribe_in(
                &typed,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.delete(window, cx),
                    _ => {}
                },
            );
            DeleteSpace {
                shell,
                space,
                typed,
                _typing: typing,
            }
        });
        let first: FocusHandle = view.read(cx).typed.focus_handle(cx);
        super::pick::dialog(title, 480., view, window, cx);
        window.defer(cx, move |window, cx| first.focus(window, cx));
    }

    fn is_sure(&self, cx: &App) -> bool {
        let typed = self.typed.read(cx).value();
        typed.trim().eq_ignore_ascii_case(&self.space.key)
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_sure(cx) {
            return;
        }
        window.close_dialog(cx);
        let (id, name) = (self.space.id, self.space.name.clone());
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.delete_space(id, name, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }
}

impl Render for DeleteSpace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let key = &self.space.key;
        let text = "Everything in it goes too: pages, blog posts, files, comments and drafts, also \
                    of others. Jirst can't bring it back. To only put it out of sight, archive it.";
        let ask = format!("Type the key {key} to delete it");
        let cancel = Button::new("cancel-delete-space")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        let delete = Button::new("delete-space-now")
            .danger()
            .label("Delete for good")
            .disabled(!self.is_sure(cx))
            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)));
        v_flex()
            .gap_3()
            .text_sm()
            .child(text)
            .child(
                v_flex()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(ask.clone()))
                    .child(
                        Input::new(&self.typed)
                            .id("space-key-again")
                            .aria_label(ask),
                    ),
            )
            .child(h_flex().justify_end().gap_2().child(cancel).child(delete))
    }
}
