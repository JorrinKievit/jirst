//! What someone wants to hear about, and what the desktop shows of it.

use chrono::{DateTime, Days, Local, NaiveTime, TimeDelta, Utc};
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role, SharedString,
    Subscription, SystemNotification, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        list::List,
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    notices::{Wish, Wishes},
    store::Store,
};
use serde_json::Value;

use crate::{
    desktop,
    fields::choice::{Look, Pick},
    reports::source::Choosing,
    settings::group,
    shell::Shell,
    theme::ActiveRoles,
    ui::{Hint, if_long, name, web_link},
};

/// The setting with the time until which the desktop stays quiet.
const PAUSED: &str = "app.notifications_paused";

/// Until when there are no messages on the desktop, if they are paused.
pub fn paused_until(store: &Store, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let until = store.setting(PAUSED).ok()??;
    let until = DateTime::parse_from_rfc3339(&until).ok()?.to_utc();
    Some(until).filter(|until| *until > now)
}

struct Kind {
    name: &'static str,
    /// These can go to the desktop.
    is_direct: bool,
    of: fn(&mut Wishes) -> &mut Wish,
}

const KINDS: [Kind; 7] = [
    Kind {
        name: "Work assigned to you",
        is_direct: true,
        of: |wishes| &mut wishes.assigned,
    },
    Kind {
        name: "Mentions of you",
        is_direct: true,
        of: |wishes| &mut wishes.mentioned,
    },
    Kind {
        name: "Comments",
        is_direct: true,
        of: |wishes| &mut wishes.commented,
    },
    Kind {
        name: "Status changes",
        is_direct: false,
        of: |wishes| &mut wishes.status,
    },
    Kind {
        name: "New attachments",
        is_direct: false,
        of: |wishes| &mut wishes.attached,
    },
    Kind {
        name: "Your work given to someone else",
        is_direct: false,
        of: |wishes| &mut wishes.unassigned,
    },
    Kind {
        name: "Other changes",
        is_direct: false,
        of: |wishes| &mut wishes.changed,
    },
];

fn words(wish: Wish) -> &'static str {
    match wish {
        Wish::ListAndDesktop => "List and desktop",
        Wish::List => "Only in the list",
        Wish::Nothing => "Not at all",
    }
}

/// What the button says while the choices are for every space without its own.
const EVERY: &str = "All spaces";

pub struct NotificationSettings {
    shell: WeakEntity<Shell>,
    /// The space that the choices are for, by its id. `None` for all that have none of their own.
    space: Option<String>,
    /// The list of spaces, while it is open.
    choosing: Option<Choosing>,
    space_button: FocusHandle,
    _following: Subscription,
}

impl NotificationSettings {
    fn set_wishes(&self, change: impl FnOnce(&mut Wishes), cx: &mut Context<Self>) {
        let saved = self.shell.update(cx, |shell, _| {
            shell.with_store(|store| {
                let mut wishes = store.wishes()?;
                change(&mut wishes);
                store.set_wishes(&wishes)
            })
        });
        if let Ok(Some(Err(error))) = saved {
            let text = format!("Jirst couldn't save this: {error}");
            let _ = self.shell.update(cx, |shell, cx| shell.say(text, cx));
        }
        cx.notify();
    }

    /// The space that is chosen, with its name.
    fn chosen(&self, cx: &App) -> Option<(String, SharedString)> {
        let shell = self.shell.upgrade()?;
        let id = self.space.as_ref()?;
        let mut all = shell.read(cx).copied_spaces();
        let space = all.find(|it| it.id == *id)?;
        Some((id.clone(), space.name.clone().into()))
    }

    fn list_spaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        let own = shell.with_store(|store| store.wishes().unwrap_or_default().spaces);
        let own = own.unwrap_or_default();
        let mut all: Vec<Pick> = shell
            .copied_spaces()
            .map(|it| {
                let mut space = Pick::new(it.id.clone(), it.name.clone(), it.json.clone());
                space.look = Look::Space;
                space.detail = own.contains_key(&it.id).then(|| "Own choices".into());
                space
            })
            .collect();
        all.sort_by_key(|it| (it.detail.is_none(), it.name.to_lowercase()));
        all.insert(0, Pick::new("", EVERY, Value::Null));
        let now = self.space.clone().unwrap_or_default();
        self.choosing = Some(Choosing::new(all, &[], &now, Self::chose, window, cx));
        cx.notify();
    }

    fn chose(&mut self, space: Option<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = None;
        self.space_button.focus(window, cx);
        if let Some(space) = space {
            self.space = Some(space.id).filter(|id| !id.is_empty());
        }
        cx.notify();
    }

    /// Goes on at once without a time.
    fn pause(&self, until: Option<DateTime<Utc>>, cx: &mut Context<Self>) {
        let until = until.map(|it| it.to_rfc3339()).unwrap_or_default();
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.set(PAUSED, &until, cx));
        cx.notify();
    }

    fn kind(
        &self,
        kind: &'static Kind,
        wishes: &Wishes,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let space = self.chosen(cx);
        let id = space.as_ref().map(|it| it.0.clone());
        let now = *(kind.of)(&mut wishes.in_space(id.as_deref()).clone());
        let about = match &space {
            Some((_, space)) => format!("{} in {space}", kind.name),
            None => kind.name.into(),
        };
        let this = cx.weak_entity();
        let choice = Button::new(kind.name)
            .ghost()
            .small()
            .accessibility_label(format!("{about}: {}", words(now)))
            .child(words(now))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                let all = [Wish::ListAndDesktop, Wish::List, Wish::Nothing];
                let all = all.into_iter().skip(usize::from(!kind.is_direct));
                all.fold(menu, |menu, wish| {
                    let (this, id) = (this.clone(), id.clone());
                    let item = PopupMenuItem::new(words(wish)).checked(wish == now);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.set_wishes(
                                |wishes| match &id {
                                    None => *(kind.of)(wishes) = wish,
                                    Some(id) => *(kind.of)(wishes.own(id)) = wish,
                                },
                                cx,
                            );
                        });
                    }))
                })
            });
        h_flex()
            .h_7()
            .justify_between()
            .gap_4()
            .child(kind.name)
            // Its text lines up with the edge.
            .child(div().mr(px(-8.)).flex_shrink_0().child(choice))
    }

    /// Which spaces the choices below it are for.
    fn space(&self, wishes: &Wishes, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let space = self.chosen(cx);
        let text = space.as_ref().map_or(EVERY.into(), |it| it.1.clone());
        let button = Button::new("wishes-space")
            .small()
            .track_focus(&self.space_button)
            .accessibility_label(format!("Choices for: {text}"))
            .max_w(px(220.))
            .child(div().min_w_0().truncate().child(text.clone()))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .hint(if_long(&text));
        let list = Popover::new("wishes-spaces")
            .p_0()
            .open(self.choosing.is_some())
            .on_open_change(cx.listener(|this, open: &bool, window, cx| match open {
                true => this.list_spaces(window, cx),
                false => this.chose(None, window, cx),
            }))
            .trigger(button);
        let list = match self.choosing.as_ref().map(|it| it.list.clone()) {
            None => list,
            Some(all) => list
                .track_focus(&all.focus_handle(cx))
                .content(move |_, _, _| {
                    let all = List::new(&all).search_placeholder("Search spaces");
                    all.w(px(320.)).max_h(px(320.)).p_1()
                }),
        };
        let muted = cx.roles().text_muted;
        let about = |text: &'static str| {
            let line = div().text_xs().text_color(muted).child(text);
            line.into_any_element()
        };
        let state = space.map(|(id, _)| match wishes.spaces.contains_key(&id) {
            true => Button::new("wishes-reset")
                .link()
                .small()
                .label("Use the choices of all spaces")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_wishes(|wishes| drop(wishes.spaces.remove(&id)), cx);
                    // The link goes.
                    this.space_button.focus(window, cx);
                }))
                .into_any_element(),
            false => about("Same as all spaces until you change one"),
        });
        let state = state.unwrap_or_else(|| about("For every space without its own choices"));
        // The rows below stay in their place.
        v_flex()
            .items_start()
            .child(list)
            .child(h_flex().h_7().child(state))
    }

    fn desktop(&self, wishes: &Wishes, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shell = self.shell.upgrade();
        let paused = shell.and_then(|shell| {
            let shell = shell.read(cx);
            shell.with_store(|store| paused_until(store, Utc::now()))?
        });
        let details = Switch::new("details")
            .label("Show details on the desktop")
            .checked(wishes.details)
            .on_change(cx.listener(|this, is_on: &bool, _, cx| {
                let is_on = *is_on;
                this.set_wishes(|wishes| wishes.details = is_on, cx);
            }));
        let note = "Without them, a message only says something like \"New mention\".";
        let note = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(note);
        let pause = match paused {
            Some(until) => {
                let until = until.with_timezone(&Local);
                let is_today = until.date_naive() == Local::now().date_naive();
                let day = if is_today { "" } else { " tomorrow" };
                let text =
                    SharedString::from(format!("Paused until {}{day}", until.format("%H:%M")));
                let resume = Button::new("resume")
                    .link()
                    .small()
                    .label("Resume")
                    .accessibility_label("Resume messages on the desktop")
                    .on_click(cx.listener(|this, _, _, cx| this.pause(None, cx)));
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .id("paused")
                            .role(Role::Status)
                            .aria_label(text.clone())
                            .child(text)
                            .test_support(),
                    )
                    .child(resume)
                    .into_any_element()
            }
            None => {
                let button =
                    |id, label, name: &'static str, until: fn() -> Option<DateTime<Utc>>| {
                        Button::new(id)
                            .small()
                            .label(label)
                            .accessibility_label(name)
                            .on_click(cx.listener(move |this, _, _, cx| this.pause(until(), cx)))
                    };
                h_flex()
                    .gap_2()
                    .child("Pause")
                    .child(button(
                        "pause-hour",
                        "For an hour",
                        "Pause for an hour",
                        || Some(Utc::now() + TimeDelta::hours(1)),
                    ))
                    .child(button(
                        "pause-tomorrow",
                        "Until tomorrow, 09:00",
                        "Pause until tomorrow, 09:00",
                        tomorrow,
                    ))
                    .into_any_element()
            }
        };
        let test = Button::new("test-message")
            .small()
            .label("Send a test message")
            .on_click(|_, _, cx| {
                cx.show_system_notification(SystemNotification {
                    tag: desktop::TEST.into(),
                    title: "This is a test".into(),
                    body: "Jirst tells you about your work like this.".into(),
                    actions: Vec::new(),
                });
            });
        group("On the desktop", cx)
            .child(v_flex().gap_1().child(details).child(note))
            .child(pause)
            .child(h_flex().child(test))
    }

    /// Jira's own emails go on, whatever is chosen here.
    fn emails(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let shell = self.shell.upgrade()?;
        let site = &shell.read(cx).session().credentials.site;
        let url = format!("{site}/jira/settings/personal/notifications");
        Some(h_flex().child(web_link("jiras-emails", "Emails from Jira", url)))
    }

    fn muted(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let muted = shell.with_store(|store| store.muted().unwrap_or_default())?;
        let muted = muted.into_iter().filter_map(|id| shell.item(id));
        let rows: Vec<_> = muted
            .map(|item| {
                let id = item.id;
                let summary = item.fields["summary"].as_str().unwrap_or_default();
                let unmute = Button::new(("unmute", id))
                    .link()
                    .small()
                    .label("Unmute")
                    .accessibility_label(format!("Unmute {}", item.key))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this
                            .shell
                            .update(cx, |shell, cx| shell.set_muted(id, false, cx));
                        cx.notify();
                    }));
                h_flex()
                    .id(("muted", id))
                    .h_7()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.roles().text_muted)
                            .child(item.key.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name("summary", summary.to_string())),
                    )
                    .child(unmute)
            })
            .collect();
        (!rows.is_empty()).then(|| {
            let rows = v_flex()
                .id("muted-items")
                // Half a row at the end shows that there is more.
                .max_h(px(126.))
                .overflow_y_scroll()
                .children(rows);
            group("Muted work items", cx).child(rows)
        })
    }
}

/// When people start again. An hour that doesn't exist, because the clock changes, is skipped.
fn tomorrow() -> Option<DateTime<Utc>> {
    let day = Local::now().date_naive().checked_add_days(Days::new(1))?;
    let at = day.and_time(NaiveTime::from_hms_opt(9, 0, 0)?);
    Some(at.and_local_timezone(Local).earliest()?.to_utc())
}

impl Render for NotificationSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.upgrade();
        let wishes = shell.and_then(|shell| {
            shell
                .read(cx)
                .with_store(|store| store.wishes().unwrap_or_default())
        });
        let wishes = wishes.unwrap_or_default();
        let kinds: Vec<_> = KINDS
            .iter()
            .map(|kind| self.kind(kind, &wishes, cx).into_any_element())
            .collect();
        let rows = v_flex().gap_1().children(kinds);
        v_flex()
            .pt_2()
            .gap_6()
            .text_sm()
            .child(
                group("What you hear about", cx)
                    .child(self.space(&wishes, cx))
                    .child(rows),
            )
            .child(self.desktop(&wishes, cx))
            .children(self.muted(cx))
            .children(self.emails(cx))
    }
}

impl Shell {
    pub(crate) fn open_notification_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.entity();
        let settings: Entity<NotificationSettings> = cx.new(|cx| NotificationSettings {
            shell: shell.downgrade(),
            space: None,
            choosing: None,
            space_button: cx.focus_handle(),
            _following: cx.observe(&shell, |_, _, cx| cx.notify()),
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Notification settings")
                .entrance(DialogEntrance::None)
                .w(px(440.))
                .child(settings.clone())
        });
    }
}
