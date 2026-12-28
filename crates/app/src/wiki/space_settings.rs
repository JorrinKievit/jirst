//! The settings of a space: what it says about itself, how it looks, who may use it, what in it is
//! hidden from some, and the archive. The copy has the first part. Confluence is asked for the look
//! and the people, and what waits to be sent lies on top.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent, Render,
    Role, ScrollHandle, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    site::SiteUrl,
    wiki::{
        Asked, Kind, Life, Lock, Node, Principal, Space, Store, Undo, WikiEvent,
        calls::{
            classification::Level,
            people::FORMER,
            space_people::{HasRole, Member, SpacePeople},
            spaces::Theme,
        },
        edits::{Why, WikiEdit, WikiState},
    },
};

use super::{
    actions::{AskAround, Refusal, SETTING_STEPS, needs_someone, plainly, what, words_of},
    copy::WikiCopy,
    drafts::untitled,
    links::{How, look_of, with_shell},
    page::Where,
    page_labels::{OF_SPACE, found},
    pick::{self, Choice, Found, Look, Source},
    profile::{Tab, named},
    rows::Rows,
    screens::WikiScreen,
    space::{self, COPYING, GONE, address, message},
    space_create::DeleteSpace,
    space_people::{ASKING, MOVED, RoleChange, add, choose_role, class_name, is_wide, old_ones},
};
use crate::{
    screens::Screen,
    shell::{Shell, thousands},
    shortcuts,
    theme::ActiveRoles,
    ui::{self, follows_focus},
};

/// More people than this only show when someone asks, because each row is drawn.
const MOST: usize = 100;
/// More rows of a list than anyone reads.
const LISTED: usize = 200;
const NOT_YOURS: &str = "Only an administrator of the space can change this";
const PARTLY: &str = "What you see no button for is for administrators of the space";
/// What someone may do with a space, in Confluence's words.
const ADMINISTER: &str = "administer";
const PEOPLE: &str = "manage_users";
const LOOK: &str = "manage_look_and_feel";
const ARCHIVE: &str = "archive";
const DELETE: &str = "delete";
/// The steps of edits that only Confluence knows the outcome of.
const ROLE: &str = "role";
const THEME: &str = "theme";
const NEW_LEVEL: &str = "new level";
const LOOKING: &str = "Asking Confluence…";
/// The id of a choice that is none.
const NONE: &str = "none";

pub fn settings(space: u64) -> Screen {
    Screen::Wiki(WikiScreen::SpaceSettings {
        space: space.to_string(),
    })
}

/// What only Confluence knows. Each part can fail by itself.
#[derive(Clone)]
struct FromSite {
    people: Result<SpacePeople, Asked>,
    /// Of people and groups, by their ids.
    names: HashMap<String, SharedString>,
    /// All levels, and the one for new pages.
    levels: Result<(Vec<Level>, Option<Level>), Asked>,
    /// All themes, and the key of the one it has.
    themes: Result<(Vec<Theme>, Option<String>), Asked>,
}

/// `None` for what isn't there.
fn if_there<T>(answer: Result<T, Asked>) -> Result<Option<T>, Asked> {
    match answer {
        Err(Asked::Gone) => Ok(None),
        answer => answer.map(Some),
    }
}

fn ask_site(around: &dyn AskAround, space: u64, key: &str) -> FromSite {
    let people = around.space_people(space);
    let mut names = HashMap::new();
    if let Ok(it) = &people {
        let mut ids = Vec::new();
        let old = it.old.iter().map(|it| &it.who);
        for who in it.all.iter().map(|it| &it.who).chain(old) {
            match who {
                Member::One(Principal::Person(id)) if !ids.contains(id) => ids.push(id.clone()),
                Member::One(Principal::Group(id)) if !names.contains_key(id) => {
                    if let Ok(name) = around.group(id) {
                        names.insert(id.clone(), name.into());
                    }
                }
                _ => {}
            }
        }
        let found = around.accounts(&ids).unwrap_or_default().into_iter();
        // For the others there is the copy.
        let found = found.filter(|it| !it.is_missing);
        names.extend(found.map(|it| (it.id, it.name.into())));
    }
    let levels = || {
        // A site without the feature says that it isn't there.
        let all = if_there(around.levels())?.unwrap_or_default();
        Ok((all, if_there(around.space_level(space))?))
    };
    let themes = || {
        let all = if_there(around.themes())?.unwrap_or_default();
        Ok((all, around.theme(key)?))
    };
    FromSite {
        people,
        names,
        levels: levels(),
        themes: themes(),
    }
}

/// What in the space not everyone sees where it was.
#[derive(Default)]
struct Hidden {
    restricted: Vec<Node>,
    archived: Vec<Node>,
    /// Jirst doesn't know yet who can see so many.
    unknown: usize,
    /// What can be the overview.
    pages: Vec<Node>,
}

impl Hidden {
    fn read(store: &Store, space: u64) -> Result<Hidden, jirst_core::store::StoreError> {
        let tree = store.tree(space)?;
        let mut hidden = Hidden {
            archived: tree.archived,
            ..Hidden::default()
        };
        for it in tree.rows.into_iter().chain(tree.other) {
            if it.kind == Kind::Page && it.status == Life::Current {
                hidden.pages.push(it.clone());
            }
            match it.lock {
                Lock::ForSeeing | Lock::ForEditing => hidden.restricted.push(it),
                Lock::Unknown if it.status == Life::Current => hidden.unknown += 1,
                Lock::Unknown | Lock::Open => {}
            }
        }
        // Those aren't in the tree. Confluence archives only pages, so these are never archived.
        for it in store.posts(space)? {
            match it.lock {
                Lock::ForSeeing | Lock::ForEditing => hidden.restricted.push(Node {
                    id: it.id,
                    kind: Kind::Blog,
                    parent: None,
                    level: 0,
                    title: it.title,
                    status: Life::Current,
                    live: false,
                    emoji: it.emoji,
                    lock: it.lock,
                    changed: it.made,
                }),
                Lock::Unknown => hidden.unknown += 1,
                Lock::Open => {}
            }
        }
        Ok(hidden)
    }
}

/// A change of what only Confluence knows, that isn't there yet.
struct Waits {
    id: i64,
    /// Which of these it is, such as the role of someone. Another choice has another id and the same
    /// of this.
    what: (String, String),
    is_going: bool,
    is_waiting: bool,
    is_conflict: bool,
    to: Option<String>,
}

pub struct SettingsView {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    site: SiteUrl,
    me: String,
    id: u64,
    space: Option<Space>,
    /// The title of its overview.
    home: Option<SharedString>,
    is_copied: bool,
    is_unread: bool,
    hidden: Option<Rc<Hidden>>,
    counting: Task<()>,
    asked: Option<FromSite>,
    asking: Option<Task<()>>,
    asks_again: bool,
    /// The last question had no answer.
    trouble: Option<Asked>,
    /// What may be another way since the last answer, as in [`Waits::what`], with what arrived when
    /// that is known.
    behind: HashMap<(String, String), Option<Option<String>>>,
    /// The people with what waits.
    people: Option<SpacePeople>,
    /// The theme and the level that wait.
    theme: Option<Option<String>>,
    level: Option<Option<String>>,
    /// The changes of what only Confluence knows that are on their way.
    waits: Vec<Waits>,
    /// What someone took back in the pending edits.
    dropped: Arc<Mutex<HashSet<i64>>>,
    /// Everyone with a role and their name, in the order on the screen.
    members: Vec<(HasRole, SharedString)>,
    cant_count: bool,
    refused: Vec<WikiEdit>,
    is_deleting: bool,
    shows_all: bool,
    /// The buttons of the rows: the role, and to take it away.
    rows: [Rows; 2],
    focus: FocusHandle,
    list: FocusHandle,
    scroll: ScrollHandle,
}

impl SettingsView {
    pub fn new(id: u64, shell: &Shell, cx: &mut Context<Shell>) -> Entity<SettingsView> {
        let weak = cx.weak_entity();
        let copy = shell.wiki.copy.clone();
        let site = shell.session().credentials.site.clone();
        let me = shell.session().account.account_id.clone();
        let around = shell.ask_around();
        cx.new(|cx| {
            let mut view = SettingsView {
                shell: weak,
                copy,
                site,
                me,
                id,
                space: None,
                home: None,
                is_copied: false,
                is_unread: false,
                hidden: None,
                counting: Task::ready(()),
                asked: None,
                asking: None,
                asks_again: false,
                trouble: None,
                behind: HashMap::new(),
                people: None,
                theme: None,
                level: None,
                waits: Vec::new(),
                dropped: shell.wiki.dropped.clone(),
                members: Vec::new(),
                cant_count: false,
                refused: Vec::new(),
                is_deleting: false,
                shows_all: false,
                rows: Default::default(),
                focus: cx.focus_handle(),
                list: cx.focus_handle(),
                scroll: ScrollHandle::new(),
            };
            view.look(cx);
            view.count(cx);
            view.ask_with(around, cx);
            view
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// What Confluence said last about who has which role, what someone has with what waits, and the
    /// edits that wait. `None` while that is behind.
    pub fn role_now(&self, who: &Member) -> Option<(SpacePeople, Option<String>, Vec<i64>)> {
        if self.is_stale(ROLE) {
            return None;
        }
        let base = self.base()?;
        let from = self.people.as_ref()?.role_of(who).map(String::from);
        let going = self.waits.iter().filter(|it| it.is_going);
        Some((base, from, going.map(|it| it.id).collect()))
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// It comes on the screen again.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.look(cx);
        self.count(cx);
        self.ask(cx);
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Spaces | WikiEvent::Edits | WikiEvent::Unreadable { .. } => {
                let was_there = self.space.is_some();
                self.look(cx);
                // It came with the first copy.
                if !was_there && self.space.is_some() {
                    self.count(cx);
                    self.ask(cx);
                }
            }
            WikiEvent::Tree(space) if *space == self.id => {
                self.look(cx);
                self.count(cx);
            }
            WikiEvent::Progress { .. } if !self.is_copied => self.look(cx),
            _ => {}
        }
    }

    /// Whether a line here says that Confluence refused this edit.
    pub fn says(&mut self, edit: i64, cx: &mut Context<Self>) -> bool {
        self.look(cx);
        self.refused.iter().any(|it| it.id == edit)
    }

    /// Reads the copy and what waits.
    fn look(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let id = self.id;
        let read = self.copy.read(|store| {
            let space = store.space(id)?;
            let home = space.as_ref().and_then(|it| it.home);
            let home = home.map(|it| store.content(it)).transpose()?.flatten();
            let edits = store.edits()?.into_iter();
            let edits: Vec<WikiEdit> = edits.filter(|it| it.content == id).collect();
            let looks = (store.theme(id)?, store.default_classification(id)?);
            Ok((space, home, edits, looks, store.is_copied()?))
        });
        let (space, home, edits, looks, is_copied) = match read {
            Ok(Some(read)) => read,
            // What was there stays.
            Ok(None) => return self.is_unread = self.copy.is_shut(),
            Err(_) => return self.is_unread = true,
        };
        (self.is_unread, self.is_copied) = (false, is_copied);
        self.home = home.map(|it| untitled(&it.title));
        self.space = space;
        self.is_deleting = edits
            .iter()
            .any(|it| it.step == "delete space" && !needs_someone(it));
        self.refused = edits
            .iter()
            .filter(|it| SETTING_STEPS.contains(&&*it.step) && needs_someone(it))
            .cloned()
            .collect();
        let of_site = |it: &&WikiEdit| matches!(&*it.step, ROLE | THEME | NEW_LEVEL);
        let waits = edits.iter().filter(of_site).map(|it| Waits {
            id: it.id,
            what: (it.step.clone(), it.about.clone()),
            is_going: it.is_going(),
            is_waiting: it.state == WikiState::Waiting,
            is_conflict: it.state == WikiState::Conflict,
            to: it.data["to"].as_str().map(String::from),
        });
        let waits: Vec<Waits> = waits.collect();
        let was = std::mem::replace(&mut self.waits, waits);
        let was_dropped = |id: i64| self.dropped.lock().is_ok_and(|it| it.contains(&id));
        let mut has_gone = false;
        for old in was {
            if self.waits.iter().any(|it| it.id == old.id) {
                continue;
            }
            has_gone = true;
            if old.is_going && !was_dropped(old.id) {
                // Another choice or "Undo" takes the place of one that waits, so that never arrived.
                let is_replaced = old.is_waiting && self.is_on_its_way(&old.what);
                self.behind
                    .insert(old.what, (!is_replaced).then_some(old.to));
            } else if old.is_conflict {
                // Someone else changed it, so what the site said last isn't so any more.
                self.behind.insert(old.what, None);
            }
        }
        if has_gone {
            self.ask(cx);
        }
        // Until the new answer, what arrived lies on the last one, and what waits on top of that.
        let base = self.base();
        let laid = self.copy.read(|store| {
            let people = base.map(|it| store.space_people(id, it));
            people.transpose()
        });
        match laid {
            Ok(Some(people)) => self.people = people,
            _ => self.is_unread = true,
        }
        let arrived = |step: &str| {
            let it = self.behind.get(&(step.to_string(), String::new()));
            it.cloned().flatten()
        };
        let (theme, level) = (looks.0.or(arrived(THEME)), looks.1.or(arrived(NEW_LEVEL)));
        (self.theme, self.level) = (theme, level);
        self.arrange();
    }

    fn is_on_its_way(&self, what: &(String, String)) -> bool {
        self.waits.iter().any(|it| it.is_going && it.what == *what)
    }

    /// Something of this step arrived since the last answer, so nobody can change it before there is
    /// a new one. Not when another change of the same is on its way, because that says how it will be.
    fn is_stale(&self, step: &str) -> bool {
        let mut behind = self.behind.keys();
        behind.any(|it| it.0 == step && !self.is_on_its_way(it))
    }

    /// What Confluence said last about the people, with what arrived since.
    fn base(&self) -> Option<SpacePeople> {
        let mut people = self.asked.as_ref()?.people.as_ref().ok()?.clone();
        for ((step, about), to) in &self.behind {
            if let (ROLE, Some(to), Some(who)) = (&**step, to, Member::read(about)) {
                people.set(&who, to.as_deref());
            }
        }
        Some(people)
    }

    /// Why a list that opened with `was` can't change it now.
    fn why_not(&self, step: &str, was: &Option<String>) -> Option<&'static str> {
        let asked = self.asked.as_ref()?;
        let now = match step {
            THEME => (&self.theme, asked.themes.as_ref().ok()?.1.clone()),
            _ => {
                let site = asked.levels.as_ref().ok()?.1.as_ref();
                (&self.level, site.map(|it| it.id.clone()))
            }
        };
        let now = now.0.clone().unwrap_or(now.1);
        match self.is_stale(step) {
            true => Some(ASKING),
            false => (now != *was).then_some(MOVED),
        }
    }

    /// Names everyone once, so that drawing doesn't.
    fn arrange(&mut self) {
        let all = self.people.iter().flat_map(|it| &it.all);
        let mut all: Vec<_> = all.map(|it| (it.clone(), self.name(&it.who))).collect();
        // Not by role, so that nobody moves when they get another one.
        all.sort_by_cached_key(|(it, name)| {
            let kind = match &it.who {
                Member::Class(_) => 0,
                Member::One(Principal::Group(_)) => 1,
                Member::One(Principal::Person(_)) if it.is_someone => 2,
                Member::One(Principal::Person(_)) => 3,
            };
            (kind, name.to_lowercase())
        });
        self.members = all;
    }

    /// Counts what is hidden, on another thread, because a space can have thousands of pages.
    fn count(&mut self, cx: &mut Context<Self>) {
        let id = self.id;
        let reading = self.copy.read_soon(move |it| Hidden::read(it, id), cx);
        self.counting = cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.cant_count = read.is_err();
                if let Ok(Some(hidden)) = read {
                    this.hidden = Some(Rc::new(hidden));
                }
                cx.notify();
            });
        });
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            self.asks_again = true;
            return;
        }
        let (shell, this) = (self.shell.clone(), cx.weak_entity());
        // The main window can be busy with this now.
        cx.defer(move |cx| {
            let Some(shell) = shell.upgrade() else { return };
            let around = shell.read(cx).ask_around();
            let _ = this.update(cx, |this, cx| this.ask_with(around, cx));
        });
    }

    fn ask_with(&mut self, around: Option<Arc<dyn AskAround>>, cx: &mut Context<Self>) {
        // The address of a theme has the key.
        let Some(key) = self.space.as_ref().map(|it| it.key.clone()) else {
            return;
        };
        if self.asking.is_some() {
            self.asks_again = true;
            return;
        }
        let id = self.id;
        let asking = cx.background_spawn(async move { around.map(|it| ask_site(&*it, id, &key)) });
        self.asking = Some(cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                this.came(answer, cx);
                if std::mem::take(&mut this.asks_again) {
                    this.ask(cx);
                }
            });
        }));
        cx.notify();
    }

    fn came(&mut self, answer: Option<FromSite>, cx: &mut Context<Self>) {
        // An answer that failed doesn't take away the last one that didn't.
        fn renew<T>(old: &mut Result<T, Asked>, new: Result<T, Asked>) -> Option<Asked> {
            match (&*old, new) {
                (Ok(_), Err(why)) => Some(why),
                (_, new) => {
                    *old = new;
                    None
                }
            }
        }
        // Something can have arrived since this was asked. Then there is another question.
        if let Some(new) = answer.as_ref().filter(|_| !self.asks_again) {
            self.behind.retain(|(step, _), _| match &**step {
                ROLE => new.people.is_err(),
                THEME => new.themes.is_err(),
                _ => new.levels.is_err(),
            });
        }
        let trouble = match (answer, &mut self.asked) {
            (None, _) => Some(Asked::Offline),
            (Some(new), Some(old)) => {
                old.names.extend(new.names);
                let people = renew(&mut old.people, new.people);
                let levels = renew(&mut old.levels, new.levels);
                people.or(levels).or(renew(&mut old.themes, new.themes))
            }
            (Some(new), None) => {
                self.asked = Some(new);
                None
            }
        };
        // Who can use it matters most. What the site never tells about its look has a line of its
        // own, and doesn't keep the rest from changing.
        let people = self.asked.as_ref().and_then(|it| it.people.as_ref().err());
        let trouble = trouble.or(people.cloned());
        self.trouble = trouble;
        self.look(cx);
    }

    // What someone does.

    fn in_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        with_shell(&self.shell, act, window, cx);
    }

    fn change(
        &self,
        said: String,
        act: impl FnOnce(&mut Store, DateTime<Utc>) -> Result<Undo, Refusal> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.id;
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.change_space(id, said, act, cx);
        };
        self.in_shell(act, window, cx);
    }

    /// Whether this person can change a part now. A role can have one part and not the others. Also
    /// when Jirst doesn't know it, and then Confluence can refuse it.
    fn may(&self, what: &str) -> bool {
        let Some(space) = self.space.as_ref().filter(|_| !self.is_deleting) else {
            return false;
        };
        let all = space.operations.as_ref();
        all.is_none_or(|all| all.iter().any(|it| it == what || it == ADMINISTER))
    }

    fn choose_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hidden) = self.hidden.clone() else {
            return;
        };
        let now = self.space.as_ref().and_then(|it| it.home);
        let (id, shell) = (self.id, self.shell.clone());
        let known = move |typed: &str, _: &App| nodes(&hidden.pages, typed, now);
        let choose = move |it: Choice, _: &mut Window, cx: &mut App| {
            let Ok(home) = it.id.parse::<u64>() else {
                return;
            };
            let said = format!("{} is the overview now", it.name);
            let act = move |store: &mut Store, now| {
                let change = jirst_core::wiki::SpaceChange {
                    home: Some(home),
                    ..Default::default()
                };
                plainly(store.change_space(id, &change, now))
            };
            let _ = shell.update(cx, |shell, cx| shell.change_space(id, said, act, cx));
        };
        let source = Source {
            hint: "Search a page",
            label: "Pages in this space".into(),
            known: Rc::new(known),
            ask: None,
            stays: false,
            choose: Rc::new(choose),
        };
        pick::open("Overview of this space", source, window, cx);
    }

    /// A list of what is restricted or archived. Choosing one opens it.
    fn list_hidden(
        &mut self,
        title: &'static str,
        which: fn(&Hidden) -> &Vec<Node>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hidden) = self.hidden.clone() else {
            return;
        };
        let shell = self.shell.clone();
        let choose = move |it: Choice, window: &mut Window, cx: &mut App| {
            let Ok(id) = it.id.parse::<u64>() else {
                return;
            };
            let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                shell.open_content(id, None, How::Here, Where::Main, window, cx);
            };
            with_shell(&shell, open, window, cx);
        };
        let source = Source {
            hint: "Search by title",
            label: title.into(),
            known: Rc::new(move |typed, _| nodes(which(&hidden), typed, None)),
            ask: None,
            stays: false,
            choose: Rc::new(choose),
        };
        pick::open(title, source, window, cx);
    }

    fn choose_categories(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, copy, shell) = (self.id, self.copy.clone(), self.shell.clone());
        // Those that most spaces have come first.
        let mut used: Vec<(String, usize)> = Vec::new();
        let spaces = self.copy.read(Store::spaces).ok().flatten();
        for name in spaces.into_iter().flatten().filter_map(|it| it.categories) {
            for name in name {
                match used.iter_mut().find(|it| it.0 == name) {
                    Some(it) => it.1 += 1,
                    None => used.push((name, 1)),
                }
            }
        }
        used.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let used: Vec<String> = used.into_iter().map(|it| it.0).collect();
        let known = move |typed: &str, _: &App| {
            let space = copy.read(|store| store.space(id)).ok().flatten().flatten();
            found(typed, space.and_then(|it| it.categories), &used, &OF_SPACE)
        };
        let later: Rc<std::cell::OnceCell<gpui_kit::WeakEntity<_>>> = Rc::default();
        let list = later.clone();
        let choose = move |it: Choice, _: &mut Window, cx: &mut App| {
            let list = list.clone();
            let act = move |store: &mut Store, now| {
                let name = [&*it.id];
                let (add, remove): (&[&str], &[&str]) = match it.is_on {
                    true => (&[], &name),
                    false => (&name, &[]),
                };
                plainly(store.set_categories(id, add, remove, now))
            };
            // The list itself shows what happened.
            let then = move |cx: &mut App| {
                if let Some(list) = list.get().and_then(|it: &WeakEntity<_>| it.upgrade()) {
                    pick::refresh(&list, cx);
                }
            };
            let _ = shell.update(cx, |shell, cx| shell.change_space_then(id, act, then, cx));
        };
        let source = Source {
            hint: "Search, or type a new category",
            label: "Categories".into(),
            known: Rc::new(known),
            ask: None,
            stays: true,
            choose: Rc::new(choose),
        };
        let list = pick::open("Categories", source, window, cx);
        let _ = later.set(list.downgrade());
    }

    fn choose_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok((all, site))) = self.asked.as_ref().map(|it| &it.themes) else {
            return;
        };
        let now = self.theme.clone().unwrap_or_else(|| site.clone());
        let all = all.iter().map(|it| (it.key.clone(), it.name.clone(), None));
        let all = one_of(
            all.collect(),
            "Confluence's own look",
            IconName::Palette,
            &now,
        );
        let (id, shell, this) = (self.id, self.shell.clone(), cx.weak_entity());
        let choose = move |it: Choice, _: &mut Window, cx: &mut App| {
            let (from, to) = (now.clone(), Some(it.id).filter(|it| it != NONE));
            let why = this.read_with(cx, |this, _| this.why_not(THEME, &from));
            if let Ok(Some(why)) = why {
                let why = Refusal::Said(why.into());
                let _ = shell.update(cx, |shell, cx| shell.say_not_changed(&why, cx));
                return;
            }
            if from == to {
                return;
            }
            let said = format!("The look is “{}” now", it.name);
            let act = move |store: &mut Store, now| {
                plainly(store.set_theme(id, from.as_deref(), to.as_deref(), now))
            };
            let _ = shell.update(cx, |shell, cx| shell.change_space(id, said, act, cx));
        };
        open_choices(("Theme", "Search a theme"), all, choose, window, cx);
    }

    fn choose_level(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok((all, site))) = self.asked.as_ref().map(|it| &it.levels) else {
            return;
        };
        let site = site.as_ref().map(|it| it.id.clone());
        let now = self.level.clone().unwrap_or(site);
        let all = all.iter();
        let all = all.map(|it| (it.id.clone(), it.name.clone(), Some(it.description.clone())));
        let all = one_of(
            all.collect(),
            "No classification",
            IconName::StickyNote,
            &now,
        );
        let (id, shell, this) = (self.id, self.shell.clone(), cx.weak_entity());
        let choose = move |it: Choice, _: &mut Window, cx: &mut App| {
            let (from, to) = (now.clone(), Some(it.id).filter(|it| it != NONE));
            let why = this.read_with(cx, |this, _| this.why_not(NEW_LEVEL, &from));
            if let Ok(Some(why)) = why {
                let why = Refusal::Said(why.into());
                let _ = shell.update(cx, |shell, cx| shell.say_not_changed(&why, cx));
                return;
            }
            if from == to {
                return;
            }
            let said = format!("New pages get “{}” now", it.name);
            let act = move |store: &mut Store, now| {
                let (from, to) = (from.as_deref(), to.as_deref());
                plainly(store.set_default_classification(id, from, to, now))
            };
            let _ = shell.update(cx, |shell, cx| shell.change_space(id, said, act, cx));
        };
        let title = ("Classification of new pages", "Search a level");
        open_choices(title, all, choose, window, cx);
    }

    fn archive(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (self.id, self.space.as_ref().map_or("", |it| &it.name));
        let said = match on {
            true => format!("{name} is in the archive now"),
            false => format!("{name} is out of the archive"),
        };
        let act = move |store: &mut Store, now| plainly(store.archive_space(id, on, now));
        self.change(said, act, window, cx);
    }

    /// `None` when Confluence didn't say who may use it, or something is on its way.
    fn change_of(&self, who: &Member, to: Option<String>) -> Option<RoleChange> {
        if self.is_stale(ROLE) {
            return None;
        }
        Some(RoleChange {
            space: self.id,
            people: self.base()?,
            who: who.clone(),
            name: self.name(who),
            from: self.people.as_ref()?.role_of(who).map(String::from),
            to,
            own: false,
        })
    }

    fn choose_role(&mut self, who: &Member, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(change) = self.change_of(who, None) {
            let act = move |_: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                choose_role(change, window, cx);
            };
            self.in_shell(act, window, cx);
        }
    }

    fn remove(&mut self, who: &Member, window: &mut Window, cx: &mut Context<Self>) {
        let Some(change) = self.change_of(who, None) else {
            return;
        };
        // The row goes away.
        self.list.focus(window, cx);
        if !is_wide(who) {
            let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                shell.change_role(change, cx);
            };
            return self.in_shell(act, window, cx);
        }
        let shell = self.shell.clone();
        let act = move |_: &mut Window, cx: &mut App| {
            let change = change.clone();
            let _ = shell.update(cx, |shell, cx| shell.change_role(change, cx));
        };
        super::actions::ask(
            "Take away what people from outside may do?".into(),
            "Only the browser can give it back.",
            "Take it away",
            act,
            window,
            cx,
        );
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.asked.as_ref().and_then(|it| it.people.as_ref().ok());
        let (Some(asked), Some(shown)) = (asked.cloned(), self.people.clone()) else {
            return;
        };
        let (id, this) = (self.id, cx.weak_entity());
        let came = move |who: &Member, name: &SharedString, cx: &mut App| {
            if let Member::One(Principal::Person(id) | Principal::Group(id)) = who {
                let _ = this.update(cx, |this, _| {
                    if let Some(asked) = &mut this.asked {
                        asked.names.insert(id.clone(), name.clone());
                    }
                });
            }
        };
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            add(shell, (id, asked, shown), came, window, cx);
        };
        self.in_shell(act, window, cx);
    }

    /// Does something with a change that Confluence didn't take.
    fn settle(
        &mut self,
        edit: i64,
        act: fn(&mut Store, i64) -> Result<(), Refusal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The buttons go with the line.
        self.focus.focus(window, cx);
        let id = self.id;
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.change_space_then(id, move |store, _| act(store, edit), |_| {}, cx);
        };
        self.in_shell(act, window, cx);
    }

    fn name(&self, who: &Member) -> SharedString {
        let id = match who {
            Member::Class(class) => return class_name(class).into(),
            Member::One(Principal::Person(id) | Principal::Group(id)) => id,
        };
        // The end of the id tells two of these apart, because someone can take one away.
        let start = id.char_indices().rev().nth(5).map_or(0, |it| it.0);
        let end = &id[start..];
        let told = |name: SharedString| match &*name {
            FORMER => format!("{FORMER} (…{end})").into(),
            _ => name,
        };
        if let Some(name) = self.asked.as_ref().and_then(|it| it.names.get(id)) {
            return told(name.clone());
        }
        if matches!(who, Member::One(Principal::Group(_))) {
            return format!("A group without a name here (…{end})").into();
        }
        let name = self.copy.read(|store| store.person(id));
        let name = name.ok().flatten().flatten();
        name.map_or_else(
            || format!("Someone without a name here (…{end})").into(),
            |it| told(it.into()),
        )
    }

    // How it looks.

    /// A setting: its name, what it is now, and the button that changes it.
    fn line(
        &self,
        name: &'static str,
        value: impl Into<SharedString>,
        button: Option<Button>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = value.into();
        let row = h_flex()
            .id(name)
            .role(Role::Group)
            .aria_label(format!("{name}: {value}"))
            .test_support()
            .min_h_9()
            .py_1()
            .gap_3()
            .items_start()
            .text_sm()
            .child(
                div()
                    .w(px(140.))
                    .flex_shrink_0()
                    .pt_1()
                    .text_color(cx.roles().text_muted)
                    .child(name),
            )
            .child(div().flex_1().min_w_0().pt_1().child(value))
            .children(button.map(|it| div().flex_shrink_0().child(it)));
        follows_focus(name, row, &self.scroll, window, cx).into_any_element()
    }

    fn button(&self, id: &'static str, label: &'static str, about: &str) -> Button {
        Button::new(id)
            .small()
            .label(label)
            .accessibility_label(format!("{label} {about}"))
    }

    fn details(
        &self,
        space: &Space,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let may = self.may(ADMINISTER);
        let edit = |id, about: &str| self.button(id, "Change", about);
        let details = may.then(|| {
            let space = space.clone();
            edit("change-details", "name and description").on_click(cx.listener(
                move |this, _, window, cx| {
                    let space = space.clone();
                    let act =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.change_space_details(space, window, cx);
                        };
                    this.in_shell(act, window, cx);
                },
            ))
        });
        let description = match space.description.trim() {
            "" => "None".to_string(),
            text => text.to_string(),
        };
        let categories = match &space.categories {
            None => "Jirst doesn't know them yet".to_string(),
            Some(all) if all.is_empty() => "None".into(),
            Some(all) => all.join(", "),
        };
        let change_categories = may.then(|| {
            edit("change-categories", "categories")
                .disabled(space.categories.is_none())
                .on_click(cx.listener(|this, _, window, cx| this.choose_categories(window, cx)))
        });
        let home = match (&self.home, space.home) {
            (Some(title), _) => title.clone(),
            (None, None) => "None".into(),
            (None, Some(_)) if !self.is_copied => COPYING.into(),
            (None, Some(_)) => "A page that you can't see".into(),
        };
        let change_home = may.then(|| {
            edit("change-overview", "overview")
                .disabled(self.hidden.is_none())
                .on_click(cx.listener(|this, _, window, cx| this.choose_home(window, cx)))
        });
        vec![
            self.line("Name", space.name.clone(), details, window, cx),
            self.line("Description", description, None, window, cx),
            self.line("Key", space.key.clone(), None, window, cx),
            self.line("Categories", categories, change_categories, window, cx),
            self.line("Overview", home, change_home, window, cx),
        ]
    }

    /// The theme and the level of new pages, when the site has any.
    fn looks(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(asked) = &self.asked else {
            return Vec::new();
        };
        let mut all = Vec::new();
        match &asked.themes {
            Ok((themes, site)) => {
                let now = self.theme.as_ref().unwrap_or(site);
                if !themes.is_empty() || now.is_some() {
                    let known = now.as_ref().map(|key| {
                        let theme = themes.iter().find(|it| it.key == *key);
                        theme.map_or("A theme that isn't on this site", |it| &*it.name)
                    });
                    let value = known.unwrap_or("Confluence's own look").to_string();
                    let button = self.may(LOOK).then(|| {
                        self.button("change-theme", "Change", "theme")
                            .disabled(self.is_stale(THEME))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_theme(window, cx);
                            }))
                    });
                    all.push(self.line("Theme", value, button, window, cx));
                }
            }
            Err(why) => all.push(self.line("Theme", format!("{why}."), None, window, cx)),
        }
        const NEW: &str = "New pages are";
        match &asked.levels {
            Ok((levels, site)) => {
                let site_id = site.as_ref().map(|it| it.id.clone());
                let now = self.level.clone().unwrap_or(site_id);
                if !levels.is_empty() || now.is_some() {
                    let value = match &now {
                        None => "Not classified".to_string(),
                        Some(id) => {
                            let mut known = levels.iter().chain(site);
                            let level = known.find(|it| it.id == *id);
                            level.map_or("Classified with a level that is gone".into(), |it| {
                                it.name.clone()
                            })
                        }
                    };
                    let button = self.may(ADMINISTER).then(|| {
                        self.button("change-level", "Change", "classification of new pages")
                            .disabled(self.is_stale(NEW_LEVEL))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_level(window, cx);
                            }))
                    });
                    all.push(self.line(NEW, value, button, window, cx));
                }
            }
            Err(why) => all.push(self.line(NEW, format!("{why}."), None, window, cx)),
        }
        all
    }

    fn person(
        &self,
        at: usize,
        (it, name): (HasRole, SharedString),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (who, role, is_someone) = (&it.who, &*it.role, it.is_someone);
        let is_me = *who == Member::One(Principal::Person(self.me.clone()));
        let hint = match (is_me, is_someone) {
            (true, _) => Some("You"),
            // Confluence's list has both in the same way.
            (_, false) => Some("App or closed account"),
            _ => None,
        };
        let is_fixed = !self.may(PEOPLE) || self.is_stale(ROLE);
        let (one, other) = (who.clone(), who.clone());
        let roles = self.people.iter().flat_map(|it| &it.roles);
        let role = roles.into_iter().find(|it| it.id == role);
        let role = role.map_or("A role that is gone".to_string(), |it| it.name.clone());
        let change = self.rows[0]
            .button(at, Button::new(("role", at)))
            .disabled(is_fixed || is_wide(who))
            .ghost()
            .small()
            .max_w(px(220.))
            .label(role.clone())
            .dropdown_caret(true)
            .accessibility_label(format!("{name}: {role}"))
            .on_click(cx.listener(move |this, _, window, cx| this.choose_role(&one, window, cx)));
        let remove = self.rows[1]
            .button(at, Button::new(("no-role", at)))
            .disabled(is_fixed)
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Remove")
            .accessibility_label(format!("Remove {name}"))
            .on_click(cx.listener(move |this, _, window, cx| this.remove(&other, window, cx)));
        member_row(at, who, name.clone(), hint, cx)
            .aria_label(match hint {
                Some(hint) => format!("{name}, {hint}, {role}"),
                None => format!("{name}, {role}"),
            })
            .test_support()
            .child(change)
            .child(remove)
            .into_any_element()
    }

    /// Who may use the space.
    fn people(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.roles().text_muted;
        let note = |id: &'static str, text: String| {
            let line = div().text_sm().text_color(muted);
            line.child(pick::says(id, text)).into_any_element()
        };
        let Some(people) = self.people.clone() else {
            let answer = self.asked.as_ref().map(|it| &it.people);
            let why = match answer {
                Some(Err(why)) => Some(why),
                _ => self.trouble.as_ref(),
            };
            let text = match why.filter(|_| self.asking.is_none()) {
                None => LOOKING.into(),
                Some(why) => format!("Jirst can't get who may use this space: {why}."),
            };
            return vec![note("people-note", text)];
        };
        let mut all = Vec::new();
        if !people.roles.is_empty() {
            let mut rows = self.members.clone();
            let count = rows.len();
            if !self.shows_all {
                rows.truncate(MOST);
            }
            let keys: Vec<SharedString> = rows.iter().map(|it| key_of(&it.0.who).into()).collect();
            for one in &mut self.rows {
                // The keyboard went to the list before a row left.
                one.fit(keys.iter().cloned(), cx);
            }
            let rows: Vec<_> = rows
                .into_iter()
                .enumerate()
                .map(|(at, it)| self.person(at, it, cx))
                .collect();
            let nobody = rows
                .is_empty()
                .then(|| note("nobody", "Nobody has a role here.".into()));
            let list = v_flex()
                .id("space-people")
                .role(Role::List)
                .aria_label("Who can use this space")
                .aria_size_of_set(count)
                .test_support()
                .track_focus(&self.list)
                .key_context(shortcuts::LIST)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if this.rows.iter_mut().any(|it| it.press(event, window, cx)) {
                        cx.notify();
                    }
                }))
                .children(rows)
                .children(nobody);
            all.push(list.into_any_element());
            if count > MOST && !self.shows_all {
                let more = Button::new("all-people").small();
                let more = more.label(format!("Show all {}", thousands(count as u64)));
                let more = more.on_click(cx.listener(|this, _, window, cx| {
                    // This button goes away.
                    this.list.focus(window, cx);
                    this.shows_all = true;
                    cx.notify();
                }));
                all.push(h_flex().child(more).into_any_element());
            }
        }
        if people.roles.is_empty() || !people.old.is_empty() {
            all.extend(self.old_people(&people, cx));
        }
        all
    }

    /// Separate permissions, as sites had them before roles. Only the browser can change those.
    fn old_people(&self, people: &SpacePeople, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.roles().text_muted;
        let text = match people.roles.is_empty() {
            true => {
                "This site has separate permissions instead of roles, and those can only change in \
                 the browser."
            }
            false => {
                "These people have separate permissions from before there were roles. You can give \
                 them a role with \"Add people\". The rest is for the browser."
            }
        };
        let browse = self.button(
            "old-in-browser",
            "Change in browser",
            "who can use this space",
        );
        let browse = browse.on_click(cx.listener(|this, _, window, cx| {
            let url = this
                .space
                .as_ref()
                .and_then(|it| address(&this.site, &it.key));
            let Some(url) = url else { return };
            cx.open_url(&url);
            let act = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                shell.say(
                    "In the browser, open Space settings and then Users".into(),
                    cx,
                );
            };
            this.in_shell(act, window, cx);
        }));
        let head = h_flex()
            .gap_3()
            .text_sm()
            .text_color(muted)
            .child(div().flex_1().min_w_0().child(text))
            .child(browse);
        let old = old_ones(&people.old);
        let count = old.len();
        let shown = if self.shows_all { count } else { MOST };
        let rows = old
            .into_iter()
            .take(shown)
            .enumerate()
            .map(|(at, (who, may))| {
                let name = self.name(&who);
                v_flex()
                    .id(("old-member", at))
                    .role(Role::ListItem)
                    .aria_label(format!("{name}: {may}"))
                    .test_support()
                    .py_1()
                    .text_sm()
                    .child(div().child(ui::name("old-name", name)))
                    .child(div().text_xs().text_color(muted).child(may))
            });
        let rows = v_flex()
            .id("old-people")
            .role(Role::List)
            .aria_label("Who has separate permissions")
            .test_support()
            .children(rows);
        let more = (count > shown).then(|| {
            let more = Button::new("all-old-people").small();
            let more = more.label(format!("Show all {}", thousands(count as u64)));
            let more = more.on_click(cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                this.shows_all = true;
                cx.notify();
            }));
            h_flex().child(more).into_any_element()
        });
        let all = [head.into_any_element(), rows.into_any_element()];
        all.into_iter().chain(more).collect()
    }

    fn content(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = |count: usize| match count {
            // The first copy can still bring some.
            0 if !self.is_copied => COPYING.to_string(),
            0 => "None".to_string(),
            1 => "1 item".into(),
            count => format!("{} items", thousands(count as u64)),
        };
        let (restricted, archived) = match &self.hidden {
            None => {
                let text = match self.cant_count {
                    true => "Jirst can't read its copy now",
                    false => "Counting…",
                };
                ((text.to_string(), false), (text.to_string(), false))
            }
            Some(it) => {
                let known = count(it.restricted.len());
                let known = match it.unknown {
                    0 => known,
                    more => format!(
                        "{known}. Jirst doesn't know it yet of {} more",
                        thousands(more as u64)
                    ),
                };
                (
                    (known, !it.restricted.is_empty()),
                    (count(it.archived.len()), !it.archived.is_empty()),
                )
            }
        };
        let see = |id, about: &str| self.button(id, "Show", about);
        let see_restricted = restricted.1.then(|| {
            see("see-restricted", "what is restricted").on_click(cx.listener(
                |this, _, window, cx| {
                    this.list_hidden("Restricted", |it| &it.restricted, window, cx);
                },
            ))
        });
        let see_archived = archived.1.then(|| {
            see("see-archived", "what is archived").on_click(cx.listener(|this, _, window, cx| {
                this.list_hidden("Archived", |it| &it.archived, window, cx);
            }))
        });
        let cant_count = self.hidden.is_none() && self.cant_count;
        let again = cant_count.then(|| {
            let again = self.button("count-again", "Try again", "to count what is hidden");
            again.on_click(cx.listener(|this, _, window, cx| {
                // The button goes away.
                this.focus.focus(window, cx);
                this.cant_count = false;
                this.count(cx);
                cx.notify();
            }))
        });
        let see_trash =
            see("see-trash", "the trash").on_click(cx.listener(|this, _, window, cx| {
                let id = this.id;
                let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.go(space::trash(id), window, cx);
                };
                this.in_shell(go, window, cx);
            }));
        vec![
            self.line(
                "Restricted",
                restricted.0,
                see_restricted.or(again),
                window,
                cx,
            ),
            self.line("Archived", archived.0, see_archived, window, cx),
            self.line("Trash", "Pages and blog posts", Some(see_trash), window, cx),
        ]
    }

    fn end(&self, space: &Space, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let is_archived = space.archived;
        let (label, text) = match is_archived {
            true => (
                "Bring back",
                "This space is archived: it isn't in lists and search, and its pages still open.",
            ),
            false => (
                "Archive",
                "Takes it out of lists and search. Its pages still open, and it can come back.",
            ),
        };
        let archive = self.button("archive-space", label, "this space");
        let archive = archive.on_click(cx.listener(move |this, _, window, cx| {
            this.archive(!is_archived, window, cx);
        }));
        let delete = self.button("delete-space", "Delete…", "this space");
        let delete = delete.danger().on_click(cx.listener(|this, _, window, cx| {
            let Some(space) = this.space.clone() else {
                return;
            };
            let act = move |_: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                DeleteSpace::open(space, window, cx);
            };
            this.in_shell(act, window, cx);
        }));
        let mut all = Vec::new();
        if self.may(ARCHIVE) {
            all.push(self.line("Archive", text, Some(archive), window, cx));
        }
        if self.may(DELETE) {
            let text = "Everything in it goes for good.";
            all.push(self.line("Delete", text, Some(delete), window, cx));
        }
        all
    }

    /// A line for what Confluence didn't take, with what to do.
    fn stopped(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lines = self.refused.iter().map(|edit| {
            let (id, text) = (edit.id, SharedString::from(words_of(edit)));
            let about = what(edit).unwrap_or_default();
            let (again, drop) = match edit.state {
                WikiState::Conflict => ("Use mine", "Use theirs"),
                _ => ("Try again", "Leave it"),
            };
            let button = |key: &'static str, label: &'static str| {
                Button::new((key, id as u64))
                    .small()
                    .label(label)
                    .accessibility_label(format!("{label}: {about}"))
            };
            let drop = button("leave-setting", drop).ghost().on_click(cx.listener(
                move |this, _, window, cx| {
                    this.settle(id, |it, id| plainly(it.drop_edit(id)), window, cx);
                },
            ));
            let is_readable = edit.state != WikiState::Refused(Why::Unreadable);
            let again = is_readable.then(|| {
                button("setting-again", again).on_click(cx.listener(move |this, _, window, cx| {
                    this.settle(id, |it, id| plainly(it.retry(id).map(Ok)), window, cx);
                }))
            });
            h_flex()
                .id(("setting-refused", id as u64))
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .px_3()
                .py_1p5()
                .gap_2()
                .flex_wrap()
                .rounded(cx.theme().radius)
                .bg(cx.roles().warning_tint)
                .text_sm()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size_4()
                        .flex_shrink_0()
                        .text_color(cx.roles().warning),
                )
                .child(div().flex_1().min_w(px(200.)).child(text))
                .child(h_flex().gap_2().child(drop).children(again))
                .into_any_element()
        });
        lines.collect()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, text, act) = match () {
            () if self.is_unread => (
                "Jirst can't read this space",
                "It is still in Confluence.",
                Some(
                    Button::new("read-space-again")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.show(cx);
                        })),
                ),
            ),
            () if !self.is_copied => ("This space isn't here yet", COPYING, None),
            () => (GONE.0, GONE.1, None),
        };
        let act = act.map(IntoElement::into_any_element);
        let said = message("no-space-settings", title, text, act.into_iter().collect());
        // What had the keyboard can be gone.
        div()
            .track_focus(&self.focus)
            .size_full()
            .child(said)
            .into_any_element()
    }
}

fn key_of(who: &Member) -> String {
    match who {
        Member::Class(id) => format!("class {id}"),
        Member::One(Principal::Group(id)) => format!("group {id}"),
        Member::One(Principal::Person(id)) => format!("person {id}"),
    }
}

/// The picture and the name of someone, with room behind it.
fn member_row(
    at: usize,
    who: &Member,
    name: SharedString,
    hint: Option<&'static str>,
    cx: &App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let muted = cx.roles().text_muted;
    let icon = |icon| {
        let icon = Icon::new(icon).size_4().text_color(muted);
        icon.into_any_element()
    };
    let picture = match who {
        Member::One(Principal::Person(id)) => ui::person(Some(name.clone()), cx)
            .of(Some(id.clone()))
            .tiny()
            .into_any_element(),
        Member::One(Principal::Group(_)) => icon(IconName::Users),
        Member::Class(_) => icon(IconName::Globe),
    };
    let hint = hint.map(|it| div().flex_shrink_0().text_xs().text_color(muted).child(it));
    let name = h_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .child(div().min_w_0().child(match who {
            Member::One(Principal::Person(id)) => {
                let shown = div().truncate().child(name.clone());
                named("member-name", Some(id), &name, Tab::Not, shown, cx)
            }
            _ => ui::name("member", name),
        }))
        .children(hint);
    h_flex()
        .id(("member", at))
        .role(Role::ListItem)
        .aria_position_in_set(at)
        .h_8()
        .gap_2()
        .text_sm()
        .child(
            h_flex()
                .w_5()
                .flex_shrink_0()
                .justify_center()
                .child(picture),
        )
        .child(name)
}

/// Those whose title has these words.
fn nodes(all: &[Node], typed: &str, on: Option<u64>) -> Found {
    let words = typed.to_lowercase();
    let mut fitting = all
        .iter()
        .filter(|it| it.title.to_lowercase().contains(&words));
    let shown = fitting.by_ref().take(LISTED).map(|it| Choice {
        id: it.id.to_string(),
        name: untitled(&it.title),
        hint: match it.lock {
            Lock::ForSeeing => Some("Only some people can see this".into()),
            Lock::ForEditing => Some("Only some people can edit this".into()),
            Lock::Open | Lock::Unknown => None,
        },
        look: Look::Icon(look_of(it.kind, it.live).0),
        is_on: on == Some(it.id),
    });
    let shown: Vec<Choice> = shown.collect();
    let more = fitting.count();
    Found {
        all: shown,
        note: (more > 0).then(|| {
            let more = thousands(more as u64);
            format!("And {more} more. Type a part of the title").into()
        }),
    }
}

/// The choices of a setting that can also be none, which comes first.
fn one_of(
    all: Vec<(String, String, Option<String>)>,
    none: &'static str,
    icon: IconName,
    now: &Option<String>,
) -> Vec<Choice> {
    let first = (NONE.to_string(), none.to_string(), None);
    let all = std::iter::once(first).chain(all);
    let all = all.map(|(id, name, hint)| Choice {
        is_on: now.as_deref().unwrap_or(NONE) == id,
        id,
        name: name.into(),
        hint: hint.filter(|it| !it.is_empty()).map(Into::into),
        look: Look::Icon(icon),
    });
    all.collect()
}

fn open_choices(
    (title, hint): (&'static str, &'static str),
    all: Vec<Choice>,
    choose: impl Fn(Choice, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let known = move |typed: &str, _: &App| {
        let words = typed.to_lowercase();
        let all = all.iter();
        let all = all.filter(|it| it.name.to_lowercase().contains(&words));
        Found {
            all: all.cloned().collect(),
            note: None,
        }
    };
    let source = Source {
        hint,
        label: title.into(),
        known: Rc::new(known),
        ask: None,
        stays: false,
        choose: Rc::new(choose),
    };
    pick::open(title, source, window, cx);
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(space) = self.space.clone() else {
            return self.nothing(cx);
        };
        let muted = cx.roles().text_muted;
        let top = space::top_row(cx)
            .text_sm()
            .text_color(muted)
            .child(
                div()
                    .min_w_0()
                    .px_1()
                    .child(ui::name("settings-of", space.name.clone())),
            )
            .child(space::buttons(&space, None, &self.site, &self.shell, cx));
        let part = |name: &'static str, act: Option<Button>, lines: Vec<AnyElement>| {
            let head = h_flex()
                .min_h_8()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name),
                )
                .children(act);
            v_flex()
                .id(name)
                .role(Role::Group)
                .aria_label(name)
                .test_support()
                .gap_1()
                .child(head)
                .children(lines)
        };
        let why_not = match () {
            () if self.is_deleting => Some("Confluence is going to delete this space"),
            () if self.may(ADMINISTER) => None,
            () if [PEOPLE, LOOK, ARCHIVE, DELETE]
                .iter()
                .any(|it| self.may(it)) =>
            {
                Some(PARTLY)
            }
            () => Some(NOT_YOURS),
        };
        let why_not = why_not.map(|why| {
            let line = div().text_sm().text_color(muted);
            line.child(pick::says("why-not", format!("{why}.")))
        });
        let mut details = self.details(&space, window, cx);
        details.extend(self.looks(window, cx));
        let has_roles = self.people.as_ref().is_some_and(|it| !it.roles.is_empty());
        let can_add = has_roles && self.may(PEOPLE);
        let add = can_add.then(|| {
            Button::new("add-people")
                .small()
                .icon(IconName::Plus)
                .label("Add people")
                .disabled(self.is_stale(ROLE))
                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
        });
        let people = self.people(cx);
        let is_old = self.trouble.is_some() && self.asking.is_none();
        let old = is_old.then(|| {
            let text = match &self.asked {
                Some(_) => "Some of this can be out of date.",
                None => "Confluence didn't say how it looks and who can use it.",
            };
            let why = self.trouble.as_ref().map(|it| format!("{text} {it}."));
            let again = Button::new("ask-settings-again").small().label("Try again");
            let again = again.on_click(cx.listener(|this, _, window, cx| {
                // The button goes away.
                this.focus.focus(window, cx);
                this.ask(cx);
            }));
            h_flex()
                .gap_2()
                .text_sm()
                .text_color(muted)
                .child(pick::says("settings-note", why.unwrap_or_default()))
                .child(again)
        });
        let content = self.content(window, cx);
        let end = self.end(&space, window, cx);
        let stopped = self.stopped(cx);
        let all = v_flex()
            .w_full()
            .max_w(px(760.))
            .p_4()
            .gap_6()
            .children((!stopped.is_empty()).then(|| v_flex().gap_2().children(stopped)))
            .children(why_not)
            .child(part("Details", None, details))
            .child(part("People", add, people))
            .children(old)
            .child(part("Content that not everyone finds", None, content))
            .children((!end.is_empty()).then(|| part("Archive and delete", None, end)));
        v_flex()
            .id("space-settings")
            .aria_label("Space settings")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .child(top)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("space-settings-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(all),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .into_any_element()
    }
}

impl Shell {
    /// Changes something of a space in the copy, shows it everywhere and has sync send it. The
    /// message has "Undo".
    pub(super) fn change_space(
        &mut self,
        id: u64,
        said: String,
        act: impl FnOnce(&mut Store, DateTime<Utc>) -> Result<Undo, Refusal> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.change_around(id, act, cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| match done {
                Ok(undo) => shell.space_changed(id, said, undo, cx),
                Err(why) => shell.say_not_changed(&why, cx),
            });
        })
        .detach();
    }

    /// The copy has another value for something of a space.
    pub(super) fn space_changed(
        &mut self,
        id: u64,
        said: String,
        undo: Undo,
        cx: &mut Context<Self>,
    ) {
        self.on_wiki(WikiEvent::Spaces, cx);
        if undo.is_empty() {
            // The copy didn't know how it was.
            return self.say(said, cx);
        }
        let back = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            let undo = undo.clone();
            let act = move |store: &mut Store, now| plainly(store.undo(&undo, now));
            shell.change_space_then(id, act, |_| {}, cx);
        };
        let time = std::time::Duration::from_secs(10);
        self.say_with_undo_for((time, id), "undo-around", said, back, cx);
    }

    /// The same without a message when it worked.
    pub(super) fn change_space_then<T: Send + 'static>(
        &mut self,
        id: u64,
        act: impl FnOnce(&mut Store, DateTime<Utc>) -> Result<T, Refusal> + Send + 'static,
        then: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.change_around(id, act, cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.on_wiki(WikiEvent::Spaces, cx);
                if let Err(why) = done {
                    shell.say_not_changed(&why, cx);
                }
                then(cx);
            });
        })
        .detach();
    }

    pub(super) fn delete_space(&mut self, id: u64, name: String, cx: &mut Context<Self>) {
        let act = move |store: &mut Store, now| plainly(store.delete_space(id, now));
        let changing = self.change_around(id, act, cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.on_wiki(WikiEvent::Spaces, cx);
                match done {
                    Ok(()) => shell.say(format!("Deleting {name}. This can take a while"), cx),
                    Err(why) => shell.say_not_changed(&why, cx),
                }
            });
        })
        .detach();
    }
}
