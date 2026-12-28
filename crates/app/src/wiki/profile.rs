//! Someone: the card that shows on their name, and their profile.

use std::{collections::HashMap, sync::Arc};

use chrono::{DateTime, Local, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, FontWeight, Global, IntoElement, Render,
    Role, SharedString, Stateful, Subscription, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Sizable, ThemeStyled, WindowExt, button::Button, h_flex,
        live_region::LiveRegion, tooltip::Tooltip, v_flex,
    },
    div,
    prelude::*,
    px, transparent_black,
};
use jirst_core::wiki::{
    Asked, Content, WikiAsk, WikiEvent, WikiSync,
    calls::people::{self, FORMER, Found, Group, Profile, Standing},
};

use super::{
    copy::WikiCopy,
    hover,
    links::{How, look_of, with_shell},
    page::Where,
    people::PeopleView,
    rows::{Rows, row, row_with},
    screens::WikiScreen,
    space,
};
use crate::{
    palette::Command,
    panel::when,
    screens::Screen,
    shell::{LocalCopy, Shell},
    shortcuts,
    theme::ActiveRoles,
    ui::{self, person, section, web_link},
};

/// How long an answer about someone is good.
const KEPT: TimeDelta = TimeDelta::minutes(10);
/// How long to wait after a failure, unless someone presses "Try again".
const SOON: TimeDelta = TimeDelta::seconds(30);
/// How many pages the profile lists of each kind.
const MOST: usize = 20;
/// Where someone changes their own profile.
const ACCOUNT: &str = "https://id.atlassian.com/manage-profile";

/// What only Confluence knows about people.
pub trait AskPeople: Send + Sync {
    fn profile(&self, id: &str) -> Result<Profile, Asked>;
    fn groups_of(&self, id: &str) -> Result<Vec<Group>, Asked>;
    fn people(&self, typed: &str, next: Option<&str>) -> Result<Found<Profile>, Asked>;
    fn groups(&self, typed: &str, next: Option<&str>) -> Result<Found<Group>, Asked>;
    fn group_name(&self, id: &str) -> Result<String, Asked>;
    fn members(&self, group: &str, next: Option<&str>) -> Result<Found<Profile>, Asked>;
}

impl AskPeople for WikiAsk {
    fn profile(&self, id: &str) -> Result<Profile, Asked> {
        self.ask(|it| people::profile(it, id))
    }

    fn groups_of(&self, id: &str) -> Result<Vec<Group>, Asked> {
        self.ask(|it| people::groups_of(it, id))
    }

    fn people(&self, typed: &str, next: Option<&str>) -> Result<Found<Profile>, Asked> {
        self.ask(|it| people::search(it, typed, next))
    }

    fn groups(&self, typed: &str, next: Option<&str>) -> Result<Found<Group>, Asked> {
        self.ask(|it| people::groups(it, typed, next))
    }

    fn group_name(&self, id: &str) -> Result<String, Asked> {
        self.ask(|it| people::group(it, id))
    }

    fn members(&self, group: &str, next: Option<&str>) -> Result<Found<Profile>, Asked> {
        self.ask(|it| people::members(it, group, next))
    }
}

/// What is known about people, for every name on the side of Confluence.
// ponytail: only until Jirst closes. Offline after a start, a profile has the name and what the copy knows.
pub struct People {
    shell: WeakEntity<Shell>,
    pub copy: WikiCopy,
    /// `None` without sync.
    pub ask: Option<Arc<dyn AskPeople>>,
    /// Whether pointing at a name shows a card.
    pub has_cards: bool,
    known: HashMap<String, Known>,
}

#[derive(Default)]
struct Known {
    /// From the copy.
    name: Option<SharedString>,
    profile: Option<Profile>,
    /// Why there is no newer answer.
    trouble: Option<Asked>,
    /// From when to ask again. `None` while Confluence is asked.
    again: Option<DateTime<Utc>>,
}

struct Here(WeakEntity<People>);

impl Global for Here {}

fn here(cx: &App) -> Option<Entity<People>> {
    cx.try_global::<Here>()?.0.upgrade()
}

impl People {
    pub fn start(
        copy: &WikiCopy,
        jira: &LocalCopy,
        sync: Option<&WikiSync>,
        cx: &mut Context<Shell>,
    ) -> Entity<People> {
        let shell = cx.weak_entity();
        let people = cx.new(|_| People {
            shell,
            copy: copy.clone(),
            ask: sync.map(|it| Arc::new(it.ask()) as Arc<dyn AskPeople>),
            has_cards: hover::is_on(jira),
            known: HashMap::new(),
        });
        cx.set_global(Here(people.downgrade()));
        people
    }

    /// Asks Confluence about someone, unless it just answered.
    fn look(&mut self, id: &str, cx: &mut Context<Self>) {
        let now = Utc::now();
        if self
            .known
            .get(id)
            .is_some_and(|it| it.again.is_none_or(|again| again > now))
        {
            return;
        }
        let name = self.copy.read(|store| store.person(id)).ok().flatten();
        let known = self.known.entry(id.into()).or_default();
        known.name = name.flatten().map(Into::into).or(known.name.take());
        known.again = None;
        let (ask, wanted) = (self.ask.clone(), id.to_string());
        let asking = cx.background_spawn(async move {
            let answer = ask.map_or(Err(Asked::Offline), |it| it.profile(&wanted));
            (wanted, answer)
        });
        cx.spawn(async move |this, cx| {
            let (id, answer) = asking.await;
            let _ = this.update(cx, |this, cx| {
                let known = this.known.entry(id).or_default();
                let after = if answer.is_ok() { KEPT } else { SOON };
                known.again = Some(Utc::now() + after);
                match answer {
                    Ok(it) => (known.profile, known.trouble) = (Some(it), None),
                    Err(why) => known.trouble = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn look_again(&mut self, id: &str, cx: &mut Context<Self>) {
        // While it is asked there is an answer coming.
        if let Some(again) = self.known.get_mut(id).and_then(|it| it.again.as_mut()) {
            *again = DateTime::<Utc>::MIN_UTC;
        }
        self.look(id, cx);
    }

    fn name(&self, id: &str) -> Option<SharedString> {
        let known = self.known.get(id)?;
        let asked = known.profile.as_ref();
        // The name from before says more about an account that Confluence leaves out.
        if asked.is_some_and(|it| it.standing == Standing::Missing) && known.name.is_some() {
            return known.name.clone();
        }
        asked
            .map(|it| it.name.clone().into())
            .or(known.name.clone())
    }
}

/// What the card and the profile say about someone, a line each.
fn facts(it: &Profile, now: DateTime<Utc>) -> Vec<String> {
    let mut all = Vec::new();
    match it.standing {
        Standing::Former => all.push("This account is gone.".into()),
        Standing::Missing => all.push("This account is gone, or you can't see it.".into()),
        Standing::Inactive => all.push("This account is deactivated.".into()),
        Standing::Active if it.is_app => all.push("An app, not a person.".into()),
        Standing::Active => {}
    }
    all.extend(it.email.clone());
    if let Some(zone) = it.zone {
        let (there, here) = (now.with_timezone(&zone), now.with_timezone(&Local));
        let form = match there.date_naive() == here.date_naive() {
            true => "%H:%M",
            false => "%A %H:%M",
        };
        // "Europe/Amsterdam", and some have three parts.
        let place = zone.name().rsplit('/').next().unwrap_or_default();
        let place = place.replace('_', " ");
        all.push(format!("{} local time ({place})", there.format(form)));
    }
    all
}

pub(super) fn screen(id: &str) -> Screen {
    Screen::Wiki(WikiScreen::Person { id: id.into() })
}

/// Opens the profile of someone. Not from a dialog, because going away would lose what is in there.
pub fn open(id: &str, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let Some(shell) = here(cx).map(|it| it.read(cx).shell.clone()) else {
        return;
    };
    let to = screen(id);
    with_shell(
        &shell,
        move |shell, window, cx| shell.go(to, window, cx),
        window,
        cx,
    );
}

/// The card about someone, for a tooltip that the pointer can go to. `None` when nobody wants cards.
pub fn card(
    id: &str,
    name: &str,
    cx: &App,
) -> Option<impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static> {
    let people = here(cx).filter(|it| it.read(cx).has_cards)?;
    let (id, name) = (id.to_string(), SharedString::from(name.to_string()));
    Some(move |_: &mut Window, cx: &mut App| {
        people.update(cx, |people, cx| people.look(&id, cx));
        let (people, id, name) = (people.clone(), id.clone(), name.clone());
        let card = cx.new(|cx| Card {
            _following: cx.observe(&people, |_, _, cx| cx.notify()),
            people,
            id,
            name,
        });
        card.into()
    })
}

/// How the keyboard gets to a name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Stop,
    /// It is in a row that has the keyboard itself, or someone finds the same name nearby.
    Not,
}

/// Around the name or picture of someone: pointing at it shows their card, and pressing it opens
/// their profile. In a dialog only the first, because going away would lose what is in there.
pub fn named(
    id: impl Into<ElementId>,
    account: Option<&str>,
    name: &str,
    tab: Tab,
    child: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let whole = ui::if_long(name);
    let hint = move |it: Stateful<Div>| {
        it.tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
    };
    let is_long = name.len() >= ui::LONG_NAME;
    let Some(account) = account.filter(|_| here(cx).is_some()) else {
        let around = div().id(id).min_w_0().when(is_long, hint);
        return around.child(child).into_any_element();
    };
    let card = card(account, name, cx);
    let to = account.to_string();
    let corner = cx.theme().radius_tokens().sm;
    let ring = cx.roles().accent_text;
    div()
        .id(id)
        .min_w_0()
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            if !window.has_active_dialog(cx) {
                cx.stop_propagation();
                open(&to, window, cx);
            }
        })
        .map(|it| match card {
            Some(card) => it.hoverable_tooltip(card),
            // The name may be cut off here.
            None => it.when(is_long, hint),
        })
        .when(tab == Tab::Stop, |it| {
            it.role(Role::Link)
                .aria_label(format!("{name}, profile"))
                .tab_index(0)
                .rounded(corner)
                .border_1()
                .border_color(transparent_black())
                .focus_visible(|it| it.border_color(ring))
        })
        .test_support()
        .child(child)
        .into_any_element()
}

struct Card {
    people: Entity<People>,
    id: String,
    /// What stands where the pointer is.
    name: SharedString,
    _following: Subscription,
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let people = self.people.read(cx);
        let known = people.known.get(&self.id);
        let name = people.name(&self.id).unwrap_or_else(|| self.name.clone());
        let mut lines = known
            .and_then(|it| it.profile.as_ref())
            .map(|it| facts(it, Utc::now()))
            .unwrap_or_default();
        if known.is_some_and(|it| it.profile.is_none()) {
            let trouble = known.and_then(|it| it.trouble.as_ref());
            lines.push(match trouble {
                Some(why) => format!("{why}."),
                None => "Asking Confluence…".into(),
            });
        }
        let label = [name.to_string()].into_iter().chain(lines.iter().cloned());
        let label = label.collect::<Vec<_>>().join(", ");
        let muted = cx.roles().text_muted;
        let lines = lines.into_iter().map(|it| {
            let line = div().text_sm().text_color(muted).line_clamp(2);
            line.child(it)
        });
        // Leaving a dialog would lose what is in there.
        let profile = (!window.has_active_dialog(cx)).then(|| {
            let id = self.id.clone();
            let button = Button::new("open-profile").small().label("Open profile");
            button.on_click(move |_, window, cx| open(&id, window, cx))
        });
        v_flex()
            .id("person-card")
            .role(Role::Group)
            .aria_label(label)
            .test_support()
            .occlude()
            .popover_style(cx)
            .w(px(280.))
            .p_3()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(person(Some(name.clone()), cx).of(Some(self.id.clone())))
                    .child(
                        div()
                            .min_w_0()
                            .line_clamp(2)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    ),
            )
            .children(lines)
            .children(profile.map(|it| h_flex().child(it)))
    }
}

// The profile.

/// Content of someone, with what is below its title.
struct Line {
    content: Content,
    space: Option<String>,
    at: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Part {
    lines: Vec<Line>,
    rows: Rows,
}

pub struct ProfileView {
    people: Entity<People>,
    shell: WeakEntity<Shell>,
    id: String,
    is_me: bool,
    site: String,
    /// What this person made, and what they changed last.
    parts: [Part; 2],
    /// `false` while the first copy is still coming.
    is_copied: bool,
    has_failed: bool,
    has_read: bool,
    /// Whether their own space is one that Jirst can open.
    has_space: bool,
    /// `None` until Confluence answers.
    groups: Option<Result<Vec<Group>, Asked>>,
    group_rows: Rows,
    is_reading: bool,
    /// Something changed while it was read.
    is_old: bool,
    /// What went meanwhile, because the reading can have started before.
    gone: Vec<u64>,
    _following: Subscription,
}

const PARTS: [(&str, &str); 2] = [
    ("Made", "Nothing that you can see."),
    (
        "Changed last",
        "Nothing that nobody else changed after that.",
    ),
];

impl ProfileView {
    pub fn new(id: &str, shell: &Shell, cx: &mut Context<Shell>) -> Entity<ProfileView> {
        let (weak, people) = (cx.weak_entity(), shell.wiki.people.clone());
        let site = shell.session().credentials.site.to_string();
        let is_me = shell.session().account.account_id == id;
        cx.new(|cx| {
            let mut view = ProfileView {
                _following: cx.observe(&people, |this: &mut Self, _, cx| {
                    this.find_space(cx);
                    cx.notify();
                }),
                people,
                shell: weak,
                id: id.into(),
                is_me,
                site,
                parts: Default::default(),
                is_copied: true,
                has_failed: false,
                has_read: false,
                has_space: false,
                groups: None,
                group_rows: Rows::default(),
                is_reading: false,
                is_old: false,
                gone: Vec::new(),
            };
            view.show(cx);
            view
        })
    }

    #[cfg(test)]
    pub fn first_row(&self) -> gpui_kit::FocusHandle {
        self.parts[0].rows.focus(0).unwrap().clone()
    }

    /// It comes on the screen, also again.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.people.update(cx, |people, cx| people.look(&id, cx));
        self.find_space(cx);
        self.ask_groups(cx);
        self.read(cx);
    }

    fn profile<'a>(&self, cx: &'a App) -> Option<&'a Profile> {
        let known = self.people.read(cx).known.get(&self.id)?;
        known.profile.as_ref()
    }

    fn find_space(&mut self, cx: &mut Context<Self>) {
        let space = self.profile(cx).and_then(|it| it.space);
        let found = space.map(|id| self.people.read(cx).copy.read(|store| store.space(id)));
        self.has_space = matches!(found, Some(Ok(Some(Some(_)))));
    }

    fn ask_groups(&mut self, cx: &mut Context<Self>) {
        let (ask, id) = (self.people.read(cx).ask.clone(), self.id.clone());
        let asking =
            cx.background_spawn(
                async move { ask.map_or(Err(Asked::Offline), |it| it.groups_of(&id)) },
            );
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                // What was here is better than nothing, but not when it isn't allowed any more.
                let is_passing = matches!(answer, Err(Asked::Offline | Asked::SlowDown { .. }));
                if is_passing && matches!(this.groups, Some(Ok(_))) {
                    return;
                }
                let all = answer.iter().flatten().map(|it| it.id.clone().into());
                this.group_rows.fit(all.collect::<Vec<_>>(), cx);
                this.groups = Some(answer);
                cx.notify();
            });
        })
        .detach();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.is_reading {
            self.is_old = true;
            return;
        }
        (self.is_reading, self.is_old) = (true, false);
        self.gone.clear();
        let id = self.id.clone();
        let copy = self.people.read(cx).copy.clone();
        let reading = copy.read_soon(
            move |store| {
                let line = |it: Content, at| -> Result<Line, jirst_core::store::StoreError> {
                    let space = store.space(it.space)?.map(|it| it.name);
                    Ok(Line {
                        space,
                        at,
                        content: it,
                    })
                };
                let made = store.made_by(&id, MOST)?.into_iter();
                let made = made.map(|it| {
                    let at = it.made;
                    line(it, at)
                });
                let changed = store.changed_last_by(&id, MOST)?.into_iter();
                let changed = changed.map(|it| {
                    let at = it.changed();
                    line(it, at)
                });
                let both = [
                    made.collect::<Result<Vec<_>, _>>()?,
                    changed.collect::<Result<Vec<_>, _>>()?,
                ];
                Ok((both, store.is_copied()?))
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.is_reading = false;
                (this.has_read, this.has_failed) = (true, read.is_err());
                match read {
                    Ok(Some((both, is_copied))) => {
                        this.is_copied = is_copied;
                        for (part, mut lines) in this.parts.iter_mut().zip(both) {
                            lines.retain(|it| !this.gone.contains(&it.content.id));
                            part.lines = lines;
                        }
                    }
                    Ok(None) => this.is_copied = false,
                    Err(_) => {}
                }
                this.fit(cx);
                if this.is_old {
                    this.read(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fit(&mut self, cx: &mut App) {
        for part in &mut self.parts {
            let keys = part.lines.iter().map(|it| it.content.id.to_string().into());
            part.rows.fit(keys.collect::<Vec<SharedString>>(), cx);
        }
    }

    pub fn hear(&mut self, event: &WikiEvent, is_shown: bool, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Gone(ids) => {
                for part in &mut self.parts {
                    part.lines.retain(|it| !ids.contains(&it.content.id));
                }
                self.fit(cx);
                self.read(cx);
                self.gone.extend(ids);
                cx.notify();
            }
            WikiEvent::Changed(_)
            | WikiEvent::Tree(_)
            | WikiEvent::Spaces
            | WikiEvent::Progress { .. }
            | WikiEvent::Unreadable { .. }
                if is_shown =>
            {
                self.read(cx);
            }
            _ => {}
        }
    }

    fn open(&self, at: (usize, usize), how: How, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.parts[at.0].lines.get(at.1) else {
            return;
        };
        let id = line.content.id;
        with_shell(
            &self.shell,
            move |shell, window, cx| shell.open_content(id, None, how, Where::Main, window, cx),
            window,
            cx,
        );
    }

    fn part(&self, which: usize, cx: &mut Context<Self>) -> AnyElement {
        let (title, nothing) = PARTS[which];
        let part = &self.parts[which];
        let (muted, now) = (cx.roles().text_muted, Utc::now());
        let said = match part.lines.is_empty() {
            false => None,
            true if self.has_failed => Some("Jirst can't read its copy of Confluence."),
            true if !self.has_read => Some("Reading…"),
            true if !self.is_copied => Some("Jirst is still copying Confluence."),
            true => Some(nothing),
        };
        let lines = part.lines.iter().enumerate().map(|(at, line)| {
            let it = &line.content;
            let (icon, kind) = look_of(it.kind, it.live);
            let shown = match it.title.trim() {
                "" => "Untitled".to_string(),
                title => title.to_string(),
            };
            let time = line.at.map(|at| when(at, now));
            let below: Vec<String> = line.space.clone().into_iter().chain(time).collect();
            let spoken = [vec![kind.to_string()], below.clone()].concat().join(", ");
            let below = div().text_xs().text_color(muted).truncate();
            let below = below.child(
                [line.space.clone(), line.at.map(|at| when(at, now))]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
            );
            let id = SharedString::from(format!("profile-{which}-{}", it.id));
            let button = part.rows.button(at, Button::new(id));
            row_with(
                button,
                icon,
                shown.into(),
                &spoken,
                Some(below.into_any_element()),
            )
            .on_click(cx.listener(
                move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    this.open((which, at), How::of(event.modifiers(), cx), window, cx);
                },
            ))
        });
        let lines: Vec<_> = lines.collect();
        let list = v_flex()
            .id(("profile-part", which))
            .role(Role::List)
            .aria_label(title)
            .key_context(shortcuts::LIST)
            .on_key_down(cx.listener(move |this, event, window, cx| {
                if this.parts[which].rows.press(event, window, cx) {
                    cx.notify();
                }
            }))
            // The icons stand below the heading.
            .mx(-super::rows::EDGE)
            .children(lines);
        v_flex()
            .flex_1()
            .min_w(px(260.))
            .gap_1p5()
            .child(section(title, cx))
            .children(said.map(|it| note(("profile-said", which), it.into(), cx)))
            .child(list)
            .into_any_element()
    }

    fn groups(&self, cx: &mut Context<Self>) -> AnyElement {
        let said: Option<SharedString> = match &self.groups {
            None => Some("Asking Confluence…".into()),
            Some(Ok(all)) if all.is_empty() => Some("In no group that you can see.".into()),
            Some(Ok(_)) => None,
            Some(Err(Asked::NotAllowed | Asked::Gone)) => {
                Some("Confluence doesn't show you the groups of this person.".into())
            }
            Some(Err(why)) => Some(format!("{why}.").into()),
        };
        let all = self.groups.iter().flatten().flatten().enumerate();
        let all = all.map(|(at, it)| {
            let to = Screen::Wiki(WikiScreen::Group { id: it.id.clone() });
            let button = Button::new(SharedString::from(format!("group-{}", it.id)));
            let button = self.group_rows.button(at, button);
            let icon = gpui_kit::assets::IconName::Users;
            row(button, icon, it.name.clone().into(), "group").on_click(cx.listener(
                move |this, _, window, cx| {
                    let to = to.clone();
                    let go =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.go(to, window, cx);
                        };
                    with_shell(&this.shell, go, window, cx);
                },
            ))
        });
        let all: Vec<_> = all.collect();
        v_flex()
            .gap_1p5()
            .child(section("Groups", cx))
            .children(said.map(|it| note(("profile-said", 2usize), it, cx)))
            .child(
                v_flex()
                    .id("profile-groups")
                    .role(Role::List)
                    .aria_label("Groups")
                    .key_context(shortcuts::LIST)
                    .on_key_down(cx.listener(|this, event, window, cx| {
                        if this.group_rows.press(event, window, cx) {
                            cx.notify();
                        }
                    }))
                    .mx(-super::rows::EDGE)
                    .children(all),
            )
            .into_any_element()
    }

    fn top(&self, cx: &mut Context<Self>) -> AnyElement {
        let people = self.people.read(cx);
        let known = people.known.get(&self.id);
        let name = people.name(&self.id);
        let profile = known.and_then(|it| it.profile.as_ref());
        let trouble = known.and_then(|it| it.trouble.clone());
        let is_asking = known.is_none_or(|it| it.again.is_none());
        let shown = match (&name, is_asking) {
            (Some(name), _) => name.clone(),
            (None, true) => "Asking Confluence…".into(),
            (None, false) => "Someone".into(),
        };
        let is_gone = profile
            .is_some_and(|it| matches!(it.standing, Standing::Former | Standing::Missing))
            || (profile.is_none() && shown == FORMER);
        let mut lines = profile.map(|it| facts(it, Utc::now())).unwrap_or_default();
        if self.is_me && !is_gone {
            lines.insert(0, "This is you.".into());
        }
        let trouble = trouble.map(|why| match profile {
            Some(_) => format!("Not up to date: {why}."),
            None => format!("{why}. This is what Jirst has a copy of."),
        });
        let muted = cx.roles().text_muted;
        let lines = lines.into_iter().enumerate().map(|(at, it)| {
            let line = div().id(("profile-fact", at)).aria_label(it.clone());
            line.test_support().text_sm().text_color(muted).child(it)
        });
        let space = profile.and_then(|it| it.space).filter(|_| self.has_space);
        let space = space.map(|id| {
            let button = Button::new("profile-space").small().label("Personal space");
            button.on_click(cx.listener(move |this, _, window, cx| {
                let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.go(space::overview(id), window, cx);
                };
                with_shell(&this.shell, go, window, cx);
            }))
        });
        let tasks = Button::new("profile-tasks").small().label("Tasks");
        let tasks = tasks.on_click(cx.listener(|this, _, window, cx| {
            let to = Screen::Wiki(match this.is_me {
                true => WikiScreen::Tasks,
                false => WikiScreen::PersonTasks {
                    id: this.id.clone(),
                },
            });
            let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                shell.go(to, window, cx);
            };
            with_shell(&this.shell, go, window, cx);
        }));
        let own = self
            .is_me
            .then(|| web_link("manage-account", "Manage your account", ACCOUNT));
        let browser = (!is_gone).then(|| {
            let url = format!("{}/wiki/people/{}", self.site, self.id);
            web_link("profile-in-browser", "Open in browser", url)
        });
        let have_groups_failed = match &self.groups {
            Some(Err(why)) => !matches!(why, Asked::NotAllowed | Asked::Gone),
            _ => false,
        };
        let again = (trouble.is_some() || have_groups_failed).then(|| {
            Button::new("profile-again")
                .small()
                .label("Try again")
                // It stays, so the keyboard doesn't lose its place.
                .disabled(is_asking)
                .on_click(cx.listener(|this, _, _, cx| {
                    let id = this.id.clone();
                    this.people
                        .update(cx, |people, cx| people.look_again(&id, cx));
                    this.ask_groups(cx);
                }))
        });
        let picture = person(name.clone(), cx).of(Some(self.id.clone())).large();
        h_flex()
            .items_start()
            .gap_4()
            .child(div().flex_shrink_0().child(picture))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        ui::title(div())
                            .id("profile-name")
                            .role(Role::Heading)
                            .aria_label(shown.clone())
                            .test_support()
                            .child(shown),
                    )
                    .children(lines)
                    .children(trouble.map(|it| {
                        let said = SharedString::from(it);
                        div()
                            .id("profile-trouble")
                            .aria_label(said.clone())
                            .test_support()
                            .text_sm()
                            .text_color(muted)
                            .child(LiveRegion::new("profile-trouble-heard", said))
                    }))
                    .child(
                        h_flex()
                            .pt_1()
                            .flex_wrap()
                            .gap_2()
                            .children(space)
                            .child(tasks)
                            .children(again)
                            .children(own)
                            .children(browser),
                    ),
            )
            .into_any_element()
    }
}

fn note(id: impl Into<ElementId>, text: SharedString, cx: &App) -> AnyElement {
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .text_sm()
        .text_color(cx.roles().text_muted)
        .child(text)
        .into_any_element()
}

impl Render for ProfileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts = [self.part(0, cx), self.part(1, cx)];
        div().id("profile").size_full().overflow_y_scroll().child(
            v_flex()
                .w_full()
                .max_w(px(960.))
                .px_6()
                .py_5()
                .gap_6()
                .child(self.top(cx))
                .child(h_flex().items_start().flex_wrap().gap_6().children(parts))
                .child(self.groups(cx)),
        )
    }
}

pub fn commands(shell: &Shell, _: &App) -> Vec<Command> {
    let me = screen(&shell.session().account.account_id);
    let here = shell.screens.here.as_ref();
    if here.is_some_and(|it| it.screen == me) {
        return Vec::new();
    }
    vec![Command {
        name: "Open your profile".into(),
        icon: gpui_kit::assets::IconName::User,
        keys: None,
        run: |shell, window, cx| shell.open_own_profile(window, cx),
    }]
}

impl Shell {
    pub(crate) fn open_own_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = screen(&self.session().account.account_id);
        self.go(me, window, cx);
    }

    /// The profiles and lists of people hear what sync says.
    pub(super) fn tell_people(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let shown = self.screens.view();
        for view in self.screens.all::<ProfileView>() {
            let is_shown = shown == Some(view.clone().into());
            view.update(cx, |it, cx| it.hear(event, is_shown, cx));
        }
        for view in self.screens.all::<PeopleView>() {
            view.update(cx, |it, cx| it.hear(event, cx));
        }
    }
}
