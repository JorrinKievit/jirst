//! What someone can do with content besides editing its text: one list for the menu of a page, the
//! menu of a row in the tree and the palette. And how such a change gets in the queue, and what the
//! page says when Confluence refuses it.

use std::{collections::HashSet, sync::Arc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, Role, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, Kind, Life, Limits, Of, Restrictions, Space, Store, Task as ActionItem,
        WikiAsk, WikiEvent,
        calls::{
            classification::{self, Level},
            people::{self, Account},
            restrictions, search,
            space_people::{self, SpacePeople},
            spaces::{self, Theme},
            states::{self, Choices},
            tasks, tree, views, watch,
        },
        edits::{Audience, LINK_ITEMS, NotNow, Undo, Weighing, Why, WikiEdit, WikiState},
        find::Search,
        macros::Reach,
    },
};
use url::Url;

use super::{
    edit::NOT_NOW,
    links::{How, with_shell},
    make_item,
    manage::{self, ManageView},
    owner,
    page::{PageView, Where, has_text},
    page_labels, restrict,
    screens::WikiScreen,
    share, space,
    space_settings::{SettingsView, settings},
    status, title_look,
    trash::{TrashView, is_of_trash},
    tree_menu, usual_keys, watching,
};
use crate::{
    message::Notification, palette::Command, releases::OFFLINE, screens::Screen, shell::Shell,
    theme::ActiveRoles, ui,
};

/// What only Confluence knows about what is around content. All of it runs on another thread. Tests of
/// the screens answer it themselves.
pub trait AskAround: Send + Sync {
    fn watches(&self, content: u64) -> Result<bool, Asked>;
    fn watches_space(&self, key: &str) -> Result<bool, Asked>;
    fn watchers(&self, content: u64) -> Result<Vec<String>, Asked>;
    fn watchers_of_space(&self, key: &str) -> Result<Vec<String>, Asked>;
    fn states(&self, content: u64) -> Result<Choices, Asked>;
    fn restrictions(&self, kind: Kind, content: u64) -> Result<Restrictions, Asked>;
    fn levels(&self) -> Result<Vec<Level>, Asked>;
    /// `Gone` without one.
    fn level(&self, kind: Kind, content: u64) -> Result<Level, Asked>;
    /// Who these are. [`WikiCopy::names_of`](super::copy::WikiCopy::names_of) gives their names.
    fn accounts(&self, people: &[String]) -> Result<Vec<Account>, Asked>;
    fn group(&self, id: &str) -> Result<String, Asked>;
    /// Who can see something after a change in the tree and couldn't before.
    fn audience(&self, of: &Weighing) -> Result<Vec<Audience>, Asked>;
    /// The pages and blog posts in the trash of a space.
    fn trash(&self, space: u64) -> Result<Vec<Content>, Asked>;
    fn space_people(&self, space: u64) -> Result<SpacePeople, Asked>;
    /// The level that a space gives new pages. `Gone` without one.
    fn space_level(&self, space: u64) -> Result<Level, Asked>;
    fn themes(&self) -> Result<Vec<Theme>, Asked>;
    /// The key of the theme of a space, by the key of that space.
    fn theme(&self, space: &str) -> Result<Option<String>, Asked>;
    /// The action items of a space, page or person, open and done.
    fn tasks(&self, of: &Of) -> Result<Vec<ActionItem>, Asked>;
    /// The ids of the content that a search finds, and whether those are all.
    fn found(&self, search: &Search) -> Result<(Vec<u64>, bool), Asked>;
    /// Which of these people don't work here any more. At most 250.
    fn left(&self, people: &[String]) -> Result<Vec<String>, Asked>;
    /// How often a page was looked at.
    fn views(&self, content: u64) -> Result<u64, Asked>;
}

impl AskAround for WikiAsk {
    fn watches(&self, content: u64) -> Result<bool, Asked> {
        self.ask(|it| watch::content(it, content))
    }

    fn watches_space(&self, key: &str) -> Result<bool, Asked> {
        self.ask(|it| watch::space(it, key))
    }

    fn watchers(&self, content: u64) -> Result<Vec<String>, Asked> {
        self.ask(|it| watch::watchers(it, content))
    }

    fn watchers_of_space(&self, key: &str) -> Result<Vec<String>, Asked> {
        self.ask(|it| watch::watchers_of_space(it, key))
    }

    fn states(&self, content: u64) -> Result<Choices, Asked> {
        self.ask(|it| states::choices(it, content))
    }

    fn restrictions(&self, kind: Kind, content: u64) -> Result<Restrictions, Asked> {
        self.ask(|it| restrictions::of(it, kind, content))
    }

    fn levels(&self) -> Result<Vec<Level>, Asked> {
        self.ask(classification::levels)
    }

    fn level(&self, kind: Kind, content: u64) -> Result<Level, Asked> {
        self.ask(|it| classification::of(it, kind, content))
    }

    fn accounts(&self, all: &[String]) -> Result<Vec<Account>, Asked> {
        // Confluence takes no more at once.
        let mut accounts = Vec::new();
        for some in all.chunks(250) {
            accounts.extend(self.ask(|it| people::accounts(it, some))?);
        }
        Ok(accounts)
    }

    fn group(&self, id: &str) -> Result<String, Asked> {
        self.ask(|it| people::group(it, id))
    }

    fn audience(&self, of: &Weighing) -> Result<Vec<Audience>, Asked> {
        of.audience(self)
    }

    fn trash(&self, space: u64) -> Result<Vec<Content>, Asked> {
        let mut all = Vec::new();
        for kind in [Kind::Page, Kind::Blog] {
            all.extend(self.ask(|it| tree::trash(it, kind, space))?);
        }
        Ok(all)
    }

    fn space_people(&self, space: u64) -> Result<SpacePeople, Asked> {
        self.ask(|it| space_people::of(it, space))
    }

    fn space_level(&self, space: u64) -> Result<Level, Asked> {
        self.ask(|it| classification::default_of(it, space))
    }

    fn themes(&self) -> Result<Vec<Theme>, Asked> {
        self.ask(spaces::themes)
    }

    fn theme(&self, space: &str) -> Result<Option<String>, Asked> {
        self.ask(|it| spaces::theme(it, space))
    }

    fn tasks(&self, of: &Of) -> Result<Vec<ActionItem>, Asked> {
        let all = self.ask(|it| tasks::tasks(it, of))?;
        if all.is_empty() {
            // A dead login finds nothing either.
            self.check_sign_in()?;
        }
        Ok(all)
    }

    fn found(&self, search: &Search) -> Result<(Vec<u64>, bool), Asked> {
        search::ids(self, search)
    }

    fn left(&self, all: &[String]) -> Result<Vec<String>, Asked> {
        self.ask(|it| people::left(it, all))
    }

    fn views(&self, content: u64) -> Result<u64, Asked> {
        Ok(self.ask(|it| views::of(it, content))?.views)
    }
}

/// The content that an action is about.
#[derive(Clone)]
pub struct Target {
    pub content: Content,
    pub space: Option<Space>,
    /// Who may see and edit it and what is above it, from itself up, with the titles. `None` when the
    /// copy doesn't know.
    pub limits: Vec<(u64, SharedString, Option<Limits>)>,
}

const UNSEEN: &str = "something that you can't see";

impl Target {
    pub fn read(store: &Store, id: u64) -> Result<Option<Target>, StoreError> {
        let Some(content) = store.content(id)? else {
            return Ok(None);
        };
        let limits = store.restrictions(content.id)?.into_iter();
        let limits = limits.map(|(id, limits)| {
            let title = store.content(id)?.map(|it| it.title);
            let title = title.unwrap_or_else(|| UNSEEN.into());
            Ok((id, title.into(), limits))
        });
        Ok(Some(Target {
            limits: limits.collect::<Result<_, StoreError>>()?,
            space: store.space(content.space)?,
            content,
        }))
    }

    /// The same for a draft that goes below `parent`, or in no tree.
    pub fn read_below(
        store: &Store,
        id: u64,
        parent: Option<u64>,
    ) -> Result<Option<Target>, StoreError> {
        let Some(mut it) = Target::read(store, id)? else {
            return Ok(None);
        };
        it.limits.truncate(1);
        if let Some(above) = parent.map(|id| Target::read(store, id)).transpose()? {
            match above {
                Some(above) => it.limits.extend(above.limits),
                None => it.limits.extend(parent.map(|id| (id, UNSEEN.into(), None))),
            }
        }
        Ok(Some(it))
    }

    pub fn is_starred(&self) -> bool {
        self.content.extras.as_ref().is_some_and(|it| it.starred)
    }

    pub fn is_home(&self) -> bool {
        let home = self.space.as_ref().and_then(|it| it.home);
        home == Some(self.content.id)
    }

    pub fn is_unpublished(&self) -> bool {
        is_new(self.content.id) || self.content.status == Life::Draft
    }

    /// Why this person can't change what is around it.
    pub fn no_change(&self) -> Option<&'static str> {
        no_change(&self.content)
    }

    /// The nearest thing above it that only some people can see.
    pub fn limited_by(&self) -> Option<&(u64, SharedString, Option<Limits>)> {
        let mut above = self.limits.iter().skip(1);
        above.find(|it| it.2.as_ref().is_some_and(|it| !it.view.is_everyone()))
    }

    fn lock(&self) -> (IconName, String) {
        let own = self.limits.first().and_then(|it| it.2.as_ref());
        let text = match (own, self.limited_by()) {
            (Some(own), _) if !own.view.is_everyone() => "Only some people can see this".into(),
            (_, Some((_, title, _))) => {
                format!("Limited by “{title}”: only some people can see that and what is below it")
            }
            (Some(own), _) if !own.edit.is_everyone() => "Only some people can edit this".into(),
            (Some(_), _) if self.limits.iter().all(|it| it.2.is_some()) => {
                return (
                    IconName::LockOpen,
                    "Everyone in this space can see this".into(),
                );
            }
            _ => return (IconName::LockOpen, "Who can see and edit this".into()),
        };
        (IconName::Lock, text)
    }
}

/// Why this person can't change this.
pub fn no_change(it: &Content) -> Option<&'static str> {
    match it.status {
        Life::Trashed => return Some("This is in the trash"),
        Life::Archived => return Some("This is archived"),
        Life::Current | Life::Draft => {}
    }
    let may = it.operations.as_ref();
    let may = may.is_none_or(|it| it.iter().any(|it| it == "update"));
    (!may).then_some("You can only look at this")
}

pub struct Action {
    pub name: fn(&Target) -> &'static str,
    pub icon: IconName,
    /// Whether it makes sense for this kind of content.
    is_there: fn(&Target) -> bool,
    /// Why it can't be done now. Then it is grey.
    why_not: fn(&Target) -> Option<&'static str>,
    /// It starts from what Confluence says now, so it's grey without a connection.
    asks: bool,
    pub run: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
}

impl Action {
    fn stops(&self, it: &Target, is_offline: bool) -> Option<&'static str> {
        let asks = self.asks && is_offline && !is_new(it.content.id);
        (self.why_not)(it).or(asks.then_some(OFFLINE))
    }
}

pub const PUBLISH_FIRST: &str = "Publish this first";

fn has_words(it: &Target) -> bool {
    has_text(it.content.kind)
}

/// From top to bottom in the menu.
pub const ACTIONS: [Action; 19] = [
    Action {
        name: |it| match has_words(it) {
            true => "Rename",
            false => "Rename in browser",
        },
        icon: IconName::TextCursorInput,
        // Only what is in the tree has a row to do it in.
        is_there: |it| it.content.kind != Kind::Blog,
        why_not: tree_menu::no_rename,
        asks: false,
        run: Shell::start_rename,
    },
    Action {
        name: |_| "Move…",
        icon: IconName::ArrowRight,
        is_there: |it| it.content.kind != Kind::Blog,
        why_not: tree_menu::no_move,
        asks: false,
        run: |shell, id, window, cx| shell.open_move(vec![id], window, cx),
    },
    Action {
        name: |_| "Copy…",
        icon: IconName::Copy,
        is_there: |it| it.content.kind != Kind::Slides,
        why_not: tree_menu::no_copy,
        asks: false,
        run: Shell::open_copy,
    },
    Action {
        name: |_| "Archive…",
        icon: IconName::Archive,
        is_there: |it| it.content.kind == Kind::Page,
        why_not: tree_menu::no_archive,
        asks: false,
        run: |shell, id, window, cx| shell.ask_archive(vec![id], window, cx),
    },
    Action {
        name: |_| "Delete",
        icon: IconName::Trash,
        // A page that is only here has "Delete draft".
        is_there: |it| !(is_new(it.content.id) && has_words(it)),
        why_not: tree_menu::no_trash,
        asks: false,
        run: |shell, id, window, cx| shell.ask_trash(vec![id], window, cx),
    },
    Action {
        name: |it| match it.is_starred() {
            true => "Remove star",
            false => "Star",
        },
        icon: IconName::Star,
        is_there: |_| true,
        why_not: |it| it.is_unpublished().then_some(PUBLISH_FIRST),
        asks: false,
        run: |shell, id, _, cx| shell.press_content_star(id, cx),
    },
    Action {
        name: |_| "Watch settings…",
        icon: IconName::Eye,
        is_there: |_| true,
        why_not: |it| it.is_unpublished().then_some(PUBLISH_FIRST),
        asks: false,
        run: watching::open,
    },
    Action {
        name: |_| "Restrictions…",
        icon: IconName::Lock,
        is_there: |_| true,
        why_not: |it| match it.content.kind {
            Kind::Link => Some("Only the browser can do this for a smart link"),
            _ => it.no_change(),
        },
        asks: true,
        run: restrict::open,
    },
    Action {
        name: |_| "Share by email",
        icon: IconName::Share2,
        is_there: |_| true,
        why_not: |it| it.is_unpublished().then_some(PUBLISH_FIRST),
        asks: false,
        run: share::by_email,
    },
    Action {
        name: |_| "Export…",
        icon: IconName::Download,
        is_there: |it| has_words(it) || it.content.kind == Kind::Folder,
        why_not: |it| it.is_unpublished().then_some(PUBLISH_FIRST),
        asks: false,
        run: |shell, id, window, cx| shell.open_export(vec![id], window, cx),
    },
    Action {
        name: |_| "Print",
        icon: IconName::FileText,
        is_there: has_words,
        why_not: |it| it.is_unpublished().then_some(PUBLISH_FIRST),
        asks: false,
        run: Shell::print_page,
    },
    Action {
        name: |_| "Page status…",
        icon: IconName::Flag,
        is_there: has_words,
        why_not: Target::no_change,
        asks: false,
        run: status::open,
    },
    Action {
        name: |_| "Labels…",
        icon: IconName::Tag,
        is_there: has_words,
        why_not: Target::no_change,
        asks: false,
        run: page_labels::open,
    },
    Action {
        name: |_| "Change owner…",
        icon: IconName::User,
        is_there: has_words,
        why_not: owner::no_new_owner,
        asks: false,
        run: owner::open,
    },
    Action {
        name: |_| "Classification…",
        icon: IconName::StickyNote,
        is_there: has_words,
        why_not: owner::no_new_level,
        asks: true,
        run: owner::classify,
    },
    Action {
        name: |_| "Emoji in the title…",
        icon: IconName::FaceSlightlySmiling,
        is_there: has_words,
        why_not: Target::no_change,
        asks: false,
        run: title_look::choose_emoji,
    },
    Action {
        name: |_| "Header picture…",
        icon: IconName::Image,
        is_there: has_words,
        why_not: Target::no_change,
        asks: false,
        run: title_look::open_cover,
    },
    Action {
        name: |it| match title_look::is_wide(&it.content) {
            true => "Text at normal width",
            false => "Text at full width",
        },
        icon: IconName::ChevronsLeftRight,
        is_there: has_words,
        why_not: Target::no_change,
        asks: false,
        run: title_look::turn_width,
    },
    Action {
        name: |_| "Tasks on this page",
        icon: IconName::SquareCheck,
        is_there: has_words,
        why_not: |it| it.is_unpublished().then_some(PUBLISH_FIRST),
        asks: false,
        run: |shell, id, window, cx| {
            let id = id.to_string();
            shell.go(Screen::Wiki(WikiScreen::PageTasks { id }), window, cx);
        },
    },
];

/// The menu has a line before each of these: what takes something out of the tree is apart.
const LINES: [usize; 2] = [3, 5];

/// Adds them to a menu.
pub fn items(
    menu: PopupMenu,
    target: &Target,
    is_offline: bool,
    shell: &WeakEntity<Shell>,
) -> PopupMenu {
    let id = target.content.id;
    let there = ACTIONS.iter().enumerate();
    let there = there.filter(|(_, it)| (it.is_there)(target));
    let mut last = None;
    there.fold(menu, |menu, (at, action)| {
        let part = LINES.partition_point(|it| at >= *it);
        let menu = match last.replace(part).is_some_and(|it| it != part) {
            true => menu.separator(),
            false => menu,
        };
        let name = (action.name)(target);
        if let Some(why) = action.stops(target, is_offline) {
            let item = PopupMenuItem::element(move |_, cx| {
                let why = div().text_xs().child(why);
                let lines = v_flex().text_color(cx.roles().text_muted);
                lines.child(name).child(why)
            });
            let item = item.icon(Icon::new(action.icon)).disabled(true);
            return menu.item(item.accessibility_label(format!("{name}. {why}")));
        }
        let (shell, run) = (shell.clone(), action.run);
        let item = PopupMenuItem::new(name).icon(Icon::new(action.icon));
        menu.item(item.on_click(move |_, window, cx| {
            // After the menu gave the keyboard back.
            with_shell(
                &shell,
                move |shell, window, cx| run(shell, id, window, cx),
                window,
                cx,
            );
        }))
    })
}

fn run_at<const AT: usize>(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    run_action(&ACTIONS[AT], shell, window, cx);
}

/// For a key: does the action with this icon.
pub fn press(icon: IconName, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    if let Some(action) = ACTIONS.iter().find(|it| it.icon == icon) {
        run_action(action, shell, window, cx);
    }
}

fn run_action(action: &Action, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    if let Some(page) = shell.read_page(window, cx) {
        let id = page.read(cx).id;
        // It can have changed since the palette opened.
        let is_offline = shell.is_offline();
        let why = page.read(cx).about.as_ref().and_then(|it| {
            let is_there = (action.is_there)(&it.target);
            (!is_there)
                .then_some("This page doesn't have that")
                .or_else(|| action.stops(&it.target, is_offline))
        });
        match why {
            Some(why) => shell.say_not_changed(&Refusal::Said(why.into()), cx),
            None => (action.run)(shell, id, window, cx),
        }
    }
}

type Run = fn(&mut Shell, &mut Window, &mut Context<Shell>);

const RUNS: [Run; ACTIONS.len()] = [
    run_at::<0>,
    run_at::<1>,
    run_at::<2>,
    run_at::<3>,
    run_at::<4>,
    run_at::<5>,
    run_at::<6>,
    run_at::<7>,
    run_at::<8>,
    run_at::<9>,
    run_at::<10>,
    run_at::<11>,
    run_at::<12>,
    run_at::<13>,
    run_at::<14>,
    run_at::<15>,
    run_at::<16>,
    run_at::<17>,
    run_at::<18>,
];

/// Those that the page someone reads allows. The palette has no grey rows.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages: Vec<_> = shell.shown_pages().into_iter().flatten().collect();
    let read = shell.wiki.palette_page.get();
    let page = pages.iter().find(|it| Some(it.read(cx).id) == read);
    let page = page.or(pages.first());
    let target = page.and_then(|it| it.read(cx).about.as_ref().map(|it| &it.target));
    let mut all = Vec::new();
    for (action, run) in ACTIONS.iter().zip(RUNS) {
        let can =
            |it: &&Target| (action.is_there)(it) && action.stops(it, shell.is_offline()).is_none();
        if let Some(target) = target.filter(can) {
            let name = (action.name)(target).trim_end_matches('…');
            all.push(Command {
                name: format!("This page: {name}").into(),
                icon: action.icon,
                keys: match action.icon {
                    IconName::Eye => Some(watching::NAME),
                    IconName::Star => Some(usual_keys::STAR),
                    IconName::Share2 => Some(usual_keys::SHARE),
                    IconName::Tag => Some(usual_keys::LABELS),
                    _ => None,
                },
                run,
            });
        }
    }
    if page.is_some_and(|it| it.read(cx).heading.is_some()) {
        all.push(Command {
            name: "Copy link to this heading".into(),
            icon: IconName::Link,
            keys: None,
            run: |shell, window, cx| {
                if let Some(page) = shell.read_page(window, cx) {
                    share::copy_heading(shell, &page, cx);
                }
            },
        });
    }
    all
}

/// Why something didn't get in the queue.
pub enum Refusal {
    NotNow(NotNow),
    Said(String),
}

impl From<NotNow> for Refusal {
    fn from(why: NotNow) -> Refusal {
        Refusal::NotNow(why)
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NotNow(why) => why.fmt(f),
            Refusal::Said(why) => f.write_str(why),
        }
    }
}

/// Changes the copy with one of the functions of the store that are about content.
pub fn plainly<T>(done: Result<Result<T, NotNow>, StoreError>) -> Result<T, Refusal> {
    match done {
        Ok(done) => done.map_err(Refusal::from),
        Err(_) => Err(Refusal::Said(NOT_NOW.into())),
    }
}

impl Shell {
    /// `None` without sync. Then nobody can be asked.
    pub(super) fn ask_around(&self) -> Option<Arc<dyn AskAround>> {
        self.wiki.around.clone().or_else(|| {
            let ask = self.sync.as_ref().and_then(|it| it.wiki())?.ask();
            Some(Arc::new(ask) as Arc<dyn AskAround>)
        })
    }

    pub(super) fn target(&self, id: u64) -> Option<Target> {
        let read = self.wiki.copy.read(|store| Target::read(store, id));
        read.ok().flatten().flatten()
    }

    /// Changes the copy in the background, one after the other, so the last press counts. What is
    /// done shows everywhere and goes to Confluence.
    pub(super) fn change_around<T: Send + 'static>(
        &mut self,
        id: u64,
        act: impl FnOnce(&mut Store, DateTime<Utc>) -> Result<T, Refusal> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, Refusal>> {
        let mut away = self.wiki.copy.away();
        let before = self.wiki.changing.take();
        let (sender, receiver) = async_channel::bounded(1);
        self.wiki.changing = Some(cx.background_spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            let done = away.with(|store| Ok(act(store, Utc::now())));
            let _ = sender.try_send(done.unwrap_or_else(|_| Err(Refusal::Said(NOT_NOW.into()))));
        }));
        cx.spawn(async move |shell, cx| {
            let done = receiver.recv().await;
            let done = done.unwrap_or_else(|_| Err(Refusal::Said(NOT_NOW.into())));
            if done.is_ok() {
                let _ = shell.update(cx, |shell, cx| shell.changed_around(id, cx));
            }
            done
        })
    }

    fn changed_around(&mut self, id: u64, cx: &mut Context<Self>) {
        self.tell_pages(&WikiEvent::Edits, cx);
        self.tell_refused(cx);
        // The page itself can be behind another screen.
        self.read_page_again(id, cx);
        let space = self.target(id).map(|it| it.content.space);
        if let Some(space) = space {
            // Such as its emoji and its lock.
            self.tell_tree(&WikiEvent::Tree(space), cx);
        }
        self.tell_home(&WikiEvent::Changed(vec![id]), cx);
        self.tell_tasks(&WikiEvent::Edits, cx);
        self.wiki.finder.update(cx, |finder, cx| {
            finder.hear(&WikiEvent::Changed(vec![id]), cx);
        });
        for list in self.screens.all::<ManageView>() {
            list.update(cx, |it, cx| it.hear(&WikiEvent::Edits, cx));
        }
        self.send_wiki_edits(cx);
    }

    /// The same, with a message that has "Undo" when there is something to say. A refusal is said
    /// too.
    pub(super) fn change_content(
        &mut self,
        id: u64,
        said: Option<String>,
        act: impl FnOnce(&mut Store, DateTime<Utc>) -> Result<Undo, Refusal> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.change_around(id, act, cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| match done {
                Ok(undo) => {
                    if let Some(said) = said {
                        shell.say_changed(id, said, undo, cx);
                    }
                }
                Err(why) => shell.say_not_changed(&why, cx),
            });
        })
        .detach();
    }

    /// Says it once, and once more after a restart, when Confluence refused a change, because the page can be closed by now, or
    /// behind an editor. The line above the page stays.
    pub(super) fn tell_refused(&mut self, cx: &mut Context<Self>) {
        let read = self.wiki.copy.read(|store| {
            let mut all = Vec::new();
            for it in store.edits()?.into_iter().filter(needs_someone) {
                let content = store.content(it.content)?;
                // What is in the trash can only be opened there.
                let is_there = |of: &Content| of.status == Life::Trashed && is_of_trash(&it);
                let trash = content.as_ref().filter(|of| is_there(of));
                let trash = trash.map(|of| space::trash(of.space));
                let title = match content {
                    Some(content) => Some(content.title),
                    None => store.space(it.content)?.map(|it| it.name),
                };
                // The settings of a space say what happened to those.
                let is_setting = SETTING_STEPS.contains(&&*it.step) && title.is_some();
                let trash = trash.or(is_setting.then(|| settings(it.content)));
                all.push((it, title, trash));
            }
            let batches = store.batches()?.into_iter().map(|it| it.made);
            Ok((all, batches.collect::<HashSet<_>>()))
        });
        let Ok(Some((all, batches))) = read else {
            return;
        };
        let told: HashSet<i64> = all.iter().map(|it| it.0.id).collect();
        // One that goes again and is refused again is said again.
        let before = std::mem::replace(&mut self.wiki.told, told);
        // What is only in the trash of Confluence has its title there.
        let trashes = self.screens.all::<TrashView>();
        let listed = |id| trashes.iter().find_map(|it| it.read(cx).has(id));
        let all = all.into_iter().map(|(edit, title, trash)| {
            let (named, there) = listed(edit.content).unzip();
            (edit, title.or(named), trash.or(there))
        });
        let all: Vec<_> = all.collect();
        let mut grouped = HashSet::new();
        for (edit, title, trash) in &all {
            if before.contains(&edit.id) {
                continue;
            }
            let (title, trash) = (title.clone(), trash.clone());
            // Many in one trash are one message, because that has them all. Anything else is said
            // with its name and a way to it.
            // Of several that someone changed at once, the list of what waits has them all.
            let is_batch = trash.is_none() && batches.contains(&edit.made);
            let is_with = |(it, _, there): &&(WikiEdit, Option<String>, Option<Screen>)| {
                it.id == edit.id
                    || trash.is_some() && *there == trash && is_same_trouble(it, edit)
                    || is_batch && it.made == edit.made
            };
            let same: Vec<i64> = all.iter().filter(is_with).map(|it| it.0.id).collect();
            // The trash itself says it, with what to do, right where this would be.
            let view = self.screens.view();
            let view = view.and_then(|it| it.downcast::<TrashView>().ok());
            if view.is_some_and(|it| it.update(cx, |it, cx| it.says(edit.id, cx))) {
                continue;
            }
            let view = self.screens.view();
            let view = view.and_then(|it| it.downcast::<SettingsView>().ok());
            if view.is_some_and(|it| it.update(cx, |it, cx| it.says(edit.id, cx))) {
                continue;
            }
            struct Refused;
            // Many at once are one message, in the place of the one that was there for the first.
            let said = match same.len() {
                1 => Notification::error(words_of(edit))
                    .title(title.unwrap_or_else(|| "Confluence".into())),
                count => Notification::error(words_of(edit)).title(format!("{count} items")),
            };
            if !grouped.insert(same[0]) {
                continue;
            }
            let said = said.id1::<Refused>(same[0] as u64);
            if is_batch && same.len() > 1 {
                let shell = cx.weak_entity();
                let said = said.message("These need you, and the others go on.");
                let said = said.action(move |_, _, cx| {
                    let shell = shell.clone();
                    Button::new("show-refused")
                        .label("Show them")
                        .on_click(cx.listener(move |note, _, window, cx| {
                            note.dismiss(window, cx);
                            with_shell(
                                &shell,
                                |shell, window, cx| shell.show_pending(window, cx),
                                window,
                                cx,
                            );
                        }))
                });
                self.notify(said, cx);
                continue;
            }
            let shown = self.shown_pages().into_iter().flatten();
            let is_shown = shown
                .into_iter()
                .any(|it| it.read(cx).refused.iter().any(|it| it.id == edit.id));
            if edit.state == WikiState::Asks {
                let (shell, id) = (cx.weak_entity(), edit.id);
                let said = said.action(move |_, _, cx| {
                    let shell = shell.clone();
                    Button::new("answer-edit")
                        .label("Answer…")
                        .on_click(cx.listener(move |note, _, window, cx| {
                            note.dismiss(window, cx);
                            let answer =
                                move |shell: &mut Shell,
                                      window: &mut Window,
                                      cx: &mut Context<Shell>| {
                                    shell.answer_edit(id, window, cx);
                                };
                            with_shell(&shell, answer, window, cx);
                        }))
                });
                self.notify(said, cx);
                continue;
            }
            // When nobody knows whether it was made, another one could be the second.
            if edit.step == "make space" && matches!(edit.state, WikiState::Refused(_)) {
                let (shell, id) = (cx.weak_entity(), edit.id);
                let said = said.action(move |_, _, cx| {
                    let shell = shell.clone();
                    Button::new("change-new-space")
                        .label("Change…")
                        .on_click(cx.listener(move |note, _, window, cx| {
                            note.dismiss(window, cx);
                            let change =
                                move |shell: &mut Shell,
                                      window: &mut Window,
                                      cx: &mut Context<Shell>| {
                                    shell.change_new_space(id, window, cx);
                                };
                            with_shell(&shell, change, window, cx);
                        }))
                });
                self.notify(said, cx);
                continue;
            }
            let links = edit.item_links();
            if !links.is_empty() {
                let shell = cx.weak_entity();
                let said = said.action(move |_, _, cx| {
                    let (shell, links) = (shell.clone(), links.join("\n"));
                    Button::new("copy-item-links")
                        .label("Copy")
                        .on_click(cx.listener(move |note, _, window, cx| {
                            note.dismiss(window, cx);
                            let _ = shell.update(cx, |shell, cx| {
                                shell.copy_text(links.clone(), "Copied".into(), cx);
                            });
                        }))
                });
                self.notify(said, cx);
                continue;
            }
            let is_nowhere = matches!(&*edit.step, "restore" | "purge") && trash.is_none();
            let is_space = SPACE_STEPS.contains(&&*edit.step)
                || SETTING_STEPS.contains(&&*edit.step) && trash.is_none();
            if is_shown || is_new(edit.content) || is_space || is_nowhere {
                self.notify(said, cx);
                continue;
            }
            let (shell, id) = (cx.weak_entity(), edit.content);
            let said = said.action(move |_, _, cx| {
                let (shell, trash) = (shell.clone(), trash.clone());
                Button::new("open-refused")
                    .label("Open")
                    .on_click(cx.listener(move |note, _, window, cx| {
                        note.dismiss(window, cx);
                        let trash = trash.clone();
                        let open =
                            move |shell: &mut Shell,
                                  window: &mut Window,
                                  cx: &mut Context<Shell>| {
                                if let Some(trash) = trash {
                                    return shell.go(trash, window, cx);
                                }
                                shell.open_content(id, None, How::Here, Where::Main, window, cx);
                            };
                        with_shell(&shell, open, window, cx);
                    }))
            });
            self.notify(said, cx);
        }
    }

    pub(super) fn say_not_changed(&self, why: &Refusal, cx: &mut Context<Self>) {
        self.notify(
            Notification::error(why.to_string()).title("Nothing changed"),
            cx,
        );
    }

    pub(super) fn say_changed(
        &mut self,
        id: u64,
        said: String,
        undo: Undo,
        cx: &mut Context<Self>,
    ) {
        let time = std::time::Duration::from_secs(10);
        self.say_changed_for(time, id, said, undo, cx);
    }

    pub(super) fn say_changed_for(
        &mut self,
        time: std::time::Duration,
        id: u64,
        said: String,
        undo: Undo,
        cx: &mut Context<Self>,
    ) {
        if undo.is_empty() {
            // The copy didn't know how it was.
            return self.say(said, cx);
        }
        let back = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            let (undo, all) = (undo.clone(), undo.contents());
            // Confluence is asked again about what the copy doesn't have.
            all.iter().for_each(|id| shell.wiki.details.forget(*id));
            let count = all.len();
            let act = move |store: &mut Store, now: DateTime<Utc>| {
                if count > 1 {
                    plainly(store.start_batch("undo", count, now).map(Ok))?;
                }
                plainly(store.undo(&undo, now))
            };
            let changing = shell.change_around(id, act, cx);
            cx.spawn(async move |shell, cx| {
                let done = changing.await;
                let _ = shell.update(cx, |shell, cx| match done {
                    Ok(again) => {
                        if count > 1 {
                            shell.on_wiki(WikiEvent::Changed(all), cx);
                        }
                        let stays = match again.stays() {
                            0 => return,
                            1 => "1 item can still have the change. Jirst doesn't know what it had before"
                                .into(),
                            count => format!(
                                "{} can still have the change. Jirst doesn't know what they had before",
                                manage::items(count)
                            ),
                        };
                        shell.say(stays, cx);
                    }
                    Err(why) => shell.say_not_changed(&why, cx),
                });
            })
            .detach();
        };
        self.say_with_undo_for((time, id), "undo-around", said, back, cx);
    }

    pub(super) fn press_content_star(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(target) = self.target(id) else {
            return;
        };
        // A star shows itself.
        let on = !target.is_starred();
        self.change_content(
            id,
            None,
            move |store, now| plainly(store.star(id, on, now)),
            cx,
        );
    }
}

/// A question before something that can't simply be taken back.
pub fn ask(
    title: String,
    description: &'static str,
    yes: &'static str,
    act: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, act) = (SharedString::from(title), std::rc::Rc::new(act));
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let act = act.clone();
        let buttons = DialogButtonProps::default();
        let buttons = buttons.ok_text(yes).cancel_text("Cancel");
        dialog
            .bg(cx.roles().menu)
            .entrance(DialogEntrance::None)
            .title(title.clone())
            .description(description)
            .button_props(buttons.ok_variant(ButtonVariant::Danger))
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                // After the dialog gave the keyboard back.
                let act = act.clone();
                window.defer(cx, move |window, cx| act(window, cx));
                true
            })
    });
}

// In the row above a page.

/// Only when there is room. The menu has it too.
pub fn star(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let target = &page.about.as_ref()?.target;
    if page.is_narrow() || target.is_unpublished() || target.content.extras.is_none() {
        return None;
    }
    let id = page.id;
    let what = page.kind().to_lowercase();
    let button = ui::star(
        "star-page".into(),
        &what,
        &target.content.title,
        target.is_starred(),
        cx,
    );
    let button = button.on_click(cx.listener(move |page, _, window, cx| {
        page.with_shell(
            move |shell, _, cx| shell.press_content_star(id, cx),
            window,
            cx,
        );
    }));
    Some(button.into_any_element())
}

/// Says whether everyone can see it, also when there is little room and it is limited.
pub fn lock(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let target = &page.about.as_ref()?.target;
    let (icon, text) = target.lock();
    if page.is_narrow() && icon == IconName::LockOpen {
        return None;
    }
    let button = Button::new("page-lock")
        .ghost()
        .small()
        .icon(icon)
        .accessibility_label(format!("Restrictions. {text}"))
        .tooltip(text)
        .disabled(target.content.kind == Kind::Link)
        .on_click(run_on_page(restrict::open, cx));
    Some(button.into_any_element())
}

type OnPage = fn(&mut Shell, u64, &mut Window, &mut Context<Shell>);

/// What a button on the page does with that page.
pub fn run_on_page(
    run: OnPage,
    cx: &Context<PageView>,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |page, _, window, cx| {
        let id = page.id;
        page.with_shell(
            move |shell, window, cx| run(shell, id, window, cx),
            window,
            cx,
        );
    })
}

/// What has a button of its own where there is room.
fn link_items(menu: PopupMenu, url: &Url, shell: &WeakEntity<Shell>) -> PopupMenu {
    let (copied, opened, shell) = (url.to_string(), url.clone(), shell.clone());
    let copy = PopupMenuItem::new("Copy link").icon(IconName::Link);
    let copy = copy.on_click(move |_, window, cx| {
        let url = copied.clone();
        let copy = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.copy_text(url, "Copied the link".into(), cx);
        };
        with_shell(&shell, copy, window, cx);
    });
    let open = PopupMenuItem::new("Open in browser").icon(IconName::ExternalLink);
    let open = open.on_click(move |_, _, cx| cx.open_url(opened.as_str()));
    menu.item(copy).item(open).separator()
}

/// "More actions", also while someone edits the page.
pub fn more(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let target = page.about.as_ref()?.target.clone();
    let shell = page.shell.clone();
    let this = cx.weak_entity();
    let url = page.url().filter(|_| page.is_tight());
    let has_heading = page.heading.is_some() && page.editor.is_none();
    let can_present = page.can_present(cx);
    let is_offline = page.is_offline(cx);
    let button = Button::new("page-actions")
        .ghost()
        .small()
        // An editor has a menu with dots of its own.
        .icon(match page.editor {
            Some(_) => IconName::SlidersHorizontal,
            None => IconName::Ellipsis,
        })
        .tooltip("More actions for this page")
        .accessibility_label("More actions for this page")
        .dropdown_menu(move |menu: PopupMenu, window, _| {
            let room = window.viewport_size().height * 0.8;
            let menu = menu.min_w(px(220.)).max_h(room).scrollable(true);
            let menu = match &url {
                Some(url) => link_items(menu, url, &shell),
                None => menu,
            };
            let menu = match can_present {
                true => {
                    let (this, shell) = (this.clone(), shell.clone());
                    let item = PopupMenuItem::new("Present").icon(IconName::Presentation);
                    let item = item.on_click(move |_, window, cx| {
                        let this = this.clone();
                        let present =
                            move |shell: &mut Shell,
                                  window: &mut Window,
                                  cx: &mut Context<Shell>| {
                                if let Some(page) = this.upgrade() {
                                    shell.start_presenting(page, window, cx);
                                }
                            };
                        with_shell(&shell, present, window, cx);
                    });
                    menu.item(item).separator()
                }
                false => menu,
            };
            let menu = items(menu, &target, is_offline, &shell);
            if !has_heading {
                return menu;
            }
            let (this, shell) = (this.clone(), shell.clone());
            let item = PopupMenuItem::new("Copy link to this heading").icon(IconName::Link);
            menu.item(item.on_click(move |_, window, cx| {
                let this = this.clone();
                let copy = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                    if let Some(page) = this.upgrade() {
                        share::copy_heading(shell, &page, cx);
                    }
                };
                with_shell(&shell, copy, window, cx);
            }))
        });
    Some(button.into_any_element())
}

// What Confluence refused.

/// What a change is about, for those that this file and its neighbours make.
pub fn what(edit: &WikiEdit) -> Option<String> {
    let to = &edit.data["to"];
    Some(match &*edit.step {
        "label" if *to == true => format!("The label “{}”", edit.about),
        "label" => format!("Removing the label “{}”", edit.about),
        "star" => "Your star".into(),
        "star space" => "The star of this space".into(),
        "like" => "Your like".into(),
        "tick" => "The action item that you ticked".into(),
        "watch" => "Watching this".into(),
        "watch space" => "Watching this space".into(),
        "watcher" => "The change of who watches".into(),
        "status" => "The new page status".into(),
        "owner" => "The new owner".into(),
        "emoji" => "The new emoji".into(),
        "width" => "The new width".into(),
        "cover" => "The new header picture".into(),
        "file" if edit.data["cover"] == true => "The new header picture".into(),
        "restrict" => "The change of who can see and edit this".into(),
        "classification" => "The new classification".into(),
        "make space" => match edit.data["name"].as_str() {
            Some(name) => format!("The new space “{name}”"),
            None => "The new space".into(),
        },
        "space" => match &*edit.about {
            "name" => "The new name of this space".into(),
            "description" => "The new description of this space".into(),
            "home" => "The new overview of this space".into(),
            _ if edit.is_on() => "Archiving this space".into(),
            _ => "Bringing this space back".into(),
        },
        "category" if *to == true => format!("The category “{}”", edit.about),
        "category" => format!("Removing the category “{}”", edit.about),
        "delete space" => "Deleting this space".into(),
        "role" => "The change of who can use this space".into(),
        "theme" => "The new theme of this space".into(),
        "new level" => "The new classification of new pages".into(),
        LINK_ITEMS => make_item::named(edit),
        _ => return tree_menu::what(edit).map(String::from),
    })
}

/// Those of a page that wait for this person.
pub fn refused(all: &[WikiEdit], content: u64, space: u64) -> Vec<WikiEdit> {
    let is_here = |it: &&WikiEdit| {
        it.content == content || it.content == space && SPACE_STEPS.contains(&&*it.step)
    };
    let all = all.iter().filter(is_here);
    all.filter(|it| needs_someone(it)).cloned().collect()
}

/// Those that are about a space, and show on its pages.
const SPACE_STEPS: [&str; 3] = ["watch space", "watcher", "star space"];

/// Those that the settings of a space have a line for.
pub const SETTING_STEPS: [&str; 6] = [
    "space",
    "category",
    "delete space",
    "role",
    "theme",
    "new level",
];

/// Whether one line can be about both: the same went wrong for the same reason, and there is nothing
/// to choose for each.
pub fn is_same_trouble(a: &WikiEdit, b: &WikiEdit) -> bool {
    let is_alike = tree_menu::what(a).is_some() && a.step == b.step && a.state == b.state;
    let is_single = match &a.state {
        WikiState::Refused(why) => matches!(why, Why::TitleTaken(_)) || a.stayed().len() > 1,
        _ => true,
    };
    a.id == b.id || is_alike && !is_single
}

pub fn needs_someone(it: &WikiEdit) -> bool {
    let is_stopped = match &it.state {
        WikiState::Refused(_) | WikiState::Unsure => true,
        // A publish that asks, or that is in conflict, has a place of its own.
        WikiState::Asks | WikiState::Conflict => tree_menu::what(it).is_some() || it.step == "role",
        _ => false,
    };
    is_stopped && what(it).is_some()
}

pub fn words_of(edit: &WikiEdit) -> String {
    let what = what(edit).unwrap_or_default();
    let stayed = edit.stayed().len();
    match &edit.state {
        // Several can go at once, and the edit is about those that didn't.
        WikiState::Refused(why) if edit.step == "archive" && stayed > 1 => {
            format!("{stayed} pages weren't archived: {why}")
        }
        // The work item itself is in Jira.
        WikiState::Refused(why) if edit.step == LINK_ITEMS => make_item::not_linked(edit, why),
        WikiState::Refused(why) => format!("{what} didn't arrive: {why}"),
        WikiState::Asks => format!("{what} waits for you, because more people could see it"),
        WikiState::Conflict => match edit.data["theirs"].as_str() {
            // That one has the id of a role.
            Some(title) if edit.step != "role" => {
                format!("{what} waits for you. Someone else renamed this to {title}")
            }
            _ => format!("{what} waits for you, because someone else changed it too"),
        },
        _ => format!("Confluence didn't say whether it got this: {what}"),
    }
}

/// A line above the page for each, with what to do. It stays until someone did that.
pub fn refusals(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    // A database says at its entries what happened to those.
    let is_entries = |it: &&WikiEdit| matches!(&*it.step, "add entries" | "change entries");
    let refused = page.refused.iter().filter(|it| !is_entries(it));
    let refused: Vec<_> = refused.collect();
    if refused.is_empty() {
        return None;
    }
    let roles = cx.roles();
    let lines = refused.into_iter().map(|edit| {
        let id = edit.id;
        let what = what(edit).unwrap_or_default();
        let text = words_of(edit);
        let again = match &edit.state {
            WikiState::Refused(Why::LocksYouOut) => "Do it anyway",
            WikiState::Refused(_) => "Try again",
            WikiState::Asks => "Answer…",
            WikiState::Conflict => "Use mine",
            _ => "Look again",
        };
        let is_lockout = edit.state == WikiState::Refused(Why::LocksYouOut);
        let on = |act: fn(&mut Store, i64) -> Result<(), Refusal>| {
            cx.listener(move |page: &mut PageView, _, window, cx| {
                let content = page.id;
                // The buttons go with the line.
                page.focus(cx).focus(window, cx);
                page.with_shell(
                    move |shell, _, cx| {
                        shell.wiki.details.forget(content);
                        let done = shell.change_around(content, move |it, _| act(it, id), cx);
                        cx.spawn(async move |shell, cx| {
                            if let Err(why) = done.await {
                                let _ = shell.update(cx, |it, cx| it.say_not_changed(&why, cx));
                            }
                        })
                        .detach();
                    },
                    window,
                    cx,
                );
            })
        };
        let again = Button::new(("change-again", id as u64))
            .small()
            .label(again)
            .accessibility_label(format!("{again}: {what}"));
        let again = match (&edit.state, is_lockout) {
            (WikiState::Asks, _) => again.on_click(cx.listener(move |page, _, window, cx| {
                let answer =
                    move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                        shell.answer_edit(id, window, cx);
                    };
                page.with_shell(answer, window, cx);
            })),
            (_, true) => again.on_click(on(|it, id| plainly(it.restrict_anyway(id).map(Ok)))),
            (_, false) => again.on_click(on(|it, id| plainly(it.retry(id).map(Ok)))),
        };
        let undo = Button::new(("change-back", id as u64))
            .ghost()
            .small()
            .label("Undo")
            .accessibility_label(format!("Undo: {what}"))
            .on_click(on(|it, id| plainly(it.drop_edit(id))));
        let links = edit.item_links();
        let copy = (!links.is_empty()).then(|| {
            Button::new(("copy-links", id as u64))
                .small()
                .label("Copy")
                .accessibility_label(format!("Copy {what}"))
                .on_click(cx.listener(move |page, _, window, cx| {
                    let links = links.join("\n");
                    let copy = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                        shell.copy_text(links, "Copied".into(), cx);
                    };
                    page.with_shell(copy, window, cx);
                }))
        });
        h_flex()
            .id(("refused", id as u64))
            .role(Role::Note)
            .aria_label(text.clone())
            .test_support()
            .pl_3()
            .pr_1p5()
            .py_1p5()
            .gap_2()
            .flex_wrap()
            .rounded(cx.theme().radius)
            .bg(roles.warning_tint)
            .text_sm()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(roles.warning),
            )
            .child(div().flex_1().min_w(px(200.)).child(text))
            .child(h_flex().gap_2().child(undo).children(copy).child(again))
    });
    let lines: Vec<_> = lines.collect();
    let all = v_flex().pt_4().gap_2().children(lines);
    Some(all.into_any_element())
}
