//! What someone wants to hear about, and what the desktop shows of it.

use chrono::{DateTime, Days, Local, NaiveTime, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role,
    SharedString, Subscription, SystemNotification, WeakEntity, Window,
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
        radio::{Radio, RadioGroup},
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
    wiki::notices::Wishes as PageWishes,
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
    wiki::{copy::WikiCopy, side::Side},
};

/// The setting with the time until which the desktop stays quiet.
const PAUSED: &str = "app.notifications_paused";

/// Until when there are no messages on the desktop, if they are paused.
pub fn paused_until(store: &Store, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let until = store.setting(PAUSED).ok()??;
    let until = DateTime::parse_from_rfc3339(&until).ok()?.to_utc();
    Some(until).filter(|until| *until > now)
}

struct Kind<W: 'static> {
    name: &'static str,
    /// These can go to the desktop.
    is_direct: bool,
    of: fn(&mut W) -> &mut Wish,
}

const PAGE_KINDS: [Kind<PageWishes>; 8] = [
    Kind {
        name: "Mentions of you",
        is_direct: true,
        of: |wishes| &mut wishes.mentioned,
    },
    Kind {
        name: "Replies to you",
        is_direct: true,
        of: |wishes| &mut wishes.replied,
    },
    Kind {
        name: "Comments",
        is_direct: true,
        of: |wishes| &mut wishes.commented,
    },
    Kind {
        name: "Action items for you",
        is_direct: true,
        of: |wishes| &mut wishes.task,
    },
    Kind {
        name: "Your comments resolved",
        is_direct: true,
        of: |wishes| &mut wishes.resolved,
    },
    Kind {
        name: "Changes to pages",
        is_direct: false,
        of: |wishes| &mut wishes.changed,
    },
    Kind {
        name: "New pages in spaces you watch",
        is_direct: false,
        of: |wishes| &mut wishes.posted,
    },
    Kind {
        name: "Likes",
        is_direct: false,
        of: |wishes| &mut wishes.liked,
    },
];

const KINDS: [Kind<Wishes>; 8] = [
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
        name: "Agents you started",
        is_direct: true,
        of: |wishes| &mut wishes.agents,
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
    /// Whose choices these are.
    side: Side,
    has_confluence: bool,
    pages: WikiCopy,
    /// What someone chose for pages. `None` while there is no copy that can be read.
    page_wishes: Option<PageWishes>,
    /// The copy is taking them. Those that change meanwhile go after that.
    is_saving: bool,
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

    fn set_page_wishes(&mut self, change: impl FnOnce(&mut PageWishes), cx: &mut Context<Self>) {
        if let Some(wishes) = &mut self.page_wishes {
            change(wishes);
            self.save_page_wishes(cx);
        }
        cx.notify();
    }

    /// Sync can be writing the copy, so this waits for it. It goes on when the dialog closes.
    fn save_page_wishes(&mut self, cx: &mut Context<Self>) {
        let Some(wishes) = self.page_wishes.clone().filter(|_| !self.is_saving) else {
            return;
        };
        self.is_saving = true;
        let going = wishes.clone();
        let saving = self.pages.write(move |store| store.set_wishes(&going), cx);
        // It holds this, so what someone changes last is saved too.
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let saved = saving.await;
            this.update(cx, |this, cx| {
                this.is_saving = false;
                let why = match saved {
                    Some(Ok(())) if this.page_wishes.as_ref() == Some(&wishes) => return,
                    Some(Ok(())) => return this.save_page_wishes(cx),
                    Some(Err(error)) => error.to_string(),
                    None => "there is no copy of Confluence now".into(),
                };
                // The choices that are on the screen have to be those that count.
                this.read_page_wishes();
                cx.notify();
                let text = format!("Jirst couldn't save this: {why}");
                let _ = this.shell.update(cx, |shell, cx| shell.say(text, cx));
            });
        })
        .detach();
    }

    fn read_page_wishes(&mut self) {
        self.page_wishes = self.pages.read(|store| store.wishes()).ok().flatten();
    }

    fn show_side(&mut self, side: Side, cx: &mut Context<Self>) {
        (self.side, self.space, self.choosing) = (side, None, None);
        cx.notify();
    }

    /// The id of the chosen space of Confluence.
    fn page_space(&self) -> Option<u64> {
        self.space.as_ref()?.parse().ok()
    }

    /// The space that is chosen, with its name.
    fn chosen(&self, cx: &App) -> Option<(String, SharedString)> {
        if self.side == Side::Confluence {
            let id = self.page_space()?;
            let space = self.pages.read(|store| store.space(id)).ok().flatten();
            // `leave_gone_space` is for one that is gone. This one couldn't be read.
            let name = space
                .flatten()
                .map_or("One space".into(), |it| it.name.into());
            return Some((id.to_string(), name));
        }
        let shell = self.shell.upgrade()?;
        let id = self.space.as_ref()?;
        let mut all = shell.read(cx).copied_spaces();
        let space = all.find(|it| it.id == *id)?;
        Some((id.clone(), space.name.clone().into()))
    }

    /// Goes back to all spaces when the chosen one is gone.
    fn leave_gone_space(&mut self, cx: &App) {
        let Some(id) = self.space.clone() else { return };
        let is_gone = match self.side {
            Side::Confluence => {
                let space = self.page_space();
                let read = space.map(|id| self.pages.read(|store| store.space(id)));
                // A failure doesn't say that.
                matches!(read, Some(Ok(Some(None))))
            }
            Side::Jira => {
                let shell = self.shell.upgrade();
                shell.is_some_and(|it| !it.read(cx).copied_spaces().any(|it| it.id == id))
            }
        };
        if is_gone {
            self.space = None;
        }
    }

    fn list_spaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut all = match self.side {
            Side::Jira => self.jira_spaces(cx),
            Side::Confluence => self.wiki_spaces(),
        };
        all.sort_by_key(|it| (it.detail.is_none(), it.name.to_lowercase()));
        all.insert(0, Pick::new("", EVERY, Value::Null));
        let now = self.space.clone().unwrap_or_default();
        self.choosing = Some(Choosing::new(all, &[], &now, Self::chose, window, cx));
        cx.notify();
    }

    fn wiki_spaces(&self) -> Vec<Pick> {
        let all = self.pages.read(|store| store.spaces()).ok().flatten();
        let own = self.page_wishes.as_ref().map(|it| &it.spaces);
        let all = all.unwrap_or_default().into_iter();
        all.map(|it| {
            let has_own = own.is_some_and(|own| own.contains_key(&it.id));
            let mut space = Pick::new(it.id.to_string(), it.name, Value::Null);
            space.detail = has_own.then(|| "Own choices".into());
            space
        })
        .collect()
    }

    fn jira_spaces(&self, cx: &App) -> Vec<Pick> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let shell = shell.read(cx);
        let own = shell.with_store(|store| store.wishes().unwrap_or_default().spaces);
        let own = own.unwrap_or_default();
        shell
            .copied_spaces()
            .map(|it| {
                let mut space = Pick::new(it.id.clone(), it.name.clone(), it.json.clone());
                space.look = Look::Space;
                space.detail = own.contains_key(&it.id).then(|| "Own choices".into());
                space
            })
            .collect()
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

    /// A row with what someone chose for one kind. `set` changes it.
    fn kind<W>(
        &self,
        kind: &'static Kind<W>,
        now: Wish,
        space: Option<&SharedString>,
        set: fn(&mut Self, &'static Kind<W>, Wish, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let about = match space {
            Some(space) => format!("{} in {space}", kind.name),
            None => kind.name.into(),
        };
        let (this, drawn_for) = (cx.weak_entity(), self.space.clone());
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
                    let (this, drawn_for) = (this.clone(), drawn_for.clone());
                    let item = PopupMenuItem::new(words(wish)).checked(wish == now);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.leave_gone_space(cx);
                            // Its space went while the menu was open.
                            if this.space == drawn_for {
                                set(this, kind, wish, cx);
                            }
                            cx.notify();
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
            .into_any_element()
    }

    fn set_kind(&mut self, kind: &'static Kind<Wishes>, wish: Wish, cx: &mut Context<Self>) {
        let id = self.space.clone();
        self.set_wishes(
            |wishes| match &id {
                None => *(kind.of)(wishes) = wish,
                Some(id) => *(kind.of)(wishes.own(id)) = wish,
            },
            cx,
        );
    }

    fn set_page_kind(
        &mut self,
        kind: &'static Kind<PageWishes>,
        wish: Wish,
        cx: &mut Context<Self>,
    ) {
        let id = self.page_space();
        self.set_page_wishes(
            |wishes| match id {
                None => *(kind.of)(wishes) = wish,
                Some(id) => *(kind.of)(wishes.own(id)) = wish,
            },
            cx,
        );
    }

    /// Whether a space has choices of its own.
    fn has_own(&self, space: &str, wishes: &Wishes) -> bool {
        match self.side {
            Side::Jira => wishes.spaces.contains_key(space),
            Side::Confluence => {
                let own = self.page_wishes.as_ref().map(|it| &it.spaces);
                own.zip(self.page_space())
                    .is_some_and(|(own, id)| own.contains_key(&id))
            }
        }
    }

    fn forget_own(&mut self, space: &str, cx: &mut Context<Self>) {
        match (self.side, self.page_space()) {
            (Side::Jira, _) => {
                self.set_wishes(|wishes| drop(wishes.spaces.remove(space)), cx);
            }
            (Side::Confluence, Some(id)) => {
                self.set_page_wishes(|wishes| drop(wishes.spaces.remove(&id)), cx);
            }
            (Side::Confluence, None) => {}
        }
    }

    /// The choices per kind, for Jira or for Confluence.
    fn kinds(
        &self,
        wishes: &Wishes,
        space: Option<&SharedString>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.side == Side::Jira {
            let mut wishes = wishes.in_space(self.space.as_deref()).clone();
            let rows = KINDS.iter().map(|kind| {
                let now = *(kind.of)(&mut wishes);
                self.kind(kind, now, space, Self::set_kind, cx)
            });
            return rows.collect();
        }
        let Some(wishes) = &self.page_wishes else {
            let text = "Jirst has no copy of Confluence that it can read now. Your choices show up here when it does.";
            let muted = cx.roles().text_muted;
            return vec![div().text_color(muted).child(text).into_any_element()];
        };
        let mut wishes = wishes.in_space(self.page_space()).clone();
        let rows = PAGE_KINDS.iter().map(|kind| {
            let now = *(kind.of)(&mut wishes);
            self.kind(kind, now, space, Self::set_page_kind, cx)
        });
        rows.collect()
    }

    /// Which spaces the choices below it are for.
    fn space(
        &self,
        wishes: &Wishes,
        space: Option<(String, SharedString)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
        let state = space.map(|(id, _)| match self.has_own(&id, wishes) {
            true => Button::new("wishes-reset")
                .link()
                .small()
                .label("Use the choices of all spaces")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.forget_own(&id, cx);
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
        let space = self.chosen(cx);
        let kinds = self.kinds(&wishes, space.as_ref().map(|it| &it.1), cx);
        // As high for both, so nothing below it moves.
        let most = if self.has_confluence {
            PAGE_KINDS.len()
        } else {
            KINDS.len()
        };
        let rows = v_flex()
            .gap_1()
            .min_h(px(most as f32 * 32. - 4.))
            .children(kinds);
        let sides = self.has_confluence.then(|| {
            RadioGroup::horizontal("wishes-side")
                .children(Side::ALL.map(|it| Radio::new(it.name()).label(it.name())))
                .selected_index(Side::ALL.iter().position(|it| *it == self.side))
                .on_change(cx.listener(|this, at: &usize, _, cx| {
                    this.show_side(Side::ALL[*at], cx);
                }))
        });
        v_flex()
            .pt_2()
            .gap_6()
            .text_sm()
            .child(
                group("What you hear about", cx)
                    .children(sides)
                    .child(self.space(&wishes, space, cx))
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
        let (side, has_confluence) = (self.screens.side(), self.has_confluence());
        let pages = self.wiki.copy.clone();
        let page_wishes = pages.read(|store| store.wishes()).ok().flatten();
        let settings: Entity<NotificationSettings> = cx.new(|cx| NotificationSettings {
            shell: shell.downgrade(),
            side: if has_confluence { side } else { Side::Jira },
            has_confluence,
            pages,
            page_wishes,
            is_saving: false,
            space: None,
            choosing: None,
            space_button: cx.focus_handle(),
            _following: cx.observe(&shell, |this: &mut NotificationSettings, _, cx| {
                // The copy can come while this is open.
                if this.page_wishes.is_none() {
                    this.read_page_wishes();
                }
                this.leave_gone_space(cx);
                cx.notify();
            }),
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
