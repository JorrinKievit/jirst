//! Updates of Jirst itself, and what is new in them.
//!
//! Jirst looks and downloads in the background. An update goes in at a start, in [`install`].

#[cfg(test)]
mod tests;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, Global, IntoElement, Render, Role,
    SharedString, Task, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        switch::Switch,
        v_flex,
    },
    div, img,
    prelude::*,
    px,
};
use jirst_core::{
    session::NAME,
    update::{Place, Update, UpdateError, Updates, Version},
    whats_new::{self, Edition, Line, Notes},
};
use serde::{Deserialize, Serialize};

use crate::{
    assets::LOGO,
    message::Notification,
    releases,
    settings::group,
    shell::{Shell, ShellEvent},
    theme::ActiveRoles,
    ui::{title, web_link},
};

const PAGE: &str = "https://github.com/JorrinKievit/jirst/releases/latest";
const PAGES: &str = "https://github.com/JorrinKievit/jirst/releases";
const CHECKING: &str = "Checking for updates…";
/// Starting comes first.
const FIRST_LOOK: Duration = Duration::from_secs(10);
const BETWEEN_LOOKS: Duration = Duration::from_secs(6 * 60 * 60);

/// Where updates come from. Tests replace it.
pub trait Source: Send + Sync {
    fn check(&self) -> Result<Option<Update>, UpdateError>;
    fn download(&self, update: &Update) -> Result<(), UpdateError>;
    /// The one that waits for the next start, and whether it was tried already.
    fn pending(&self) -> Option<(Update, bool)>;
    fn try_again(&self);
}

struct OfRelease {
    updates: Updates,
    place: Place,
}

impl Source for OfRelease {
    fn check(&self) -> Result<Option<Update>, UpdateError> {
        self.updates.check()
    }
    fn download(&self, update: &Update) -> Result<(), UpdateError> {
        // Before, so nobody waits for something that can't go in.
        self.place.can_change()?;
        self.updates.download(update)
    }
    fn pending(&self) -> Option<(Update, bool)> {
        let update = self.updates.pending()?;
        let was_tried = self.updates.was_tried(&update);
        Some((update, was_tried))
    }
    fn try_again(&self) {
        self.updates.try_again();
    }
}

/// Puts an update in place that waits for it. Call it while holding the lock of Jirst, before
/// anything of it is open. With `true` the new Jirst is starting, and this one has to end.
pub fn install(dir: &Path) -> bool {
    let (Some(updates), Some(place)) = (Updates::of_release(dir), Place::of_this()) else {
        return false;
    };
    // What went wrong is on the screen as "didn't go in", because it is still pending.
    updates.install(&place).unwrap_or(false)
}

/// Starts looking for updates, in a Jirst that someone installed.
pub fn init(dir: &Path, cx: &mut App) {
    let (Some(updates), Some(place)) = (Updates::of_release(dir), Place::of_this()) else {
        return;
    };
    let program = place.0.clone();
    start(Arc::new(OfRelease { updates, place }), program, dir, cx);
}

fn start(source: Arc<dyn Source>, program: PathBuf, dir: &Path, cx: &mut App) {
    let file = dir.join("updates.json");
    let updater = cx.new(|cx| Updater::new(source, program, file, cx));
    cx.set_global(Here(updater));
}

struct Here(Entity<Updater>);

impl Global for Here {}

/// `None` in a Jirst that nobody installed, such as one that someone built.
pub fn of(cx: &App) -> Option<Entity<Updater>> {
    cx.try_global::<Here>().map(|it| it.0.clone())
}

/// What Jirst remembers about updates. It belongs to this computer and not to an account.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Choices {
    by_hand: bool,
    /// The version whose news someone had a chance to see.
    seen: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Nothing newer, as far as Jirst knows.
    Newest,
    Looking,
    /// Someone wants to download it by hand.
    Found(Update),
    Downloading(Update),
    /// It goes in at the next start.
    Ready(Update),
    /// With the reason.
    Failed(Option<Update>, SharedString),
}

impl State {
    fn update(&self) -> Option<&Update> {
        match self {
            State::Newest | State::Looking => None,
            State::Found(it) | State::Downloading(it) | State::Ready(it) => Some(it),
            State::Failed(it, _) => it.as_ref(),
        }
    }
}

pub struct Updater {
    source: Arc<dyn Source>,
    program: PathBuf,
    file: PathBuf,
    choices: Choices,
    pub state: State,
    /// When someone looked, an answer without anything new needs words too.
    has_looked: bool,
    work: Task<()>,
    _looking: Task<()>,
}

impl Updater {
    fn new(
        source: Arc<dyn Source>,
        program: PathBuf,
        file: PathBuf,
        cx: &mut Context<Self>,
    ) -> Updater {
        let choices = fs::read_to_string(&file).ok();
        let choices = choices.and_then(|it| serde_json::from_str(&it).ok());
        let state = match source.pending() {
            None => State::Newest,
            Some((update, false)) => State::Ready(update),
            Some((update, true)) => {
                let reason = format!("Jirst couldn't put {} in place.", update.version);
                State::Failed(Some(update), reason.into())
            }
        };
        let looking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_LOOK).await;
            while this.update(cx, |this, cx| this.look(false, cx)).is_ok() {
                cx.background_executor().timer(BETWEEN_LOOKS).await;
            }
        });
        Updater {
            source,
            program,
            file,
            choices: choices.unwrap_or_default(),
            state,
            has_looked: false,
            work: Task::ready(()),
            _looking: looking,
        }
    }

    fn save(&self) {
        if let Ok(text) = serde_json::to_string(&self.choices) {
            let _ = fs::write(&self.file, text);
        }
    }

    pub fn is_automatic(&self) -> bool {
        !self.choices.by_hand
    }

    fn set_automatic(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.choices.by_hand = !is_on;
        self.save();
        if is_on && let State::Found(update) = self.state.clone() {
            self.download(update, cx);
        }
        cx.notify();
    }

    /// Looks for a newer version. Only when someone `asked`, a problem is said.
    pub fn look(&mut self, asked: bool, cx: &mut Context<Self>) {
        // What is on its way goes on. One that didn't go in stays on the screen until someone
        // does something, or there is a newer one.
        if matches!(self.state, State::Looking | State::Downloading(_)) {
            return;
        }
        let before = self.state.clone();
        if asked {
            self.state = State::Looking;
        }
        let source = self.source.clone();
        let found = cx.background_spawn(async move { source.check() });
        self.work = cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                // One that waits, or that didn't go in, stays as it is.
                let is_done = matches!(before, State::Ready(_) | State::Failed(..));
                match found {
                    Ok(Some(update)) if !is_done || before.update() != Some(&update) => {
                        this.state = State::Found(update.clone());
                        if this.is_automatic() {
                            this.download(update, cx);
                        }
                    }
                    Ok(None) if before.update().is_none() => this.state = State::Newest,
                    Err(error) if asked && before.update().is_none() => {
                        this.state = State::Failed(None, error.to_string().into());
                    }
                    _ => this.state = before,
                }
                this.has_looked |= asked;
                cx.notify();
            });
        });
        cx.notify();
    }

    pub fn download(&mut self, update: Update, cx: &mut Context<Self>) {
        self.state = State::Downloading(update.clone());
        let source = self.source.clone();
        let done = cx.background_spawn({
            let update = update.clone();
            async move { source.download(&update) }
        });
        self.work = cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                this.state = match done {
                    Ok(()) => State::Ready(update),
                    // The next look tries again.
                    Err(UpdateError::NoConnection) => State::Found(update),
                    Err(error) => State::Failed(Some(update), error.to_string().into()),
                };
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Has the next start try the one that didn't go in, or downloads it when it is gone.
    fn try_again(&mut self, update: Update, cx: &mut Context<Self>) {
        self.source.try_again();
        self.download(update, cx);
    }

    /// What is in the sidebar, when someone can do something.
    fn button(&self) -> Option<(IconName, SharedString)> {
        Some(match &self.state {
            State::Ready(_) => (IconName::RefreshCw, "Restart to update".into()),
            State::Found(it) if !self.is_automatic() => {
                let label = format!("Update to {}", it.version);
                (IconName::RefreshCw, label.into())
            }
            State::Failed(Some(_), _) => {
                (IconName::TriangleAlert, "The update didn't go in".into())
            }
            _ => return None,
        })
    }

    fn words(&self) -> SharedString {
        match &self.state {
            State::Newest if self.has_looked => "This is the newest version.".into(),
            State::Newest => "".into(),
            State::Looking => CHECKING.into(),
            State::Found(it) => format!("Jirst {} is there.", it.version).into(),
            State::Downloading(it) => format!("Downloading Jirst {}…", it.version).into(),
            State::Ready(it) => {
                format!("Jirst {} goes in when you start Jirst again.", it.version).into()
            }
            State::Failed(_, reason) => reason.clone(),
        }
    }
}

/// Starts Jirst again, and that puts the update in place. Nothing may be open any more.
pub fn restart(updater: &Entity<Updater>, cx: &mut App) {
    cx.set_restart_path(updater.read(cx).program.clone());
    cx.restart();
}

/// The first time that a newer Jirst runs, it says what is new.
pub fn say_what_changed(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    let Some(updater) = of(cx) else {
        return;
    };
    let now = Version::this();
    let seen = updater.read(cx).choices.seen.clone();
    let seen: Option<Version> = seen.and_then(|it| it.parse().ok());
    if seen == Some(now) {
        return;
    }
    updater.update(cx, |it, _| {
        it.choices.seen = Some(now.to_string());
        it.save();
    });
    // Someone who just installed Jirst has nothing to compare with.
    let Some(seen) = seen.filter(|it| *it < now) else {
        return;
    };
    let passed = whats_new::all().into_iter();
    let mut passed = passed.filter(|it| it.version.is_some_and(|it| it > seen));
    let has_highlights = passed.any(|it| it.notes.has_highlights());
    let shell = shell.downgrade();
    // At a start, the window is still being made.
    window.defer(cx, move |window, cx| match has_highlights {
        true => open(shell, window, cx),
        false => say_version(now, shell, window, cx),
    });
}

fn say_version(now: Version, shell: WeakEntity<Shell>, window: &mut Window, cx: &mut App) {
    let message = Notification::success(format!("Jirst is now version {now}."));
    window.push_notification(
        message.action(move |_, _, cx| {
            let shell = shell.clone();
            Button::new("see-whats-new")
                .link()
                .small()
                .label("What's new")
                .on_click(cx.listener(move |toast, _, window, cx| {
                    toast.dismiss(window, cx);
                    open(shell.clone(), window, cx);
                }))
        }),
        cx,
    );
}

/// Opens "What's new", with the update that waits on top.
pub fn open(shell: WeakEntity<Shell>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| WhatsNew::new(shell, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .bg(cx.roles().menu)
            .title("What's new")
            .entrance(DialogEntrance::None)
            .w(px(560.))
            .child(view.clone())
    });
}

/// The one thing to do about an update. `None` without one.
fn next_step(updater: Entity<Updater>, shell: WeakEntity<Shell>, cx: &App) -> Option<Button> {
    let state = updater.read(cx).state.clone();
    let update = state.update()?.clone();
    Some(match state {
        State::Ready(_) => Button::new("restart-now")
            .primary()
            .label("Restart now")
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let _ = shell.update(cx, |_, cx| cx.emit(ShellEvent::RestartToUpdate));
            }),
        State::Failed(..) => Button::new("try-update-again")
            .primary()
            .label("Try again")
            .on_click(move |_, _, cx| {
                updater.update(cx, |it, cx| it.try_again(update.clone(), cx));
            }),
        State::Found(_) => Button::new("download-update")
            .primary()
            .label("Download")
            .on_click(move |_, _, cx| {
                updater.update(cx, |it, cx| it.download(update.clone(), cx));
            }),
        _ => Button::new("download-update")
            .primary()
            .label("Downloading…")
            .disabled(true),
    })
}

/// How it is going with updates, in words.
fn state_line(words: SharedString, cx: &App) -> AnyElement {
    div()
        .id("update-state")
        .role(Role::Status)
        .aria_label(words.clone())
        // Always there, so nothing moves when it says something.
        .min_h_5()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .child(words)
        .test_support()
        .into_any_element()
}

/// Opens "About Jirst". With `checks` it looks for an update right away.
pub fn open_about(shell: WeakEntity<Shell>, checks: bool, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        if let Some(updater) = of(cx) {
            cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        }
        let mut about = About {
            shell,
            found: BUILT.into(),
            looking: None,
        };
        if checks {
            about.look(cx);
        }
        about
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .bg(cx.roles().menu)
            .title("About Jirst")
            .entrance(DialogEntrance::None)
            .w(px(400.))
            .child(view.clone())
    });
}

struct About {
    shell: WeakEntity<Shell>,
    /// In a Jirst that someone built: what there is to say, and the look for a newer version.
    found: SharedString,
    looking: Option<Task<()>>,
}

const BUILT: &str = "Someone built this one. It doesn't update itself, and keeps its files apart \
    from the installed Jirst.";

impl About {
    fn look(&mut self, cx: &mut Context<Self>) {
        if let Some(updater) = of(cx) {
            return updater.update(cx, |it, cx| it.look(true, cx));
        }
        // It only looks, so it needs no folder.
        let Some(updates) = Updates::of_any(Path::new("")) else {
            return;
        };
        let found = cx.background_spawn(async move { updates.check() });
        self.found = CHECKING.into();
        self.looking = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.found = in_a_built_one(found);
                this.looking = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn in_a_built_one(found: Result<Option<Update>, UpdateError>) -> SharedString {
    match found {
        Ok(Some(it)) => format!("Jirst {} is out. \"All versions\" has it.", it.version).into(),
        Ok(None) => format!("Nothing newer than {} is out.", Version::this()).into(),
        Err(error) => error.to_string().into(),
    }
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updater = of(cx);
        let words = match &updater {
            Some(it) => it.read(cx).words(),
            None => self.found.clone(),
        };
        let is_busy = match &updater {
            Some(it) => matches!(it.read(cx).state, State::Looking),
            None => self.looking.is_some(),
        };
        let step = updater.and_then(|it| next_step(it, self.shell.clone(), cx));
        let button = step.unwrap_or_else(|| {
            Button::new("check-for-updates")
                .label("Check for updates")
                .disabled(is_busy)
                .on_click(cx.listener(|this, _, _, cx| this.look(cx)))
        });
        let shell = self.shell.clone();
        let news = Button::new("open-whats-new")
            .link()
            .small()
            .label("What's new")
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let shell = shell.clone();
                window.defer(cx, move |window, cx| open(shell, window, cx));
            });
        v_flex()
            .pt_2()
            .gap_4()
            .child(
                h_flex()
                    .gap_4()
                    .child(img(LOGO).size_12().flex_shrink_0())
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(title(div()).child(NAME))
                            .child(format!("Version {}", Version::this())),
                    ),
            )
            .child(state_line(words, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .child(button)
                    .child(news)
                    .child(web_link("releases", "All versions", PAGES)),
            )
    }
}

struct WhatsNew {
    shell: WeakEntity<Shell>,
    /// Those of this Jirst, newest first.
    editions: Vec<Edition>,
    /// Which of those show everything.
    is_open: Vec<bool>,
    has_update: bool,
}

impl WhatsNew {
    fn new(shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> WhatsNew {
        let updater = of(cx);
        let has_update = updater
            .as_ref()
            .is_some_and(|it| it.read(cx).state.update().is_some());
        if let Some(updater) = updater {
            cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        }
        let editions = whats_new::all();
        let first = usize::from(!has_update);
        let is_open = (0..editions.len()).map(|at| at < first).collect();
        WhatsNew {
            shell,
            editions,
            is_open,
            has_update,
        }
    }

    /// The update, with the one thing to do about it.
    fn update(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let updater = of(cx)?;
        let state = updater.read(cx).state.clone();
        let update = state.update()?.clone();
        let words = match state {
            // Its version is right above it.
            State::Ready(_) => "It goes in when you start Jirst again.".into(),
            _ => updater.read(cx).words(),
        };
        let button = next_step(updater, self.shell.clone(), cx)?;
        let by_hand = matches!(state, State::Failed(..))
            .then(|| web_link("download-by-hand", "Download it from GitHub", PAGE));
        let roles = cx.roles();
        let version = format!("Jirst {}", update.version);
        Some(
            v_flex()
                .id("update")
                .role(Role::Group)
                .aria_label(version.clone())
                .gap_5()
                .child(
                    h_flex()
                        .gap_4()
                        .p_4()
                        .rounded(cx.theme().radius_lg)
                        .bg(roles.selected)
                        .child(img(LOGO).size_10().flex_shrink_0())
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(title(div()).child(version))
                                .child(div().text_sm().child(words))
                                .children(by_hand.map(|it| h_flex().child(it))),
                        )
                        .child(div().flex_shrink_0().child(button)),
                )
                .child(notes("update", &Notes::read(&update.notes), cx))
                .test_support()
                .into_any_element(),
        )
    }

    fn edition(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let (edition, is_open) = (&self.editions[at], self.is_open[at]);
        let name: SharedString = match edition.version {
            Some(version) => format!("Jirst {version}").into(),
            None => "In the next version".into(),
        };
        let date = edition.date.map(releases::date);
        let icon = match is_open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let muted = cx.roles().text_muted;
        let id = SharedString::from(format!("edition-{at}"));
        let head = Button::new(id.clone())
            .ghost()
            .w_full()
            .px_2()
            .toggled(is_open)
            .accessibility_label(name.clone())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(Icon::new(icon).xsmall().text_color(muted))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    .children(date.map(|it| div().text_sm().text_color(muted).child(it))),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.is_open[at] = !this.is_open[at];
                cx.notify();
            }));
        v_flex()
            .gap_3()
            .child(div().mx(px(-8.)).child(head))
            .when(is_open, |it| it.child(notes(&id, &edition.notes, cx)))
            .into_any_element()
    }
}

impl Render for WhatsNew {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let update = self.has_update.then(|| self.update(cx)).flatten();
        let editions = (0..self.editions.len()).map(|at| self.edition(at, cx));
        let editions: Vec<_> = editions.collect();
        v_flex().pt_2().gap_5().children(update).children(editions)
    }
}

/// What matters most as cards, two next to each other, and the rest as lines.
fn notes(id: &str, notes: &Notes, cx: &App) -> AnyElement {
    let roles = cx.roles();
    let parts = notes.parts.iter().map(|part| {
        let color = match &*part.name {
            "New" => roles.accent_text,
            "Better" => roles.info,
            _ => roles.text_muted,
        };
        let (cards, lines): (Vec<_>, Vec<_>) = part.lines.iter().partition(|it| it.title.is_some());
        let card = |line: &Line| {
            let title = line.title.clone().unwrap_or_default();
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .p_3()
                .rounded(cx.theme().radius)
                .bg(roles.sunken)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(roles.text_muted).child(line.text.clone()))
        };
        let rows = cards.chunks(2).map(|pair| {
            let alone = pair.len() == 1 && cards.len() > 1;
            h_flex()
                .items_stretch()
                .gap_2()
                .children(pair.iter().map(|it| card(it)))
                // As wide as the ones above it.
                .when(alone, |it| it.child(div().flex_1()))
        });
        let line = |line: &Line| {
            h_flex()
                .items_start()
                .gap_2()
                .child(div().text_color(color).child("•"))
                .child(div().flex_1().min_w_0().child(line.text.clone()))
        };
        let name = SharedString::from(part.name.clone());
        v_flex()
            .id(SharedString::from(format!("{id}-{name}")))
            .role(Role::Group)
            .aria_label(name.clone())
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(name),
            )
            .children(rows)
            .children(lines.into_iter().map(line))
    });
    let intro = (!notes.intro.is_empty()).then(|| div().child(notes.intro.clone()));
    v_flex()
        .gap_4()
        .text_sm()
        .children(intro)
        .children(parts)
        .into_any_element()
}

/// The part of the personal settings about this Jirst.
pub fn settings(shell: WeakEntity<Shell>, cx: &App) -> AnyElement {
    let version = format!("Version {}", Version::this());
    let news = Button::new("open-whats-new")
        .link()
        .small()
        .label("What's new")
        .on_click(move |_, window, cx| {
            window.close_dialog(cx);
            let shell = shell.clone();
            window.defer(cx, move |window, cx| open(shell, window, cx));
        });
    let first = h_flex().gap_3().child(version).child(news);
    let Some(updater) = of(cx) else {
        return group("Updates", cx).child(first).into_any_element();
    };
    let now = updater.read(cx);
    let is_busy = matches!(now.state, State::Looking | State::Downloading(_));
    let (switched, looked) = (updater.clone(), updater.clone());
    let automatic = Switch::new("update-automatically")
        .label("Update automatically")
        .checked(now.is_automatic())
        .on_change(move |is_on: &bool, _, cx| {
            switched.update(cx, |it, cx| it.set_automatic(*is_on, cx));
        });
    let look = Button::new("check-for-updates")
        .link()
        .small()
        .label("Check for updates")
        .disabled(is_busy)
        .on_click(move |_, _, cx| looked.update(cx, |it, cx| it.look(true, cx)));
    let words = now.words();
    group("Updates", cx)
        .child(first)
        .child(h_flex().gap_3().child(automatic).child(look))
        .child(state_line(words, cx))
        .into_any_element()
}

/// Below the sidebar, only while there is something to do.
pub fn button(shell: WeakEntity<Shell>, cx: &App) -> Option<AnyElement> {
    let (icon, label) = of(cx)?.read(cx).button()?;
    let button = Button::new("update-jirst")
        .w_full()
        .icon(icon)
        .label(label)
        .on_click(move |_, window, cx| open(shell.clone(), window, cx));
    Some(div().p_2().child(button).into_any_element())
}
