//! Changes in the content tree: another place, another title, copies, the trash and the archive. And
//! the questions before them: what happens to what is below, and who can see it afterwards.

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    rc::Rc,
    time::Duration,
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, IntoElement, Render, Role, SharedString,
    Task, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        live_region::LiveRegion,
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, Kind, Life, Store, WikiEvent,
        edits::{
            Agreed, Audience, CopyWith, NotNow, Target as Goal, TreeChange, WikiEdit, WikiState,
            title_taken_text,
        },
    },
};

use super::{
    actions::{PUBLISH_FIRST, Refusal, Target, plainly},
    copy::WikiCopy,
    drafts::untitled,
    edit::{NOT_NOW, TO_UNDO, to_undo},
    links::look_of,
    manage::items,
    page::has_text,
    pick,
    tree::{Step, Tree},
    tree_view::TreeView,
};
use crate::{shell::Shell, theme::ActiveRoles, ui::name};

/// How long a warning is there before Enter agrees to it.
const NOTICED_AFTER: Duration = Duration::from_millis(500);

/// More than this isn't named in a question.
const NAMED: usize = 5;

// Whether something can be done.

fn no_change(it: &Target, home: &'static str) -> Option<&'static str> {
    match it.is_home() {
        true => Some(home),
        false => it.no_change(),
    }
}

pub fn no_rename(it: &Target) -> Option<&'static str> {
    match is_new(it.content.id) {
        true => Some("Change the title in the draft itself"),
        false => it.no_change(),
    }
}

pub fn no_move(it: &Target) -> Option<&'static str> {
    no_change(it, "The overview of a space has no other place")
}

pub fn no_copy(it: &Target) -> Option<&'static str> {
    match (it.content.kind, it.content.status) {
        (Kind::Blog, _) => Some("Confluence can only copy a blog post in the browser"),
        (_, Life::Archived) => Some("This is archived"),
        (_, Life::Trashed) => Some("This is in the trash"),
        _ => it.is_unpublished().then_some(PUBLISH_FIRST),
    }
}

pub fn no_archive(it: &Target) -> Option<&'static str> {
    match it.is_unpublished() {
        true => Some(PUBLISH_FIRST),
        false => no_change(it, "The overview of a space can't be archived"),
    }
}

/// The same of several, where only pages can go.
pub fn no_archive_of(it: &Target) -> Option<&'static str> {
    match it.content.kind {
        Kind::Page => no_archive(it),
        _ => Some("Only pages can be archived"),
    }
}

pub fn no_trash(it: &Target) -> Option<&'static str> {
    if it.is_home() {
        return Some("The overview of a space can't be deleted");
    }
    if it.content.status == Life::Trashed {
        return Some("This is in the trash already");
    }
    let may = it.content.operations.as_ref();
    let may = may.is_none_or(|it| it.iter().any(|it| it == "delete"));
    (!may && !it.is_unpublished()).then_some("Confluence doesn't let you delete this")
}

/// The same of several. A draft goes for good, with a question of its own.
pub fn no_trash_of(it: &Target) -> Option<&'static str> {
    match it.is_unpublished() {
        true => Some("A draft can only be deleted by itself"),
        false => no_trash(it),
    }
}

// Who can see it.

enum Seen {
    /// There is no change to look at yet.
    Nothing,
    Looking,
    /// Nobody who couldn't see it before.
    Nobody,
    /// It is looked at once more before it goes.
    Later(&'static str),
    More {
        found: Vec<Audience>,
        names: Vec<SharedString>,
        more: usize,
    },
}

/// Who can see something after a change and couldn't before.
pub struct Viewers {
    seen: Seen,
    /// A warning was there long enough to read that there is one.
    is_noticed: bool,
    asking: Task<()>,
}

/// The titles of all that more people will see, the first ones, and how many others.
fn names_of(store: &Store, found: &[Audience]) -> Result<(Vec<SharedString>, usize), StoreError> {
    let mut all = Vec::new();
    for audience in found {
        for id in store.opened(audience)? {
            if !all.contains(&id) {
                all.push(id);
            }
        }
    }
    let more = all.len().saturating_sub(NAMED);
    let mut names = Vec::new();
    for id in all.into_iter().take(NAMED) {
        let title = store.content(id)?.map(|it| untitled(&it.title));
        names.push(title.unwrap_or("Something that isn't in Jirst".into()));
    }
    Ok((names, more))
}

impl Viewers {
    pub fn new() -> Viewers {
        Viewers {
            seen: Seen::Nothing,
            is_noticed: true,
            asking: Task::ready(()),
        }
    }

    /// Of an edit that found it right before it went.
    fn of(edit: &WikiEdit, copy: &WikiCopy) -> Viewers {
        let found = edit.asks();
        let names = copy.read(|store| names_of(store, &found));
        let (names, more) = names.ok().flatten().unwrap_or_default();
        Viewers {
            seen: Seen::More { found, names, more },
            is_noticed: true,
            asking: Task::ready(()),
        }
    }

    /// Asks Confluence about another change, away from the screen.
    pub fn look(&mut self, change: Option<TreeChange>, shell: &Shell, cx: &mut Context<Self>) {
        self.is_noticed = true;
        let Some(change) = change else {
            (self.seen, self.asking) = (Seen::Nothing, Task::ready(()));
            return cx.notify();
        };
        self.seen = Seen::Looking;
        cx.notify();
        let (away, ask) = (shell.wiki.copy.away(), shell.ask_around());
        let asking = cx.background_spawn(async move {
            let offline = "Jirst has no connection, so it looks who can see this before it goes.";
            let later = "Jirst can't see now who can see this, so it looks again before it goes.";
            let weighing = away.read(|store| store.weigh(&change, Utc::now()));
            let (Ok(Some(weighing)), Some(ask)) = (weighing, ask) else {
                return Seen::Later(later);
            };
            match ask.audience(&weighing) {
                Ok(found) if found.is_empty() => Seen::Nobody,
                Ok(found) => {
                    let names = away.read(|store| names_of(store, &found));
                    let (names, more) = names.ok().flatten().unwrap_or_default();
                    Seen::More { found, names, more }
                }
                Err(Asked::Offline) => Seen::Later(offline),
                Err(_) => Seen::Later(later),
            }
        });
        // Another change stops this one.
        self.asking = cx.spawn(async move |this, cx| {
            let seen = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.seen = seen;
                this.is_noticed = !this.shows_more();
                cx.notify();
            });
            cx.background_executor().timer(NOTICED_AFTER).await;
            let _ = this.update(cx, |this, _| this.is_noticed = true);
        });
    }

    /// An Enter that comes together with the warning was meant for what was there before it.
    pub fn is_noticed(&self) -> bool {
        self.is_noticed
    }

    /// What someone who read this agrees to.
    pub fn agreed(&self, keeps: bool) -> Agreed {
        match &self.seen {
            Seen::More { found, .. } if keeps => Agreed::Keep(found.clone()),
            Seen::More { found, .. } => Agreed::Open(found.clone()),
            _ => Agreed::NotAsked,
        }
    }

    pub fn can_keep(&self) -> bool {
        match &self.seen {
            Seen::More { found, .. } => found.iter().any(Audience::can_be_kept),
            _ => false,
        }
    }

    pub fn shows_more(&self) -> bool {
        matches!(self.seen, Seen::More { .. })
    }

    fn words(&self) -> SharedString {
        match &self.seen {
            Seen::Nothing => "".into(),
            Seen::Looking => "Looking who can see this…".into(),
            Seen::Nobody => "Nobody else gets to see this.".into(),
            Seen::Later(why) => (*why).into(),
            Seen::More { found, .. } => {
                let is_known = found.iter().all(Audience::is_known);
                let is_elsewhere = found.iter().any(|it| it.before.space != it.after.space);
                match (is_known, is_elsewhere) {
                    (false, _) => "Jirst can't see who could see this before. More people may see:",
                    (_, true) => "It goes to another space, so other people can see:",
                    _ => "More people can see this afterwards:",
                }
                .into()
            }
        }
    }
}

impl Render for Viewers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let words = self.words();
        let (names, more) = match &self.seen {
            Seen::More { names, more, .. } => (names.clone(), *more),
            _ => (Vec::new(), 0),
        };
        let mut said = vec![words.to_string()];
        said.extend(names.iter().map(|it| it.to_string()));
        if more > 0 {
            said.push(format!("and {more} more"));
        }
        let lines = names.into_iter().enumerate().map(|(at, title)| {
            let line = div().id(("seen", at)).min_w_0();
            line.child(name("seen-title", format!("· {title}")))
        });
        let is_warning = self.shows_more();
        v_flex()
            .id("viewers")
            .role(Role::Group)
            .aria_label(said.join(" "))
            .test_support()
            // Room for one line, so an answer that is nobody moves nothing.
            .min_h_9()
            .text_sm()
            .text_color(roles.text_muted)
            .when(is_warning, |it| {
                it.p_2()
                    .rounded_md()
                    .bg(roles.warning_tint)
                    .text_color(roles.text)
            })
            // Said when it comes, because the keyboard is on the button by then.
            .child(
                div()
                    .absolute()
                    .size_0()
                    .overflow_hidden()
                    .child(LiveRegion::new("viewers-said", said.join(" "))),
            )
            .child(div().py_1().child(words))
            .children(lines)
            .children((more > 0).then(|| div().child(format!("and {more} more"))))
    }
}

/// The buttons below such a question. "Keep it restricted" comes at the left of the others, so
/// those stay where they are.
pub fn answers<V: 'static>(
    viewers: &Entity<Viewers>,
    yes: Button,
    keep: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> gpui_kit::Div {
    let keep = viewers.read(cx).can_keep().then(|| {
        Button::new("keep-restricted")
            .label("Keep it restricted")
            .on_click(cx.listener(move |this, _, window, cx| keep(this, window, cx)))
    });
    h_flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .children(keep)
        .child(
            Button::new("cancel-change")
                .label("Cancel")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(yes)
}

/// Where something in the tree goes.
pub enum To {
    At(Goal),
    /// One place from where it is when its turn comes, so that pressing a key twice moves it twice.
    Step(Step),
}

impl To {
    /// The inner error says why there is nowhere to go, such as below the last one.
    fn goal(self, store: &Store, ids: &[u64]) -> Result<Result<Goal, &'static str>, Refusal> {
        let step = match self {
            To::At(goal) => return Ok(Ok(goal)),
            To::Step(step) => step,
        };
        let not_now = |_| Refusal::Said(NOT_NOW.into());
        let gone = || Refusal::Said("This isn't in the tree any more".into());
        let first = ids.first().ok_or_else(gone)?;
        let space = store
            .place_of(*first)
            .map_err(not_now)?
            .ok_or_else(gone)?
            .space;
        let home = store.space(space).map_err(not_now)?.and_then(|it| it.home);
        let tree = Tree::new(store.tree(space).map_err(not_now)?, home, Vec::new());
        let ids = tree.tops(ids);
        Ok(tree.step(&ids, step).map(|(parent, before)| Goal {
            space,
            parent,
            before,
        }))
    }
}

/// How a move reads afterwards.
fn moved_text(store: &Store, before: &[(u64, Goal)], to: &Goal) -> Result<String, StoreError> {
    let title = |id: u64| {
        let title = store.shown_title(id)?.map(|it| untitled(&it));
        Ok::<_, StoreError>(title.unwrap_or("this".into()))
    };
    let name = match before {
        [(id, _)] => title(*id)?.to_string(),
        all => format!("{} items", all.len()),
    };
    let is_there = |from: &Goal| from.space == to.space && from.parent == to.parent;
    if before.iter().all(|(_, from)| is_there(from)) {
        return Ok(format!("Moved {name}"));
    }
    let space = store.space(to.space)?;
    let home = space.as_ref().and_then(|it| it.home);
    Ok(match to.parent {
        None if home.is_some() => {
            format!("Hid {name} from the tree. It is under Other content now")
        }
        Some(id) if home != Some(id) => format!("Moved {name} into {}", title(id)?),
        _ => {
            let space = space.map_or(String::new(), |it| it.name);
            format!("Moved {name} to the top of {space}")
        }
    })
}

// The question before something goes.

type Change = Rc<dyn Fn(bool) -> TreeChange>;
type Act = Rc<dyn Fn(&mut Shell, bool, Agreed, &mut Window, &mut Context<Shell>)>;

struct Question {
    shell: WeakEntity<Shell>,
    words: Vec<SharedString>,
    /// What doesn't go: without what can go along, and with it.
    stays: [Option<SharedString>; 2],
    /// What can go along, and whether it does.
    also: Option<(SharedString, bool)>,
    yes: &'static str,
    /// `None` for an edit that found it itself.
    change: Option<Change>,
    act: Act,
    viewers: Entity<Viewers>,
    focus: FocusHandle,
}

struct Words {
    title: String,
    lines: Vec<SharedString>,
    stays: [Option<SharedString>; 2],
    also: Option<SharedString>,
    yes: &'static str,
}

impl Question {
    fn open(
        words: Words,
        viewers: Viewers,
        change: Option<Change>,
        act: Act,
        shell: &mut Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let this = cx.weak_entity();
        let viewers = cx.new(|_| viewers);
        if let Some(change) = &change {
            let change = change(false);
            viewers.update(cx, |it, cx| it.look(Some(change), shell, cx));
        }
        let focus = cx.focus_handle();
        let title = words.title.clone();
        let question = cx.new(|cx| {
            cx.observe(&viewers, |_, _, cx| cx.notify()).detach();
            Question {
                shell: this,
                words: words.lines,
                stays: words.stays,
                also: words.also.map(|it| (it, false)),
                yes: words.yes,
                change,
                act,
                viewers,
                focus: focus.clone(),
            }
        });
        pick::dialog(title.into(), 460., question, window, cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
    }

    fn turn_also(&mut self, cx: &mut Context<Self>) {
        let Some((_, on)) = &mut self.also else {
            return;
        };
        *on = !*on;
        let change = self.change.as_ref().map(|it| it(*on));
        let (shell, viewers) = (self.shell.clone(), self.viewers.clone());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                viewers.update(cx, |it, cx| it.look(change, shell, cx));
            });
        });
        cx.notify();
    }

    fn go(&mut self, keeps: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !keeps && !self.viewers.read(cx).is_noticed() {
            return;
        }
        let agreed = self.viewers.read(cx).agreed(keeps);
        let also = self.also.as_ref().is_some_and(|it| it.1);
        window.close_dialog(cx);
        let (shell, act) = (self.shell.clone(), self.act.clone());
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, also, agreed, window, cx));
        });
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let with_also = self.also.as_ref().is_some_and(|it| it.1);
        let stays = &self.stays[usize::from(with_also)];
        let lines = self.words.iter().chain(stays);
        let lines = lines.map(|it| div().child(it.clone()));
        let also = self.also.clone().map(|(text, on)| {
            Checkbox::new("also")
                .label(text)
                .checked(on)
                .on_click(cx.listener(|this, _: &bool, _, cx| this.turn_also(cx)))
        });
        let yes = Button::new("change-tree");
        let yes = match self.yes {
            "Delete" | "Archive" => yes.danger(),
            _ => yes.primary(),
        };
        let yes = yes
            .label(self.yes)
            // So Enter does it.
            .track_focus(&self.focus)
            .on_click(cx.listener(|this, _, window, cx| this.go(false, window, cx)));
        let viewers = self.viewers.clone();
        let keep = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.go(true, window, cx);
        };
        v_flex()
            .gap_3()
            .text_sm()
            .child(v_flex().gap_1().children(lines))
            .children(also)
            .child(viewers.clone())
            .child(answers(&viewers, yes, keep, cx))
    }
}

/// Something below a heading of a dialog.
pub fn part(label: &'static str, it: impl IntoElement) -> AnyElement {
    let name = div().text_sm().font_weight(FontWeight::SEMIBOLD);
    v_flex()
        .gap_1()
        .child(name.child(label))
        .child(it)
        .into_any_element()
}

fn pages(count: usize) -> String {
    match count {
        1 => "1 page".into(),
        count => format!("{count} pages"),
    }
}

/// What is in some of the tree, for a question about it.
#[derive(Default)]
struct Below {
    title: String,
    /// What moves up. Without what goes itself.
    direct: usize,
    /// All pages below, which can go along to the archive.
    pages: Vec<u64>,
    /// Something below isn't a page, so that can't.
    has_others: bool,
    /// What only the browser brings back from the trash.
    is_for_good: bool,
    /// Confluence brings it back as a page that isn't archived.
    is_archived: bool,
}

impl Below {
    fn read(store: &Store, ids: &[u64]) -> Result<Below, StoreError> {
        let mut all = Below::default();
        let mut trees = HashMap::new();
        let (chosen, mut seen) = (ids.iter().collect::<HashSet<_>>(), HashSet::new());
        for id in ids {
            let Some(it) = store.content(*id)? else {
                continue;
            };
            all.title = untitled(&it.title).to_string();
            all.is_for_good |= matches!(it.kind, Kind::Whiteboard | Kind::Database);
            let tree = match trees.entry(it.space) {
                Entry::Occupied(it) => it.into_mut(),
                Entry::Vacant(at) => at.insert(store.tree(it.space)?),
            };
            all.is_archived |= tree.archived.iter().any(|it| it.id == *id);
            let rows = tree.rows.iter().chain(&tree.other);
            let mut rows = rows.skip_while(|row| row.id != *id);
            let Some(top) = rows.next() else { continue };
            for row in rows.take_while(|row| row.level > top.level) {
                if chosen.contains(&row.id) || !seen.insert(row.id) {
                    continue;
                }
                all.direct += usize::from(row.parent.is_some_and(|it| chosen.contains(&it)));
                if row.kind == Kind::Page && row.status == Life::Current {
                    all.pages.push(row.id);
                } else {
                    all.has_others = true;
                }
            }
        }
        Ok(all)
    }

    /// "Rounding", or "3 items".
    fn name(&self, ids: &[u64]) -> String {
        match ids.len() {
            1 => self.title.clone(),
            count => format!("{count} items"),
        }
    }

    fn moves_up(&self) -> Option<SharedString> {
        match self.direct {
            0 => None,
            1 => Some("What is directly below it stays, and moves up one level.".into()),
            count => Some(
                format!("The {count} items directly below it stay, and move up one level.").into(),
            ),
        }
    }
}

/// The moment for changes of this many things. More than one are a batch, see [`Store::start_batch`].
fn begin(store: &mut Store, what: &str, count: usize) -> Result<DateTime<Utc>, Refusal> {
    let now = Utc::now();
    if count > 1 {
        plainly(store.start_batch(what, count, now).map(Ok))?;
    }
    Ok(now)
}

fn restore_all(store: &mut Store, ids: &[u64], agreed: &Agreed) -> Result<(), Refusal> {
    let now = begin(store, "restore", ids.len())?;
    for id in ids {
        plainly(store.restore(*id, agreed, now))?;
    }
    Ok(())
}

impl Shell {
    /// Changes the tree in the background, and shows it in these spaces.
    pub(super) fn change_tree<T: Send + 'static>(
        &mut self,
        (id, spaces): (u64, Vec<u64>),
        act: impl FnOnce(&mut Store) -> Result<T, Refusal> + Send + 'static,
        then: impl FnOnce(&mut Shell, T, &mut Window, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.change_around(id, move |store, _| act(store), cx);
        let window = self.window;
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| match done {
                    Ok(done) => {
                        for space in spaces {
                            shell.on_wiki(WikiEvent::Tree(space), cx);
                        }
                        then(shell, done, window, cx);
                    }
                    Err(why) => shell.say_not_changed(&why, cx),
                })
            });
        })
        .detach();
    }

    fn space_of(&self, id: u64) -> Option<u64> {
        let read = self.wiki.copy.read(|store| store.space_shown(id));
        read.ok().flatten().flatten()
    }

    /// Those of a list can be in several.
    fn spaces_at(&self, ids: &[u64]) -> HashMap<u64, u64> {
        let all = ids.iter().filter_map(|id| Some((*id, self.space_of(*id)?)));
        all.collect()
    }

    fn title_of(&self, id: u64) -> SharedString {
        let read = self.wiki.copy.read(|store| store.shown_title(id));
        let title = read.ok().flatten().flatten().map(|it| untitled(&it));
        title.unwrap_or("this".into())
    }

    /// Moves these, in the order of the tree. "Undo" puts them back.
    pub(super) fn move_content(
        &mut self,
        ids: Vec<u64>,
        to: To,
        agreed: Agreed,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = ids.first().copied() else {
            return;
        };
        let mut spaces: Vec<u64> = self.spaces_at(&ids).into_values().collect();
        if let To::At(goal) = &to {
            spaces.push(goal.space);
        }
        spaces.sort();
        spaces.dedup();
        let act = move |store: &mut Store| {
            let goal = match to.goal(store, &ids)? {
                Ok(goal) => goal,
                Err(why) => return Ok(Err(why)),
            };
            let before = plainly(store.places_of(&ids).map(Ok))?;
            let said = plainly(moved_text(store, &before, &goal).map(Ok))?;
            let now = begin(store, "move", ids.len())?;
            plainly(store.move_to(&ids, &goal, &agreed, now))?;
            let after = plainly(store.places_of(&ids).map(Ok))?;
            Ok(Ok((before, after, said)))
        };
        let about = (first, spaces.clone());
        type Places = Vec<(u64, Goal)>;
        type Done = Result<(Places, Places, String), &'static str>;
        let then = move |shell: &mut Shell, done: Done, _: &mut Window, cx: &mut Context<Shell>| {
            let (before, after, said) = match done {
                Ok(done) => done,
                Err(why) => return shell.say(why.into(), cx),
            };
            let space = after.first().map_or(0, |it| it.1.space);
            shell.follow_moved(first, space, cx);
            let time = to_undo(before.len());
            let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                let (before, after) = (before.clone(), after.clone());
                let was_in = before.first().map_or(space, |it| it.1.space);
                let back = move |store: &mut Store| {
                    // The last one first, because each goes in front of the one behind it. One that
                    // can't doesn't stop the others.
                    let now = begin(store, "undo", before.len())?;
                    let elsewhere = plainly(store.moved_since(&before, &after).map(Ok))?;
                    let mut stay = Vec::new();
                    let mut behind: HashMap<u64, Option<u64>> = HashMap::new();
                    for (id, place) in before.iter().rev() {
                        let mut place = place.clone();
                        // What it goes in front of can be one that stays. Then it is the next one.
                        while let Some(next) = place.before.and_then(|it| behind.get(&it)) {
                            place.before = *next;
                        }
                        // Someone moved it again since, here or in Confluence.
                        let to = if elsewhere.contains(id) {
                            Err(Refusal::Said("This has moved again since".into()))
                        } else {
                            plainly(store.move_to(&[*id], &place, &Agreed::NotAsked, now))
                        };
                        if let Err(why) = to {
                            behind.insert(*id, place.before);
                            stay.push(why);
                        }
                    }
                    let count = stay.len();
                    match stay.into_iter().next() {
                        Some(why) if count == before.len() => Err(why),
                        Some(why) => Ok(Some(format!("{count} of {} stay: {why}", before.len()))),
                        None => Ok(None),
                    }
                };
                let then = move |shell: &mut Shell,
                                 stay: Option<String>,
                                 _: &mut Window,
                                 cx: &mut Context<Shell>| {
                    shell.follow_moved(first, was_in, cx);
                    if let Some(stay) = stay {
                        shell.say(stay, cx);
                    }
                };
                shell.change_tree((first, spaces.clone()), back, then, cx);
            };
            shell.say_with_undo_for((time, first), "undo-move", said, undo, cx);
        };
        self.change_tree(about, act, then, cx);
    }

    /// The tree shows where it is now, when that is in the open space.
    fn follow_moved(&self, id: u64, space: u64, cx: &mut Context<Self>) {
        if let Some(tree) = &self.wiki.tree {
            tree.update(cx, |tree, cx| {
                if tree.space() == Some(space) {
                    tree.moved(id, cx);
                }
            });
        }
    }

    /// Gives a page another title. What someone writes on it stays a draft.
    pub(super) fn rename_content(&mut self, id: u64, title: String, cx: &mut Context<Self>) {
        let space = self.target(id).map(|it| it.content.space);
        let spaces: Vec<u64> = space.into_iter().collect();
        let to = title.clone();
        let act = move |store: &mut Store| {
            let was = plainly(store.shown_title(id).map(Ok))?.unwrap_or_default();
            plainly(store.rename(id, &to, Utc::now()).map(Ok))?;
            Ok(was)
        };
        let about = (id, spaces.clone());
        let then =
            move |shell: &mut Shell, was: String, _: &mut Window, cx: &mut Context<Shell>| {
                let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                    let was = was.clone();
                    let back = move |store: &mut Store| {
                        plainly(store.rename(id, &was, Utc::now()).map(Ok)).map(drop)
                    };
                    shell.change_tree((id, spaces.clone()), back, |_, (), _, _| {}, cx);
                };
                let said = format!("Renamed to {title}");
                shell.say_with_undo_for((TO_UNDO, id), "undo-rename", said, undo, cx);
            };
        self.change_tree(about, act, then, cx);
    }

    /// Why this can't be the title of that. `None` when it can.
    pub(super) fn no_title(
        &self,
        (kind, space): (Kind, u64),
        title: &str,
        except: u64,
    ) -> Option<String> {
        let why = self.no_titles(space, &[(kind, title.to_string())], except);
        why.map(|it| it.1)
    }

    /// The first of these that can't be a title in that space, and why.
    // ponytail: reads every title of the space, some 10 ms for 20,000. In the background when
    // typing feels slow.
    pub(super) fn no_titles(
        &self,
        space: u64,
        titles: &[(Kind, String)],
        except: u64,
    ) -> Option<(usize, String)> {
        let wrong = |title: &String| match title.trim().chars().count() {
            0 => Some("Give it a title first"),
            256.. => Some("A title has at most 255 characters"),
            _ => None,
        };
        let mut all = titles.iter().enumerate();
        if let Some(why) = all.find_map(|(at, it)| Some((at, wrong(&it.1)?.into()))) {
            return Some(why);
        }
        let read = self.wiki.copy.read(|store| {
            let taken = store.first_taken(space, titles, except)?;
            let name = store.space(space)?.map_or(String::new(), |it| it.name);
            Ok(taken.map(|(at, _)| (at, title_taken_text(titles[at].0, &name))))
        });
        match read {
            Ok(why) => why.flatten(),
            Err(_) => Some((0, NOT_NOW.into())),
        }
    }

    /// "Delete" of one or more. Something with nothing below it goes at once, with an "Undo".
    pub(super) fn ask_trash(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if let [id] = ids[..] {
            let it = self.target(id);
            if it.as_ref().is_some_and(Target::is_unpublished) {
                let has_text = it.is_some_and(|it| has_text(it.content.kind));
                return match has_text {
                    true => self.delete_any_draft(id, window, cx),
                    false => self.delete_unmade(id, cx),
                };
            }
        }
        let read = self.wiki.copy.read(|store| Below::read(store, &ids));
        let Ok(Some(below)) = read else {
            return self.say(NOT_NOW.into(), cx);
        };
        let is_undone = !below.is_for_good && !below.is_archived;
        if ids.len() == 1 && below.direct == 0 && is_undone {
            return self.trash_content(ids, Agreed::NotAsked, cx);
        }
        let (goes, it) = match ids.len() {
            1 => ("It goes", "it"),
            _ => ("They go", "them"),
        };
        let mut lines: Vec<SharedString> = vec![match below.is_for_good {
            true => format!("{goes} to the trash of the space. Only the browser can bring a whiteboard or database back.").into(),
            false => format!("{goes} to the trash of the space, where you can bring {it} back.").into(),
        }];
        if below.is_archived {
            let text = "What is archived now comes back in the tree, and not in the archive.";
            lines.push(text.into());
        }
        let words = Words {
            title: format!("Delete {}?", below.name(&ids)),
            lines,
            stays: [below.moves_up(), None],
            also: None,
            yes: "Delete",
        };
        let all = ids.clone();
        let change: Change = Rc::new(move |_| TreeChange::Trash(all.clone()));
        let act: Act = Rc::new(move |shell, _, agreed, _, cx| {
            shell.trash_content(ids.clone(), agreed, cx);
        });
        Question::open(words, Viewers::new(), Some(change), act, self, window, cx);
    }

    /// One of several with another change that needs an answer stays, and the others go.
    fn trash_content(&mut self, ids: Vec<u64>, agreed: Agreed, cx: &mut Context<Self>) {
        let Some(first) = ids.first().copied() else {
            return;
        };
        let (count, title) = (ids.len(), self.title_of(first));
        let at = self.spaces_at(&ids);
        let mut spaces: Vec<u64> = at.values().copied().collect();
        spaces.sort();
        spaces.dedup();
        let read = self.wiki.copy.read(|store| Below::read(store, &ids));
        let read = read.ok().flatten();
        let is_for_good = read.is_some_and(|it| it.is_for_good || it.is_archived);
        let act = move |store: &mut Store| {
            let mut go = Vec::new();
            for id in &ids {
                if !plainly(store.needs_answer(*id).map(Ok))? {
                    go.push(*id);
                }
            }
            if go.is_empty() {
                // Then the store says why.
                go = ids;
            }
            let now = begin(store, "trash", go.len())?;
            plainly(store.trash(&go, &agreed, now))?;
            Ok(go)
        };
        let in_these = spaces.clone();
        let then = move |shell: &mut Shell,
                         went: Vec<u64>,
                         window: &mut Window,
                         cx: &mut Context<Shell>| {
            for id in &went {
                shell.content_went(*id, at.get(id).copied(), window, cx);
            }
            let mut said = match count {
                1 => format!("Deleted {title}"),
                _ => format!("Deleted {}", items(went.len())),
            };
            if went.len() < count {
                let stay = count - went.len();
                said += &format!(". {stay} of {count} stay: {}", NotNow::AnswerFirst);
            }
            if is_for_good {
                return shell.say(said, cx);
            }
            let time = to_undo(went.len());
            let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                shell.undo_trash(went.clone(), in_these.clone(), cx);
            };
            shell.say_with_undo_for((time, first), "undo-delete", said, undo, cx);
        };
        self.change_tree((first, spaces), act, then, cx);
    }

    /// It isn't in the tree any more, so no screen stays on it. An editor keeps what is in it.
    fn content_went(
        &mut self,
        id: u64,
        space: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor_of(id, cx).is_none() {
            self.close_content(id, space, window, cx);
        }
    }

    /// "Stop" can have kept some of them from going, and those are where they were.
    fn undo_trash(&mut self, ids: Vec<u64>, spaces: Vec<u64>, cx: &mut Context<Self>) {
        let Some(first) = ids.first().copied() else {
            return;
        };
        let act = move |store: &mut Store| {
            let mut back = Vec::new();
            for id in ids {
                if plainly(store.is_thrown(id).map(Ok))? {
                    back.push(id);
                }
            }
            restore_all(store, &back, &Agreed::NotAsked)?;
            Ok(back.len())
        };
        let then = |shell: &mut Shell, count: usize, _: &mut Window, cx: &mut Context<Shell>| {
            if count == 0 {
                shell.say("Nothing of this is in the trash".into(), cx);
            }
        };
        self.change_tree((first, spaces), act, then, cx);
    }

    /// Back from the trash, to where it was when Jirst knows that.
    pub(super) fn restore_content(
        &mut self,
        ids: Vec<u64>,
        space: u64,
        agreed: Agreed,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = ids.first().copied() else {
            return;
        };
        let act = move |store: &mut Store| restore_all(store, &ids, &agreed);
        self.change_tree((first, vec![space]), act, |_, (), _, _| {}, cx);
    }

    /// "Archive" of one or more pages, with what is below them when someone wants that.
    pub(super) fn ask_archive(
        &mut self,
        ids: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.wiki.copy.read(|store| Below::read(store, &ids));
        let Ok(Some(below)) = read else {
            return self.say(NOT_NOW.into(), cx);
        };
        let lines = vec![
            "It leaves the tree and quick search, and can still be read under Archived.".into(),
            "Only the browser can bring it back from there.".into(),
        ];
        let count = below.pages.len();
        let words = Words {
            title: format!("Archive {}?", below.name(&ids)),
            lines,
            stays: [
                below.moves_up(),
                below
                    .has_others
                    .then(|| "What isn't a page stays, and moves up.".into()),
            ],
            also: (count > 0).then(|| format!("Also archive the {} below it", pages(count)).into()),
            yes: "Archive",
        };
        let all: Rc<dyn Fn(bool) -> Vec<u64>> = Rc::new(move |also| {
            let more = below.pages.iter().filter(|_| also);
            ids.iter().chain(more).copied().collect()
        });
        let of = all.clone();
        let change: Change = Rc::new(move |also| TreeChange::Archive(of(also)));
        let act: Act = Rc::new(move |shell, also, agreed, _, cx| {
            shell.archive_content(all(also), agreed, cx);
        });
        Question::open(words, Viewers::new(), Some(change), act, self, window, cx);
    }

    fn archive_content(&mut self, ids: Vec<u64>, agreed: Agreed, cx: &mut Context<Self>) {
        let Some(first) = ids.first().copied() else {
            return;
        };
        let said = match &ids[..] {
            [id] => format!("Archived {}", self.title_of(*id)),
            all => format!("Archived {}", pages(all.len())),
        };
        let mut spaces: Vec<u64> = self.spaces_at(&ids).into_values().collect();
        spaces.sort();
        spaces.dedup();
        let act = move |store: &mut Store| {
            let now = begin(store, "archive", ids.len())?;
            plainly(store.archive(&ids, &agreed, now)).map(drop)
        };
        let then = move |shell: &mut Shell, (): (), _: &mut Window, cx: &mut Context<Shell>| {
            shell.say(said, cx);
        };
        self.change_tree((first, spaces), act, then, cx);
    }

    pub(super) fn copy_content(
        &mut self,
        content: &Content,
        to: Goal,
        with: CopyWith,
        agreed: Agreed,
        cx: &mut Context<Self>,
    ) {
        let (id, space) = (content.id, to.space);
        let title = untitled(&content.title);
        let is_trashed = content.status == Life::Trashed;
        let act = move |store: &mut Store| {
            plainly(store.copy(id, &to, &with, &agreed, Utc::now()))?;
            // One that couldn't come back would keep the copy waiting behind it.
            for edit in plainly(store.edits().map(Ok))? {
                let is_refused = matches!(edit.state, WikiState::Refused(_));
                if is_trashed && is_refused && edit.content == id && edit.step == "restore" {
                    plainly(store.drop_edit(edit.id))?;
                }
            }
            Ok(())
        };
        let then = move |shell: &mut Shell, (): (), _: &mut Window, cx: &mut Context<Shell>| {
            let said = format!("Copying {title}. It shows in the tree when Confluence has made it");
            shell.say(said, cx);
        };
        self.change_tree((id, vec![space]), act, then, cx);
    }

    /// For an edit that found more people right before it went.
    pub(super) fn answer_edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let read = self.wiki.copy.read(|store| store.edit(id));
        let edit = read.ok().flatten().flatten();
        let Some(edit) = edit.filter(|it| !it.asks().is_empty()) else {
            return self.say("This doesn't wait for you any more".into(), cx);
        };
        let content = edit.content;
        let title = self.title_of(content);
        let (title, yes) = match &*edit.step {
            "move" => (format!("Move {title}?"), "Move"),
            "copy" => (format!("Copy {title}?"), "Copy"),
            "archive" => ("Archive this?".to_string(), "Archive"),
            "restore" => (format!("Bring {title} back?"), "Restore"),
            _ => (format!("Delete {title}?"), "Delete"),
        };
        let words = Words {
            title,
            lines: vec!["Someone changed who can see this, or Jirst couldn't look before.".into()],
            stays: [None, None],
            also: None,
            yes,
        };
        let mut spaces: Vec<u64> = self.space_of(content).into_iter().collect();
        spaces.extend(edit.data["to"]["space"].as_u64());
        let viewers = Viewers::of(&edit, &self.wiki.copy);
        let act: Act = Rc::new(move |shell, _, agreed, _, cx| {
            let answer =
                move |store: &mut Store| plainly(store.answer_audience(id, &agreed).map(Ok));
            shell.change_tree((content, spaces.clone()), answer, |_, (), _, _| {}, cx);
        });
        Question::open(words, viewers, None, act, self, window, cx);
    }

    /// F2 and "Rename". What has no text can only get another title in the browser.
    pub(super) fn start_rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target(id) else {
            return;
        };
        if !has_text(target.content.kind) {
            let what = look_of(target.content.kind, false).1.to_lowercase();
            self.open_content_in_browser(id, cx);
            return self.say(format!("Only the browser can rename a {what}"), cx);
        }
        self.with_tree(window, cx, move |tree: &mut TreeView, window, cx| {
            tree.start_rename(id, window, cx);
        });
    }

    fn open_content_in_browser(&self, id: u64, cx: &mut Context<Self>) {
        let site = &self.session().credentials.site;
        let read = self.wiki.copy.read(|store| {
            let content = store.content(id)?;
            let space = content
                .as_ref()
                .map(|it| store.space(it.space))
                .transpose()?;
            Ok(content.zip(space.flatten()))
        });
        let found = read.ok().flatten().flatten();
        let url = found.and_then(|(content, space)| {
            jirst_core::wiki::links::link_to(site, &space.key, &content, None, None)
        });
        if let Some(url) = url {
            cx.open_url(url.as_str());
        }
    }
}

/// The words for a change of the tree that Confluence didn't take.
pub fn what(edit: &WikiEdit) -> Option<&'static str> {
    Some(match &*edit.step {
        "move" => "The new place",
        "copy" => "The copy",
        "trash" => "Deleting this",
        "restore" => "Bringing this back",
        "purge" => "Deleting this for good",
        "archive" => "Archiving this",
        "rename" => "The new title",
        "add entries" => "The new entry",
        "change entries" => "Your change of an entry",
        _ => return None,
    })
}
