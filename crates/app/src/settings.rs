//! What someone chooses for themselves, in Jira and in Jirst.

#[cfg(test)]
mod tests;

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, Render, Role, SharedString, Subscription,
    WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        radio::{Radio, RadioGroup},
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{api::ApiError, ask::Questions};

use crate::{
    edit::why,
    message::Notification,
    shell::{Shell, Status},
    theme::{ActiveRoles, Appearance},
    ui::{problem, section, web_link},
    updates,
    wallboard::Choices,
    window_tabs::TabPlace,
};

/// The setting with [`Appearance::word`].
pub const APPEARANCE: &str = "app.appearance";
const OFFLINE: &str = "Needs a connection";

/// What Jira says about a setting.
#[derive(Clone, PartialEq)]
enum Answer {
    /// Not yet.
    Asking,
    /// `None` when nobody chose it.
    Is(Option<bool>),
    Failed(SharedString),
}

/// A switch that Jira keeps.
struct InJira {
    key: &'static str,
    name: &'static str,
    /// Jira has the opposite of the switch.
    is_opposite: bool,
    answer: Answer,
    is_saving: bool,
    /// What the switch says while it is saved. Someone can change their mind meanwhile.
    wanted: Rc<Cell<bool>>,
    /// How often someone changed it here.
    changes: usize,
    /// Why Jira didn't take the last change.
    problem: Option<SharedString>,
}

impl InJira {
    fn new(key: &'static str, name: &'static str, is_opposite: bool) -> InJira {
        InJira {
            key,
            name,
            is_opposite,
            answer: Answer::Asking,
            is_saving: false,
            wanted: Rc::default(),
            changes: 0,
            problem: None,
        }
    }
}

/// The parts of the dialog, from top to bottom. A feature adds a line, and keeps its part in its own
/// file.
const SECTIONS: &[fn(&Settings, &mut Context<Settings>) -> AnyElement] =
    &[Settings::of_jira, Settings::of_jirst, Settings::of_updates];

pub struct Settings {
    pub(crate) shell: WeakEntity<Shell>,
    questions: Option<Arc<dyn Questions>>,
    in_jira: [InJira; 2],
    is_offline: bool,
    _following: Subscription,
}

impl Settings {
    fn new(
        shell: &Entity<Shell>,
        is_offline: bool,
        questions: Option<Arc<dyn Questions>>,
        cx: &mut Context<Self>,
    ) -> Settings {
        let following = cx.observe(shell, |this, shell, cx| {
            let is_offline = shell.read(cx).status == Status::Offline;
            if this.is_offline != is_offline {
                this.is_offline = is_offline;
                if !is_offline {
                    this.ask(cx);
                }
            }
            cx.notify();
        });
        let watch = "Watch what I create or comment on";
        let mut settings = Settings {
            shell: shell.downgrade(),
            questions,
            in_jira: [
                InJira::new("user.autowatch.disabled", watch, true),
                InJira::new(
                    "user.notify.own.changes",
                    "Email me about my own changes",
                    false,
                ),
            ],
            is_offline,
            _following: following,
        };
        settings.ask(cx);
        settings
    }

    /// Asks Jira for both.
    fn ask(&mut self, cx: &mut Context<Self>) {
        for at in 0..self.in_jira.len() {
            let setting = &mut self.in_jira[at];
            if setting.is_saving {
                continue;
            }
            if let Answer::Failed(_) = setting.answer {
                setting.answer = Answer::Asking;
            }
            let (key, changes) = (setting.key, setting.changes);
            let questions = self.questions.clone();
            let asking = cx
                .background_spawn(async move { questions.ok_or(ApiError::Offline)?.setting(key) });
            cx.spawn(async move |this, cx| {
                let answer = asking.await;
                let _ = this.update(cx, |this, cx| {
                    let setting = &mut this.in_jira[at];
                    // Someone can have changed it since then.
                    if setting.changes != changes {
                        return;
                    }
                    setting.answer = match answer {
                        Ok(value) => {
                            let is_on = value.map(|value| (value == "true") != setting.is_opposite);
                            Answer::Is(is_on)
                        }
                        Err(ApiError::Offline) => Answer::Failed(OFFLINE.into()),
                        Err(error) => Answer::Failed(why(&error).into()),
                    };
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn switch(&mut self, at: usize, is_on: bool, cx: &mut Context<Self>) {
        let setting = &mut self.in_jira[at];
        let before = std::mem::replace(&mut setting.answer, Answer::Is(Some(is_on)));
        setting.wanted.set(is_on);
        setting.changes += 1;
        setting.problem = None;
        cx.notify();
        if std::mem::replace(&mut setting.is_saving, true) {
            return;
        }
        let mut in_jira = match before {
            Answer::Is(value) => value,
            _ => None,
        };
        let wanted = setting.wanted.clone();
        let (key, name, is_opposite) = (setting.key, setting.name, setting.is_opposite);
        let questions = self.questions.clone();
        let shell = self.shell.clone();
        // It goes on when someone closes the dialog.
        cx.spawn(async move |this, cx| {
            let reason = loop {
                let sent = wanted.get();
                let questions = questions.clone();
                let saving = cx.background_spawn(async move {
                    let questions = questions.ok_or(ApiError::Offline)?;
                    questions.set_setting(key, &(sent != is_opposite).to_string())
                });
                let reason = match saving.await {
                    Ok(()) => {
                        in_jira = Some(sent);
                        None
                    }
                    Err(ApiError::Offline) => Some("Jira can't be reached".to_string()),
                    Err(error) => Some(why(&error)),
                };
                if in_jira == Some(wanted.get()) {
                    break None;
                }
                if wanted.get() == sent {
                    break reason;
                }
            };
            let shown = this.update(cx, |this, cx| {
                let setting = &mut this.in_jira[at];
                setting.is_saving = false;
                if let Some(reason) = &reason {
                    setting.answer = Answer::Is(in_jira);
                    setting.problem = Some(format!("Not changed: {reason}").into());
                }
                cx.notify();
            });
            if let (Err(_), Some(reason)) = (shown, reason) {
                let text = format!("\"{name}\" wasn't changed: {reason}");
                let _ = shell.update(cx, |shell, cx| {
                    shell.notify(Notification::error(text), cx);
                });
            }
        })
        .detach();
    }

    fn in_jira(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let setting = &self.in_jira[at];
        let note: Option<SharedString> = match &setting.answer {
            _ if self.is_offline => Some(OFFLINE.into()),
            Answer::Asking => Some("Asking Jira…".into()),
            Answer::Failed(reason) => Some(reason.clone()),
            Answer::Is(None) => Some("Your site decides".into()),
            Answer::Is(Some(_)) => None,
        };
        let can_retry = matches!(setting.answer, Answer::Failed(_)) && !self.is_offline;
        let label = match &note {
            Some(note) => format!("{}, {note}", setting.name),
            None => setting.name.into(),
        };
        let switch = match setting.answer {
            Answer::Is(is_on) => Switch::new(setting.key)
                .label(setting.name)
                .accessibility_label(label)
                .checked(is_on == Some(true))
                .disabled(self.is_offline)
                .on_change(cx.listener(move |this, is_on: &bool, _, cx| {
                    this.switch(at, *is_on, cx);
                }))
                .into_any_element(),
            // As big as the switch, but neither on nor off, because Jirst doesn't know yet.
            _ => h_flex()
                .id(setting.key)
                .role(Role::Status)
                .aria_label(label)
                .test_support()
                .gap_2()
                .text_color(cx.roles().text_muted)
                .child(
                    div()
                        .w(px(36.))
                        .h(px(20.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(cx.roles().raised_hover),
                )
                .child(setting.name)
                .into_any_element(),
        };
        let retry = can_retry.then(|| {
            Button::new(SharedString::from(format!("retry-{}", setting.key)))
                .link()
                .xsmall()
                .label("Try again")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ask(cx);
                    cx.notify();
                }))
        });
        let note = note.map(|note| {
            div()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(note)
        });
        // The note is beside it, so nothing moves when Jira answers.
        let line = h_flex()
            .flex_wrap()
            .gap_x_3()
            .child(switch)
            .children(note)
            .children(retry);
        v_flex()
            .gap_1()
            .child(line)
            .children(setting.problem.clone().map(|text| {
                div()
                    .id("problem")
                    .role(Role::Alert)
                    .aria_label(text.clone())
                    .child(problem(text, cx))
                    .test_support()
            }))
    }
}

/// Settings that belong together, below their heading.
pub(crate) fn group(title: &'static str, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    v_flex()
        .id(title)
        .role(Role::Group)
        .aria_label(title)
        .gap_3()
        .child(section(title, cx))
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sections = SECTIONS.iter().map(|section| section(self, cx));
        let sections: Vec<_> = sections.collect();
        let confluence = self.of_confluence(cx);
        let all = sections.into_iter().chain(confluence);
        v_flex().pt_2().gap_6().text_sm().children(all)
    }
}

impl Settings {
    fn of_jira(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.shell.upgrade();
        let shell = shell.as_ref().map(|shell| shell.read(cx));
        let site = shell.map(|it| it.session().credentials.site.to_string());
        let site = site.unwrap_or_default();
        let link = |id: &'static str, page: &str, text: &'static str| {
            let url = format!("{site}/jira/settings/personal/{page}");
            web_link(id, text, url)
        };
        let links = h_flex()
            .flex_wrap()
            .gap_x_4()
            .gap_y_1()
            .child(link(
                "language",
                "general",
                "Language and time zone in Jira",
            ))
            .child(link("emails", "notifications", "Other emails in Jira"));
        group("Jira", cx)
            .child(self.in_jira(0, cx))
            .child(self.in_jira(1, cx))
            .child(links)
            .into_any_element()
    }

    fn of_jirst(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.shell.upgrade();
        let has_shortcuts = shell.is_some_and(|it| it.read(cx).has_shortcuts);
        let now = Appearance::of(cx);
        let appearance = RadioGroup::horizontal("appearance")
            .children(Appearance::ALL.map(|it| Radio::new(it.word()).label(it.name())))
            .selected_index(Appearance::ALL.iter().position(|it| *it == now))
            .on_change(cx.listener(|this, at: &usize, window, cx| {
                let chosen = Appearance::ALL[*at];
                chosen.choose(window, cx);
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.set(APPEARANCE, chosen.word(), cx);
                });
            }));
        let copy = self.shell.upgrade().map(|it| it.read(cx).copy.clone());
        let on_wall = copy.and_then(|copy| Choices::load(&copy).appearance());
        let walls = [
            ("wall-same", "Same as Jirst", None),
            ("wall-light", "Light", Some(Appearance::Light)),
            ("wall-dark", "Dark", Some(Appearance::Dark)),
        ];
        let wallboards = RadioGroup::horizontal("wallboards")
            .children(walls.map(|(id, name, _)| Radio::new(id).label(name)))
            .selected_index(walls.iter().position(|(.., it)| *it == on_wall))
            .on_change(cx.listener(move |this, at: &usize, _, cx| {
                let theme = walls[*at].2.map(|it| it.word().to_string());
                let _ = this.shell.update(cx, |shell, cx| {
                    let choices = Choices::load(&shell.copy);
                    shell.save_wallboard(&Choices { theme, ..choices }, cx);
                });
            }));
        let use_shortcuts = Switch::new("shortcuts-on")
            .label("Use keyboard shortcuts")
            .checked(has_shortcuts)
            .on_change(cx.listener(|this, is_on: &bool, _, cx| {
                let _ = this
                    .shell
                    .update(cx, |shell, cx| shell.use_shortcuts(*is_on, cx));
            }));
        let see_all = Button::new("see-shortcuts")
            .link()
            .small()
            .label("See all")
            .accessibility_label("See all keyboard shortcuts")
            .on_click(cx.listener(|this, _, window, cx| {
                window.close_dialog(cx);
                let shell = this.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.show_shortcuts(window, cx));
                });
            }));
        let notifications = Button::new("choose-notifications")
            .link()
            .small()
            .label("Notification settings")
            .on_click(cx.listener(|this, _, window, cx| {
                window.close_dialog(cx);
                let shell = this.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.open_notification_settings(window, cx);
                    });
                });
            }));
        let place = shell_place(&self.shell, cx);
        let tabs = RadioGroup::vertical("tab-place")
            .children(TabPlace::ALL.map(|it| Radio::new(it.word()).label(it.name())))
            .selected_index(TabPlace::ALL.iter().position(|it| *it == place))
            .on_change(cx.listener(|this, at: &usize, _, cx| {
                let place = TabPlace::ALL[*at];
                let _ = this.shell.update(cx, |shell, cx| shell.put_tabs(place, cx));
            }));
        group("Jirst on this computer", cx)
            .child(
                v_flex()
                    .id("appearance-group")
                    .role(Role::Group)
                    .aria_label("Appearance")
                    .gap_2()
                    .child("Appearance")
                    .child(appearance),
            )
            .child(
                v_flex()
                    .id("tab-place-group")
                    .role(Role::Group)
                    .aria_label("Tabs")
                    .gap_2()
                    .child("Tabs")
                    .child(tabs),
            )
            .child(
                v_flex()
                    .id("wallboards-group")
                    .role(Role::Group)
                    .aria_label("Appearance of wallboards")
                    .gap_2()
                    .child("Appearance of wallboards")
                    .child(wallboards),
            )
            .child(h_flex().pt_2().gap_3().child(use_shortcuts).child(see_all))
            .child(h_flex().child(notifications))
            .into_any_element()
    }
}

fn shell_place(shell: &WeakEntity<Shell>, cx: &App) -> TabPlace {
    let shell = shell.upgrade();
    shell.map_or_else(TabPlace::default, |it| it.read(cx).tab_place())
}

impl Settings {
    fn of_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        updates::settings(self.shell.clone(), cx)
    }
}

impl Shell {
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_offline = self.status == Status::Offline;
        let (shell, questions) = (cx.entity(), self.editing.questions.clone());
        let settings = cx.new(|cx| Settings::new(&shell, is_offline, questions, cx));
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Personal settings")
                .entrance(DialogEntrance::None)
                .w(px(440.))
                .child(settings.clone())
        });
    }
}
