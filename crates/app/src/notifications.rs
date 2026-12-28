//! What others did to your work: the bell, the list behind it, and the messages on the desktop.

pub mod settings;
#[cfg(test)]
pub(crate) mod tests;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet, hash_map::Entry},
    env,
    hash::{BuildHasher, Hasher, RandomState},
    ops::Range,
    rc::Rc,
    time::Instant,
};

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    MouseButton, MouseDownEvent, Pixels, Render, Role, ScrollHandle, ScrollStrategy, SharedString,
    SystemNotification, SystemNotificationAction, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        switch::Switch,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    notices::{Group, Notice, NoticeKind, NoticeStore, Subject, Which, Wishes},
    search::Part,
    store::{Store, StoreError},
    wiki::{self, notices::News},
};

use crate::{
    board::{
        BoardArea, Step,
        card::{summary, work_type},
    },
    desktop,
    panel::{Panel, time_text, when},
    screens::{Screen, counted_tabs},
    shell::{LocalCopy, Shell},
    shortcuts::CARDS,
    theme::{ActiveRoles, lifted_shadow, ring, seen, unseen},
    ui::{chosen, clamped, name, person, section},
    wiki::{
        copy::WikiCopy,
        links::{How, look_of},
        page::{Goal, Where},
        side::Side,
        tree::letters,
    },
    window_tabs::opens::*,
};

/// How many work items the list reads at once.
const PAGE: usize = 50;
/// From this many at the same time, they are one message on the desktop.
const MANY: usize = 5;
const WIDEST: Pixels = px(720.);
const NARROW: Pixels = px(400.);
/// Under this, the tools with the menu of the sides don't fit on one line.
const TOOLS: Pixels = px(460.);
const HEADING: Pixels = px(36.);
/// A row without the text of a comment.
const ROW: Pixels = px(60.);
/// One line of that text.
const LINE: Pixels = px(20.);
/// Everything beside the text in a row.
const BESIDE: Pixels = px(120.);

/// Who did it, what they did, and what they wrote. Nobody is named when Jira doesn't say who.
fn parts(notice: &Notice) -> (Option<SharedString>, SharedString, Option<&str>) {
    let name = notice.by.as_ref().map(|by| by.name.clone());
    let someone = Some(SharedString::from(name.unwrap_or("Someone".into())));
    match &notice.kind {
        // That is a sentence of its own.
        NoticeKind::Mentioned { comment: None } => (None, notice.words.clone().into(), None),
        NoticeKind::Mentioned { .. } => (someone, "mentioned you".into(), Some(&notice.words)),
        NoticeKind::Commented { .. } => (someone, "commented".into(), Some(&notice.words)),
        NoticeKind::Page(news) => {
            let what = match news {
                News::Mentioned { comment: Some(_) } => "mentioned you",
                News::Replied { .. } => "replied to you",
                News::Commented { .. } => "commented",
                News::Task => "gave you an action item",
                // Confluence only says how many.
                News::Liked => return (None, notice.words.clone().into(), None),
                News::Mentioned { comment: None }
                | News::Resolved { .. }
                | News::Changed
                | News::Posted => return (someone, notice.words.clone().into(), None),
            };
            (someone, what.into(), Some(&notice.words))
        }
        _ => (someone, notice.words.clone().into(), None),
    }
}

fn sentence(notice: &Notice) -> String {
    match parts(notice) {
        (Some(who), what, _) => format!("{who} {what}"),
        (None, what, _) => what.into(),
    }
}

/// Where in its work item or page a notice goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    Top,
    Comment(String),
    /// The first mention in the text of a page.
    Mention,
    Task,
}

fn spot_of(notice: &Notice) -> Spot {
    match &notice.kind {
        NoticeKind::Mentioned { comment: Some(id) } => Spot::Comment(id.clone()),
        NoticeKind::Commented { comment } => Spot::Comment(comment.clone()),
        NoticeKind::Page(News::Mentioned { comment: None }) => Spot::Mention,
        NoticeKind::Page(News::Task) => Spot::Task,
        NoticeKind::Page(news) => match news.comment() {
            Some(id) => Spot::Comment(id.to_string()),
            None => Spot::Top,
        },
        _ => Spot::Top,
    }
}

/// Of several about one thing: the last one that nobody read and that is about a place.
pub(crate) fn spot_in(notices: &[Notice]) -> Spot {
    let mut unread = notices.iter().filter(|it| !it.read).map(spot_of);
    let last = notices.first().map(spot_of);
    let unread = unread.find(|it| *it != Spot::Top);
    unread.or(last).unwrap_or(Spot::Top)
}

/// What the main window knows of notifications.
#[derive(Default)]
pub struct Notices {
    /// Direct ones, and others.
    unread: (usize, usize),
    /// The same for pages.
    unread_pages: (usize, usize),
    /// The messages of this run, by their tag. A click on one comes only while Jirst runs.
    shown: HashMap<SharedString, Shown>,
    /// The person can see this window now.
    is_active: bool,
    /// Counts those of pages. A newer one takes the place of an older one.
    counting: Option<Task<()>>,
}

impl Notices {
    pub fn new(window: &Window) -> Notices {
        Notices {
            is_active: window.is_window_active(),
            ..Notices::default()
        }
    }
}

/// What a message on the desktop says.
struct Message {
    tag: String,
    ids: Vec<String>,
    shown: Shown,
    title: String,
    body: String,
}

struct Shown {
    subjects: Vec<Subject>,
    /// For a message about one thing. The others open the list.
    about: Option<Spot>,
}

/// Puts these, the newest first, in messages: many at once in one, which `true` says.
fn bundled(all: Vec<Notice>, is_first: bool) -> Vec<(Vec<Notice>, bool)> {
    match all.len() {
        0 => Vec::new(),
        count if count >= MANY || (is_first && count > 1) => vec![(all, true)],
        // The newest comes last, so it is on top.
        _ => all.into_iter().rev().map(|it| (vec![it], false)).collect(),
    }
}

impl Message {
    fn new(about: &[Notice], is_many: bool, (title, body): (String, String)) -> Message {
        Message {
            tag: random_tag(),
            ids: about.iter().map(|it| it.id.clone()).collect(),
            shown: Shown {
                subjects: about.iter().map(Notice::subject).collect(),
                about: (!is_many).then(|| spot_of(&about[0])),
            },
            title,
            body,
        }
    }
}

/// Says nothing about the work, because the system keeps it.
fn random_tag() -> String {
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

impl Shell {
    fn with_store<R>(&self, act: impl FnOnce(&mut Store) -> R) -> Option<R> {
        self.copy.store.borrow_mut().as_mut().map(act)
    }

    /// Whether this work item is in front of the person.
    fn is_looking_at(&self, item: u64, cx: &App) -> bool {
        self.notices.is_active && !self.is_covered() && self.panel.read(cx).item() == Some(item)
    }

    /// Someone came back to the window, or left it.
    pub(crate) fn window_active(&mut self, is_active: bool, cx: &mut Context<Self>) {
        self.notices.is_active = is_active;
        let item = self.panel.read(cx).item();
        if let Some(item) = item.filter(|item| self.is_looking_at(*item, cx)) {
            self.mark_notices(&[item], cx);
        }
        let pages = self.pages_in_view(cx);
        if !pages.is_empty() && self.notices.unread_pages != (0, 0) {
            self.mark_pages(&pages, cx);
        }
    }

    /// Sync has new ones. With `JIRST_TIMING=1`, prints how long it took until each message.
    pub(crate) fn take_notices(&mut self, new: &[String], is_first: bool, cx: &mut Context<Self>) {
        let started = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        let read = self.with_store(|store| {
            // Who turned the details off must not see them after an error.
            let wishes = store.wishes().unwrap_or_else(|_| Wishes {
                details: false,
                ..Wishes::default()
            });
            let is_paused = settings::paused_until(store, Utc::now()).is_some();
            (store.notices(new).unwrap_or_default(), wishes, is_paused)
        });
        let Some((mut all, wishes, is_paused)) = read else {
            return;
        };
        let seen: HashSet<u64> = all.iter().map(|it| it.item).collect();
        let seen: Vec<u64> = seen
            .into_iter()
            .filter(|item| self.is_looking_at(*item, cx))
            .collect();
        if !seen.is_empty() {
            self.with_store(|store| drop(store.mark_read(&seen, None)));
        }
        let is_quiet = is_paused || self.is_covered();
        all.retain(|it| {
            let item = self.item(it.item);
            let space = item
                .as_ref()
                .and_then(|it| it.fields["project"]["id"].as_str());
            !is_quiet && !seen.contains(&it.item) && wishes.on_desktop(it, space)
        });
        for (about, is_many) in bundled(all, is_first) {
            let text = match is_many {
                true => (format!("{} new notifications", about.len()), String::new()),
                false => self.message(&about[0], &wishes),
            };
            let message = Message::new(&about, is_many, text);
            // First, because one that comes twice is worse than one that is missing.
            let told = |store: &mut Store| store.told(&message.ids, Some(&message.tag)).is_ok();
            if self.with_store(told) != Some(true) {
                continue;
            }
            self.show_message(message, cx);
            if let Some(started) = started {
                println!("message after {} ms", started.elapsed().as_millis());
            }
        }
        // Otherwise the next start tells them again.
        self.with_store(|store| drop(store.told(new, None)));
        if let Some(list) = self.screens.notifications() {
            list.update(cx, |list, cx| list.news(new, cx));
        }
        self.notices_changed(cx);
    }

    fn show_message(&mut self, message: Message, cx: &mut Context<Self>) {
        let tag = SharedString::from(message.tag);
        self.notices.shown.insert(tag.clone(), message.shown);
        cx.show_system_notification(SystemNotification {
            tag,
            title: message.title.into(),
            body: message.body.into(),
            actions: vec![SystemNotificationAction {
                id: desktop::READ.into(),
                label: "Mark as read".into(),
            }],
        });
    }

    /// The pages in front of the person.
    fn pages_in_view(&self, cx: &App) -> Vec<u64> {
        if !self.notices.is_active || self.is_covered() {
            return Vec::new();
        }
        let shown = self.shown_pages().into_iter().flatten();
        shown.map(|it| it.read(cx).id).collect()
    }

    /// The sync of Confluence has new ones. Its copy is written in the background, because it can be
    /// writing itself.
    pub(crate) fn take_page_notices(
        &mut self,
        new: Vec<String>,
        is_first: bool,
        cx: &mut Context<Self>,
    ) {
        let about = self.with_store(|store| {
            // Who turned the details off must not see them after an error.
            let details = store.wishes().is_ok_and(|it| it.details);
            (details, settings::paused_until(store, Utc::now()).is_some())
        });
        let Some((details, is_paused)) = about else {
            return;
        };
        let read = self.wiki.copy.read(|store| {
            let mut all = Vec::new();
            for notice in store.notices(&new)? {
                match store.content(notice.item) {
                    Ok(Some(page)) => all.push((notice, page.space, page.title)),
                    // One that can't be read doesn't hold up the others.
                    Ok(None) | Err(StoreError::Damaged) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok((store.wishes()?, all))
        });
        // The next start tells them.
        let Ok(Some((wishes, mut all))) = read else {
            return;
        };
        let mut seen = self.pages_in_view(cx);
        seen.retain(|page| all.iter().any(|it| it.0.item == *page));
        let is_quiet = is_paused || self.is_covered();
        all.retain(|(it, space, _)| {
            !is_quiet && !seen.contains(&it.item) && wishes.on_desktop(it, Some(*space))
        });
        let titles: HashMap<u64, String> = all.iter().map(|it| (it.0.item, it.2.clone())).collect();
        let all = all.into_iter().map(|it| it.0).collect();
        let messages: Vec<Message> = bundled(all, is_first)
            .into_iter()
            .map(|(about, is_many)| {
                let count = about.len();
                let text = match is_many {
                    true => (
                        format!("{count} new notifications in Confluence"),
                        String::new(),
                    ),
                    false if !details => (without_details(&about[0]).into(), String::new()),
                    false => page_message(&about[0], &titles),
                };
                Message::new(&about, is_many, text)
            })
            .collect();
        let tags: Vec<_> = messages
            .iter()
            .map(|it| (it.tag.clone(), it.ids.clone()))
            .collect();
        let ids = new.clone();
        let act = move |store: &mut wiki::Store| {
            store.mark_read(&seen, None)?;
            for (tag, ids) in &tags {
                store.told(ids, Some(tag))?;
            }
            store.told(&ids, None)
        };
        let telling = self.wiki.copy.write(act, cx);
        cx.spawn(async move |this, cx| {
            let is_told = matches!(telling.await, Some(Ok(())));
            let _ = this.update(cx, |shell: &mut Shell, cx| {
                // As with those of Jira: one that comes twice is worse.
                for message in messages.into_iter().filter(|_| is_told) {
                    shell.show_message(message, cx);
                }
                if let Some(list) = shell.screens.notifications() {
                    list.update(cx, |list, cx| list.news(&new, cx));
                }
                shell.page_notices_changed(cx);
            });
        })
        .detach();
    }

    /// Those of pages were read, or came or went. Shows that everywhere.
    pub(crate) fn page_notices_changed(&mut self, cx: &mut Context<Self>) {
        let reading = self
            .wiki
            .copy
            .read_soon(|store| Ok((store.unread()?, store.finished_tags()?)), cx);
        let counting = cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |shell: &mut Shell, cx| {
                // After a failure the last numbers stay. Without a copy there are none.
                let Ok(read) = read else { return };
                let (unread, finished) = read.unwrap_or_default();
                shell.notices.unread_pages = unread;
                for tag in &finished {
                    shell.notices.shown.remove(&**tag);
                    cx.dismiss_system_notification(tag).detach();
                }
                if !finished.is_empty() {
                    shell.forget_tags(finished, cx);
                }
                if let Some(list) = shell.screens.notifications() {
                    list.update(cx, |list, cx| list.refresh(cx));
                }
                cx.notify();
            });
        });
        self.notices.counting = Some(counting);
    }

    /// These messages about pages are gone.
    fn forget_tags(&self, tags: Vec<String>, cx: &mut Context<Self>) {
        let act = move |store: &mut wiki::Store| {
            tags.iter().try_for_each(|tag| store.forget_tag(tag))?;
            Ok(store.desktop_tags()?.is_empty())
        };
        let forgetting = self.wiki.copy.write(act, cx);
        cx.spawn(async move |this, cx| {
            let is_empty = matches!(forgetting.await, Some(Ok(true)));
            let _ = this.update(cx, |shell: &mut Shell, cx| {
                if is_empty {
                    shell.clear_desktop(cx);
                }
            });
        })
        .detach();
    }

    /// When nothing is on it any more, also not from before a restart.
    fn clear_desktop(&self, cx: &mut Context<Self>) {
        let of_jira = self.with_store(|store| store.desktop_tags().is_ok_and(|it| it.is_empty()));
        let of_pages = self
            .wiki
            .copy
            .read(|store| Ok(store.desktop_tags()?.is_empty()));
        if of_jira == Some(true) && of_pages.is_ok_and(|it| it != Some(false)) {
            desktop::clear(cx).detach();
        }
    }

    /// Title and text of the message about one notice.
    fn message(&self, notice: &Notice, wishes: &Wishes) -> (String, String) {
        if !wishes.details {
            return (without_details(notice).into(), String::new());
        }
        let item = self.item(notice.item);
        let mut body = item.map_or(String::new(), |item| {
            let summary = item.fields["summary"].as_str().unwrap_or_default();
            format!("{} {summary}", item.key)
        });
        if let (_, _, Some(text)) = parts(notice) {
            body += "\n";
            body += text;
        }
        (sentence(notice), body)
    }

    /// Someone clicked a message on the desktop, or its button.
    pub(crate) fn on_desktop_click(
        &mut self,
        tag: &SharedString,
        action: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Signed out since.
        if self.copy.store.borrow().is_none() {
            return;
        }
        let shown = self.notices.shown.remove(tag);
        // After a restart, nobody knows on which side it was.
        self.with_store(|store| drop(store.forget_tag(tag)));
        match self.has_confluence() {
            true => self.forget_tags(vec![tag.to_string()], cx),
            false => self.clear_desktop(cx),
        }
        if action == Some(desktop::READ) {
            if let Some(shown) = shown {
                self.mark_subjects(&shown.subjects, cx);
            }
            return;
        }
        cx.activate(true);
        window.activate_window();
        // It would open behind it.
        self.end_wallboard(window, cx);
        self.end_presenting(window, cx);
        match shown {
            Some(Shown {
                subjects,
                about: Some(spot),
            }) => self.open_notice(subjects[0], spot, window, cx),
            Some(_) => self.open_notifications(window, cx),
            None => {}
        }
    }

    pub(crate) fn open_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go(Screen::Notifications, window, cx);
        if let Some(list) = self.screens.notifications() {
            list.focus_handle(cx).focus(window, cx);
        }
    }

    /// Opens the work item or page of a notice, at the place it is about.
    pub(crate) fn open_notice(
        &mut self,
        subject: Subject,
        spot: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // From the desktop, the list can still be on another one.
        if let Some(list) = self.screens.notifications() {
            list.update(cx, |list, _| list.cursor = Some(subject));
        }
        let item = match subject {
            Subject::Item(item) => item,
            Subject::Page(page) => return self.open_page_notice(page, spot, window, cx),
        };
        let Some(key) = self.item(item).map(|item| item.key) else {
            return self.say("That work item isn't here any more".into(), cx);
        };
        if let Spot::Comment(comment) = &spot
            && self.wants_tab()
        {
            self.open_comment(item, comment, false, window, cx);
            return self.mark_notices(&[item], cx);
        }
        self.open_edited(item, &key, window, cx);
        if let Spot::Comment(comment) = spot {
            let panel = self.panel.clone();
            panel.update(cx, |panel, cx| panel.go_to_part(Part::Comment(comment), cx));
        }
        self.mark_notices(&[item], cx);
    }

    fn open_page_notice(
        &mut self,
        page: u64,
        spot: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.wiki.copy.read(|store| store.content(page)) {
            Ok(Some(Some(_))) => {}
            Ok(_) => return self.say("That page isn't here any more".into(), cx),
            Err(error) => return self.say(format!("Jirst can't open that page: {error}"), cx),
        }
        let me = || self.session().account.account_id.clone();
        let goal = match spot {
            Spot::Top => None,
            Spot::Comment(id) => id.parse().ok().map(Goal::Comment),
            Spot::Mention => Some(Goal::Mention(me())),
            Spot::Task => Some(Goal::Task(me())),
        };
        self.open_content(page, goal, How::Here, Where::Main, window, cx);
        self.mark_pages(&[page], cx);
    }

    fn mark_subjects(&mut self, all: &[Subject], cx: &mut Context<Self>) {
        let (mut items, mut pages) = (Vec::new(), Vec::new());
        for subject in all {
            match subject {
                Subject::Item(item) => items.push(*item),
                Subject::Page(page) => pages.push(*page),
            }
        }
        if !items.is_empty() {
            self.mark_notices(&items, cx);
        }
        if !pages.is_empty() {
            self.mark_pages(&pages, cx);
        }
    }

    pub(crate) fn mark_pages(&mut self, pages: &[u64], cx: &mut Context<Self>) {
        let pages = pages.to_vec();
        self.change_pages(move |store| store.mark_read(&pages, None), |_, _, _| {}, cx);
    }

    /// Changes the notices about pages, and shows that.
    fn change_pages<T: Send + 'static>(
        &self,
        act: impl FnOnce(&mut wiki::Store) -> Result<T, StoreError> + Send + 'static,
        // `None` when it didn't work, which was said.
        then: impl FnOnce(&mut Shell, Option<T>, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.wiki.copy.write(act, cx);
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let _ = this.update(cx, |shell: &mut Shell, cx| {
                let changed = shell.say_unsaved(changed, cx);
                shell.page_notices_changed(cx);
                then(shell, changed, cx);
            });
        })
        .detach();
    }

    pub(crate) fn mark_notices(&mut self, items: &[u64], cx: &mut Context<Self>) {
        let saved = self.with_store(|store| store.mark_read(items, None));
        self.say_unsaved(saved, cx);
        self.notices_changed(cx);
    }

    /// Those of one tab, without the ones that nobody has seen yet.
    fn mark_all_read(
        &mut self,
        is_direct: bool,
        only: Option<Side>,
        unseen: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut read = Vec::new();
        if only != Some(Side::Confluence) {
            let marked = self.with_store(|store| store.mark_all_read(is_direct, &unseen));
            self.notices_changed(cx);
            match self.say_unsaved(marked, cx) {
                Some(marked) => read = marked,
                None => return,
            }
        }
        if only == Some(Side::Jira) || !self.has_confluence() {
            return self.say_all_read("Marked all as read", read, Vec::new(), cx);
        }
        let marking = self
            .wiki
            .copy
            .write(move |store| store.mark_all_read(is_direct, &unseen), cx);
        cx.spawn(async move |this, cx| {
            let marked = marking.await;
            let _ = this.update(cx, |shell: &mut Shell, cx| {
                let has_failed = matches!(marked, Some(Err(_)));
                let pages = shell.say_unsaved(marked, cx).unwrap_or_default();
                shell.page_notices_changed(cx);
                match has_failed {
                    false => shell.say_all_read("Marked all as read", read, pages, cx),
                    true if read.is_empty() => {}
                    // Those can still go back.
                    true => {
                        shell.say_all_read("Only marked those of Jira as read", read, pages, cx)
                    }
                }
            });
        })
        .detach();
    }

    fn say_all_read(
        &mut self,
        said: &str,
        items: Vec<String>,
        pages: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            if !items.is_empty() {
                shell.with_store(|store| drop(store.mark_unread(&items)));
                shell.notices_changed(cx);
            }
            if !pages.is_empty() {
                let pages = pages.clone();
                shell.change_pages(move |store| store.mark_unread(&pages), |_, _, _| {}, cx);
            }
        };
        self.say_with_undo("undo-read", said.into(), undo, cx);
    }

    fn say_unsaved<T>(
        &mut self,
        saved: Option<Result<T, StoreError>>,
        cx: &mut Context<Self>,
    ) -> Option<T> {
        match saved? {
            Ok(it) => Some(it),
            Err(error) => {
                self.say(format!("Jirst couldn't save this: {error}"), cx);
                None
            }
        }
    }

    /// Something was read, or its work item changed. Shows that everywhere.
    pub(crate) fn notices_changed(&mut self, cx: &mut Context<Self>) {
        let read = self.with_store(|store| {
            let finished = store.finished_tags().unwrap_or_default();
            for tag in &finished {
                let _ = store.forget_tag(tag);
            }
            (store.unread().unwrap_or_default(), finished)
        });
        let Some((unread, finished)) = read else {
            return;
        };
        for tag in &finished {
            self.notices.shown.remove(&**tag);
            cx.dismiss_system_notification(tag).detach();
        }
        if !finished.is_empty() {
            self.clear_desktop(cx);
        }
        self.notices.unread = unread;
        if let Some(list) = self.screens.notifications() {
            list.update(cx, |list, cx| list.refresh(cx));
        }
        cx.notify();
    }

    pub(crate) fn is_muted(&self, item: u64) -> bool {
        let muted = self.with_store(|store| store.muted().unwrap_or_default());
        muted.is_some_and(|muted| muted.contains(&item))
    }

    pub(crate) fn mute(&mut self, item: u64, on: bool, cx: &mut Context<Self>) {
        if !self.set_muted(item, on, cx) {
            return;
        }
        let Some(key) = self.item(item).map(|item| item.key) else {
            return;
        };
        let said = match on {
            true => format!("Muted {key}. You still hear about mentions."),
            false => format!("Unmuted {key}"),
        };
        let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            shell.set_muted(item, !on, cx);
        };
        self.say_with_undo("undo-mute", said, undo, cx);
    }

    /// Whether that was saved. If not, it said so.
    fn set_muted(&mut self, item: u64, on: bool, cx: &mut Context<Self>) -> bool {
        let saved = self.with_store(|store| store.mute(item, on));
        self.panel.update(cx, |_, cx| cx.notify());
        cx.notify();
        self.say_unsaved(saved, cx).is_some()
    }

    /// The bell in the header. It is left of the other buttons, so those stay in their place when
    /// a number comes in.
    pub(crate) fn bell(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let (items, pages) = (self.notices.unread, self.notices.unread_pages);
        let (direct, watching) = (items.0 + pages.0, items.1 + pages.1);
        let label = match (direct, watching) {
            (0, 0) => "Notifications".to_string(),
            (0, count) => format!("Notifications, {count} unread in Watching"),
            (count, _) => format!("Notifications, {count} unread"),
        };
        let mark = match short(direct) {
            Some(count) => Some(
                h_flex()
                    .h_4()
                    .min_w_4()
                    .px_1()
                    .justify_center()
                    .rounded_full()
                    .bg(roles.accent)
                    .text_color(roles.on_accent)
                    .text_xs()
                    .child(count),
            ),
            None if watching > 0 => Some(div().size_1p5().rounded_full().bg(roles.accent_text)),
            None => None,
        };
        let is_open = self.screens.notifications().is_some();
        let bell = Button::new("notifications")
            .ghost()
            .small()
            .tooltip(label.clone())
            .accessibility_label(label)
            .child(
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::Bell).small())
                    .children(mark),
            )
            .on_click(cx.listener(|this, _, window, cx| this.open_notifications(window, cx)));
        chosen(bell, is_open, cx)
    }
}

fn without_details(notice: &Notice) -> &'static str {
    match notice.kind {
        NoticeKind::Assigned => "New assignment",
        NoticeKind::Mentioned { .. } | NoticeKind::Page(News::Mentioned { .. }) => "New mention",
        NoticeKind::Commented { .. } | NoticeKind::Page(News::Commented { .. }) => "New comment",
        NoticeKind::Page(News::Replied { .. }) => "New reply",
        NoticeKind::Agent { .. } => "News from an agent",
        NoticeKind::Page(News::Task) => "New action item",
        _ => "New notification",
    }
}

/// Title and text of the message about one page.
fn page_message(notice: &Notice, titles: &HashMap<u64, String>) -> (String, String) {
    let title = titles.get(&notice.item).map_or("", |it| it.as_str());
    let mut body = titled(title).to_string();
    if let (_, _, Some(text)) = parts(notice) {
        body += "\n";
        body += text;
    }
    (sentence(notice), body)
}

fn titled(title: &str) -> &str {
    match title.trim() {
        "" => "Untitled",
        _ => title,
    }
}

/// What a row says about its page.
struct PageLook {
    title: SharedString,
    space: Option<SharedString>,
    icon: IconName,
    kind: &'static str,
    emoji: Option<SharedString>,
}

/// The number on the bell.
fn short(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=9 => Some(count.to_string()),
        _ => Some("9+".into()),
    }
}

fn side_name(side: Option<Side>) -> &'static str {
    side.map_or("Jira and Confluence", Side::name)
}

/// Has the notices about one thing be read, or the newest one unread again. Those that nobody has
/// seen yet stay unread.
fn toggle_read(
    store: &mut impl NoticeStore,
    id: u64,
    is_unread: bool,
    is_direct: bool,
    newest: &str,
    unseen: &[String],
) -> Result<(), StoreError> {
    if !is_unread {
        return store.mark_unread(&[newest.into()]);
    }
    store.mark_read(&[id], Some(is_direct))?;
    store.mark_unread(unseen)
}

enum Row {
    Heading(&'static str),
    /// Its place in `Notifications::groups`.
    Group(usize),
}

/// The list behind the bell.
pub struct Notifications {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    pages: WikiCopy,
    has_confluence: bool,
    /// Shows those of one side.
    only: Option<Side>,
    /// About the pages in `groups`.
    looks: HashMap<u64, PageLook>,
    /// It has the facts of all work items.
    board_area: Entity<BoardArea>,
    panel: Entity<Panel>,
    /// Or the other ones.
    is_direct: bool,
    only_unread: bool,
    /// What was read stays until the list is read again, so nothing moves under the pointer.
    pub(crate) groups: Vec<Group>,
    rows: Vec<Row>,
    /// There are more in the local copy than in `groups`.
    has_more: bool,
    /// Why the local copy couldn't be read.
    failed: Option<SharedString>,
    /// Why there is nothing about pages yet.
    without_pages: Option<&'static str>,
    /// How many read ones "Only unread" leaves out. Only counted for an empty list.
    left_out: usize,
    unread: (usize, usize),
    unread_pages: (usize, usize),
    /// Dots of pages that someone pressed and that the copy doesn't have yet: read or not, and
    /// which press it was.
    pub(crate) pressed: HashMap<String, (bool, usize)>,
    presses: usize,
    /// These came in while someone was somewhere in the list.
    new: HashSet<String>,
    is_pointed_at: bool,
    /// What the keyboard is on.
    pub(crate) cursor: Option<Subject>,
    cursor_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: FocusHandle,
    width: Rc<Cell<Pixels>>,
    scroll: VirtualListScrollHandle,
    tabs_scroll: ScrollHandle,
}

impl Focusable for Notifications {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Notifications {
    pub fn new(shell: &Shell, window: &Window, cx: &mut Context<Shell>) -> Entity<Notifications> {
        let (this, copy) = (cx.weak_entity(), shell.copy.clone());
        let (board_area, panel) = (shell.board_area.clone(), shell.panel.clone());
        let width = window.viewport_size().width - shell.sidebar_width(cx);
        cx.new(|cx| {
            cx.observe(&board_area, |_, _, cx| cx.notify()).detach();
            // The row of the work item that is open there has a colour.
            cx.observe(&panel, |_, _, cx| cx.notify()).detach();
            let mut list = Notifications {
                shell: this,
                copy,
                pages: shell.wiki.copy.clone(),
                has_confluence: shell.has_confluence(),
                only: None,
                looks: HashMap::new(),
                board_area,
                panel,
                is_direct: true,
                only_unread: false,
                groups: Vec::new(),
                rows: Vec::new(),
                has_more: false,
                failed: None,
                without_pages: None,
                left_out: 0,
                unread: (0, 0),
                unread_pages: (0, 0),
                pressed: HashMap::new(),
                presses: 0,
                new: HashSet::new(),
                is_pointed_at: false,
                cursor: None,
                cursor_at: Rc::default(),
                focus: cx.focus_handle().tab_stop(true),
                // Close enough for the first frame.
                width: Rc::new(Cell::new(width)),
                scroll: VirtualListScrollHandle::new(),
                tabs_scroll: ScrollHandle::new(),
            };
            list.read(cx);
            list
        })
    }

    fn with_store<R>(&self, act: impl FnOnce(&Store) -> R) -> Option<R> {
        self.copy.store.borrow().as_ref().map(act)
    }

    fn page(&mut self, most: usize) -> Vec<Group> {
        let which = Which {
            direct: Some(self.is_direct),
            unread_only: self.only_unread,
        };
        let read = self.groups_of(which, most);
        self.failed = read.1.map(|error| error.to_string().into());
        read.0
    }

    /// Those of the sides that it shows, the last one first, and why one of them can't be read.
    fn groups_of(&self, which: Which, most: usize) -> (Vec<Group>, Option<StoreError>) {
        let mut both = [Ok(Vec::new()), Ok(Vec::new())];
        if self.shows(Side::Jira) {
            let items = self.with_store(|store| store.notice_groups(which, most));
            both[0] = items.unwrap_or_else(|| Ok(Vec::new()));
        }
        if self.shows(Side::Confluence) {
            let pages = self.pages.read(|store| store.notice_groups(which, most));
            both[1] = pages.map(Option::unwrap_or_default);
        }
        let (mut all, mut failed) = (Vec::new(), None);
        for one in both {
            match one {
                Ok(groups) => all.extend(groups),
                Err(error) => failed = Some(error),
            }
        }
        all.sort_by_key(|it| std::cmp::Reverse(it.notices[0].at));
        all.truncate(most);
        (all, failed)
    }

    fn shows(&self, side: Side) -> bool {
        self.only.is_none_or(|only| only == side)
    }

    /// Unread ones on the sides that it shows: direct, and others.
    fn count(&self) -> (usize, usize) {
        let of = |side, count| if self.shows(side) { count } else { (0, 0) };
        let items = of(Side::Jira, self.unread);
        let pages = of(Side::Confluence, self.unread_pages);
        (items.0 + pages.0, items.1 + pages.1)
    }

    fn read_counts(&mut self) {
        let items = self.with_store(|store| store.unread().unwrap_or_default());
        self.unread = items.unwrap_or_default();
        let copied = self.pages.read(|store| store.is_copied());
        self.without_pages = match copied {
            _ if !self.has_confluence => None,
            Ok(Some(false)) => {
                Some("Jirst is still copying Confluence. What others do there shows up after that.")
            }
            Ok(None) => {
                Some("Jirst has no copy of Confluence now, so nothing about pages is here.")
            }
            Ok(Some(true)) | Err(_) => None,
        };
        // After a failure the last number stays.
        if let Ok(pages) = self.pages.read(|store| store.unread()) {
            self.unread_pages = pages.unwrap_or_default();
        }
    }

    fn show_only(&mut self, only: Option<Side>, cx: &mut Context<Self>) {
        self.only = only;
        self.cursor = None;
        self.show_new(cx);
    }

    /// Reads what the rows say about their pages.
    fn look_up(&mut self) {
        let subjects = self.groups.iter().map(Group::subject);
        let pages: Vec<u64> = subjects
            .filter_map(|it| match it {
                Subject::Page(page) => Some(page),
                Subject::Item(_) => None,
            })
            .collect();
        let read = self.pages.read(|store| {
            let (mut looks, mut spaces) = (HashMap::new(), HashMap::new());
            for id in pages {
                let page = match store.content(id) {
                    Ok(Some(page)) => page,
                    Ok(None) | Err(StoreError::Damaged) => continue,
                    Err(error) => return Err(error),
                };
                if let Entry::Vacant(place) = spaces.entry(page.space) {
                    let space = store.space(page.space)?;
                    place.insert(space.map(|it| SharedString::from(it.name)));
                }
                let (icon, kind) = look_of(page.kind, page.live);
                let emoji = page.extras.and_then(|it| it.emoji);
                let look = PageLook {
                    title: titled(&page.title).to_string().into(),
                    space: spaces[&page.space].clone(),
                    icon,
                    kind,
                    emoji: emoji.as_deref().and_then(letters).map(Into::into),
                };
                looks.insert(id, look);
            }
            Ok(looks)
        });
        // After a failure the last ones stay.
        if let Ok(looks) = read {
            self.looks = looks.unwrap_or_default();
        }
    }

    /// Reads the list again, from the top.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.groups = self.page(PAGE);
        self.has_more = self.groups.len() == PAGE;
        self.new.clear();
        self.read_counts();
        self.arrange(cx);
    }

    fn read_more(&mut self, cx: &mut Context<Self>) {
        let most = self.groups.len() + PAGE;
        let mut more = self.page(most);
        self.has_more = more.len() == most;
        let last = self.groups.last().map(|it| it.notices[0].at);
        // Newer ones wait at the top.
        more.retain(|it| {
            last.is_none_or(|last| it.notices[0].at <= last)
                && !self.groups.iter().any(|old| old.subject() == it.subject())
        });
        self.has_more &= !more.is_empty();
        self.groups.extend(more);
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let today = Local::now().date_naive();
        let day =
            |at: DateTime<Utc>| match (today - at.with_timezone(&Local).date_naive()).num_days() {
                ..=0 => "Today",
                1 => "Yesterday",
                _ => "Older",
            };
        self.look_up();
        self.rows.clear();
        let mut before = None;
        for (at, group) in self.groups.iter().enumerate() {
            let day = day(group.notices[0].at);
            if before.replace(day) != Some(day) {
                self.rows.push(Row::Heading(day));
            }
            self.rows.push(Row::Group(at));
        }
        self.left_out = 0;
        if self.rows.is_empty() && self.only_unread {
            let which = Which {
                direct: Some(self.is_direct),
                unread_only: false,
            };
            let (all, _) = self.groups_of(which, usize::MAX >> 1);
            self.left_out = all.iter().map(|it| it.notices.len() - it.unread).sum();
        }
        cx.notify();
    }

    /// Shows what was read since, and takes away what is gone. Nothing else moves.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let notices = self.groups.iter().flat_map(|it| &it.notices);
        let shown = notices.map(|it| &it.id);
        let ids: Vec<String> = shown.chain(&self.new).cloned().collect();
        // After a failure nobody knows what is gone, so it all stays.
        let Some(found) = self.find(&ids) else { return };
        let mut read: HashMap<String, bool> =
            found.into_iter().map(|it| (it.id, it.read)).collect();
        for (id, (is_read, _)) in &self.pressed {
            read.entry(id.clone()).and_modify(|it| *it = *is_read);
        }
        for group in &mut self.groups {
            group.notices.retain_mut(|it| match read.get(&it.id) {
                Some(read) => {
                    it.read = *read;
                    true
                }
                None => false,
            });
            group.unread = group.notices.iter().filter(|it| !it.read).count();
        }
        self.groups.retain(|it| !it.notices.is_empty());
        self.new.retain(|id| read.get(id) == Some(&false));
        self.read_counts();
        self.arrange(cx);
    }

    /// Those of these that are still there, of both sides. `None` when one can't be read.
    fn find(&self, ids: &[String]) -> Option<Vec<Notice>> {
        let mut found = self.with_store(|store| store.notices(ids))?.ok()?;
        let pages = self.pages.read(|store| store.notices(ids)).ok()?;
        found.extend(pages.unwrap_or_default());
        Some(found)
    }

    fn is_at_top(&self) -> bool {
        self.scroll.offset().y >= px(-1.)
    }

    /// These came in. While someone is in the list they wait, or it would move.
    fn news(&mut self, ids: &[String], cx: &mut Context<Self>) {
        // An empty list isn't drawn, so its place says nothing.
        if self.groups.is_empty() || (self.is_at_top() && !self.is_pointed_at) {
            return self.read(cx);
        }
        let new = self.find(ids).unwrap_or_default().into_iter();
        let new = new.filter(|it| {
            let side = match it.subject() {
                Subject::Item(_) => Side::Jira,
                Subject::Page(_) => Side::Confluence,
            };
            self.shows(side) && it.direct == self.is_direct && !(self.only_unread && it.read)
        });
        let new: Vec<String> = new.map(|it| it.id).collect();
        self.new.extend(new);
        cx.notify();
    }

    fn show_new(&mut self, cx: &mut Context<Self>) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.read(cx);
    }

    fn show_tab(&mut self, is_direct: bool, cx: &mut Context<Self>) {
        self.is_direct = is_direct;
        self.cursor = None;
        self.show_new(cx);
    }

    fn at_cursor(&self) -> Option<usize> {
        let cursor = self.cursor?;
        self.groups.iter().position(|it| it.subject() == cursor)
    }

    /// The work item that the keyboard is on. `None` on a page.
    pub fn current(&self) -> Option<u64> {
        match self.groups[self.at_cursor()?].subject() {
            Subject::Item(item) => Some(item),
            Subject::Page(_) => None,
        }
    }

    /// Opens the menu of the page that the keyboard is on, if it is on one.
    pub fn open_menu_of_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.at_cursor().map(|at| self.groups[at].subject());
        if let (Some(Subject::Page(page)), Some(row)) = (current, self.spot()) {
            let at = row.origin + point(px(40.), px(32.));
            self.in_shell(window, cx, move |shell, window, cx| {
                shell.content_menu(page, at, window, cx);
            });
        }
    }

    /// Where the row of the keyboard is.
    pub fn spot(&self) -> Option<Bounds<Pixels>> {
        self.cursor_at.get().filter(|_| self.at_cursor().is_some())
    }

    pub fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.groups.len().checked_sub(1) else {
            return;
        };
        let to = match (self.at_cursor(), step) {
            (None, Step::Next | Step::Previous) => 0,
            (Some(at), Step::Next) => (at + 1).min(last),
            (Some(at), Step::Previous) => at.saturating_sub(1),
            _ => return,
        };
        self.cursor = Some(self.groups[to].subject());
        self.focus.focus(window, cx);
        let row = self
            .rows
            .iter()
            .position(|it| matches!(it, Row::Group(at) if *at == to));
        // The heading of the first one comes along.
        let row = row.map(|row| if row == 1 { 0 } else { row });
        self.scroll
            .scroll_to_item(row.unwrap_or(0), ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Opens the work item that the keyboard is on.
    pub fn open_current(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.at_cursor() {
            self.open(at, window, cx);
        }
    }

    fn open(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let group = &self.groups[at];
        let (subject, spot) = (group.subject(), spot_in(&group.notices));
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.open_notice(subject, spot, window, cx);
        });
    }

    /// It draws this list, which is busy now.
    fn in_shell(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    /// Marks the one that the keyboard is on as read, or as unread again.
    pub fn toggle_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.at_cursor() {
            self.toggle(at, window, cx);
        }
    }

    fn toggle(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (group, is_direct) = (&self.groups[at], self.is_direct);
        let (subject, is_unread) = (group.subject(), group.unread > 0);
        // The older ones stay read.
        let newest = group.notices[0].id.clone();
        let unseen: Vec<String> = self.new.iter().cloned().collect();
        // The copy of Confluence can be busy, so the row doesn't wait for it. `refresh` shows what
        // came of it, also after a failure.
        let group = &mut self.groups[at];
        match is_unread {
            true => group.notices.iter_mut().for_each(|it| it.read = true),
            false => group.notices[0].read = false,
        }
        group.unread = usize::from(!is_unread);
        self.presses += 1;
        let press = self.presses;
        if let Subject::Page(_) = subject {
            let changed = match is_unread {
                true => &group.notices[..],
                false => &group.notices[..1],
            };
            let changed = changed.iter().map(|it| (it.id.clone(), (is_unread, press)));
            self.pressed.extend(changed);
        }
        cx.notify();
        self.in_shell(window, cx, move |shell, _, cx| match subject {
            Subject::Item(item) => {
                let act = |store: &mut Store| {
                    toggle_read(store, item, is_unread, is_direct, &newest, &unseen)
                };
                let saved = shell.with_store(act);
                shell.say_unsaved(saved, cx);
                shell.notices_changed(cx);
            }
            Subject::Page(page) => {
                let act = move |store: &mut wiki::Store| {
                    toggle_read(store, page, is_unread, is_direct, &newest, &unseen)
                };
                let done = move |shell: &mut Shell, _, cx: &mut Context<Shell>| {
                    if let Some(list) = shell.screens.notifications() {
                        list.update(cx, |list, cx| {
                            // From here on the copy says it, also when it couldn't be saved.
                            list.pressed.retain(|_, it| it.1 != press);
                            list.refresh(cx);
                        });
                    }
                };
                shell.change_pages(act, done, cx);
            }
        });
    }

    /// Next to the panel in a small window.
    fn is_narrow(&self) -> bool {
        self.row_width() < NARROW
    }

    fn row_width(&self) -> Pixels {
        self.width.get().min(WIDEST)
    }

    /// How many lines the text of a comment gets.
    fn lines(&self, notice: &Notice) -> usize {
        match parts(notice).2 {
            None | Some("") => 0,
            // ponytail: a guess at the width of a letter. One that is wrong gives an empty line or
            // cuts the text off earlier. Measuring it would need the text system here.
            Some(text) => {
                let width = px(text.chars().count() as f32 * 6.8);
                1 + usize::from(width > self.row_width() - BESIDE)
            }
        }
    }

    fn height(&self, row: &Row) -> Pixels {
        match row {
            Row::Heading(_) => HEADING,
            Row::Group(at) => ROW + LINE * self.lines(&self.groups[*at].notices[0]) as f32,
        }
    }

    fn row(&self, row: &Row, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let line = h_flex().w_full().max_w(WIDEST).h(self.height(row)).px_4();
        let at = match row {
            Row::Heading(day) => {
                let heading = section(*day, cx).id(*day).role(Role::Heading);
                let heading = heading.aria_label(*day).test_support();
                return line.items_end().pb_1().child(heading).into_any_element();
            }
            Row::Group(at) => *at,
        };
        let group = &self.groups[at];
        let (subject, notice) = (group.subject(), &group.notices[0]);
        let is_unread = group.unread > 0;
        let row_id = match subject {
            Subject::Item(item) => ("notice", item),
            Subject::Page(page) => ("page-notice", page),
        };
        let (who, what, text) = parts(notice);
        let area = self.board_area.read(cx);
        let look = match subject {
            Subject::Item(_) => None,
            Subject::Page(page) => self.looks.get(&page),
        };
        let facts = match subject {
            Subject::Item(item) => area.index().and_then(|index| index.item(item)),
            Subject::Page(_) => None,
        };
        let kind = facts
            .zip(area.names())
            .map(|(facts, names)| work_type(facts, names));
        let key = facts.map(|it| SharedString::from(it.key.clone()));
        let title = facts.map(summary).or(look.map(|it| it.title.clone()));
        let named = match look {
            Some(it) => Some(it.title.clone()),
            None => key.clone(),
        };
        let when = when(notice.at, Utc::now());
        let exact = SharedString::from(time_text(notice.at));
        let more = match group.notices.len() - 1 {
            0 => None,
            count => Some(SharedString::from(format!("{count} earlier"))),
        };
        let label = [
            is_unread.then(|| "Unread".to_string()),
            Some(sentence(notice)),
            Some(match look {
                Some(it) => match &it.space {
                    Some(space) => format!("{} {}, {space}", it.kind, it.title),
                    None => format!("{} {}", it.kind, it.title),
                },
                None => format!(
                    "{} {}",
                    key.clone().unwrap_or_default(),
                    title.clone().unwrap_or_default()
                ),
            }),
            text.map(String::from),
            Some(when.clone()),
            more.as_ref().map(|it| it.to_string()),
        ];
        let label: Vec<String> = label.into_iter().flatten().collect();
        let mark = match is_unread {
            true => "Mark as read",
            false => "Mark as unread",
        };
        let dot = div().size_2().rounded_full().map(|dot| match is_unread {
            true => dot.bg(roles.accent_text),
            false => dot.border_1().border_color(roles.text_muted),
        });
        let dot = Button::new(match subject {
            Subject::Item(item) => ("mark", item),
            Subject::Page(page) => ("mark-page", page),
        })
        .ghost()
        .small()
        .w_6()
        .tab_stop(false)
        .tooltip(mark)
        .accessibility_label(format!("{mark}: {}", named.unwrap_or_default()))
        .child(dot)
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            // The keys go on from there.
            this.cursor = Some(subject);
            this.focus.focus(window, cx);
            this.toggle(at, window, cx);
        }));
        let dot = div().flex_shrink_0().child(dot);
        let dot = match is_unread {
            true => dot,
            // It comes with the pointer. The keyboard has a key for it.
            false => unseen(dot).group_hover("notice", seen),
        };
        let is_current = self.cursor == Some(subject);
        let has_ring = has_keyboard && is_current;
        let is_open = match self.panel.read(cx).item() {
            Some(open) => Subject::Item(open) == subject,
            None => is_current,
        };
        let lines = self.lines(notice);
        // What is left is for the words. The headings still say which day it was.
        let is_narrow = self.is_narrow();
        let picture = notice.by.as_ref();
        let picture = person(picture.map(|by| by.name.clone().into()), cx)
            .of(picture.map(|by| by.id.clone()));
        let muted = |text: SharedString| {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(roles.text_muted)
                .child(text)
        };
        let head = h_flex()
            .h(LINE)
            .gap_2()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .children(who.map(|who| {
                        div()
                            .flex_shrink_0()
                            .max_w(if is_narrow { px(100.) } else { px(200.) })
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name("who", who))
                    }))
                    .child(div().min_w_0().child(name("what", what))),
            )
            .when(!is_narrow, |head| {
                head.child(
                    muted(when.into())
                        .id("when")
                        .tooltip(move |window, cx| Tooltip::new(exact.clone()).build(window, cx)),
                )
            });
        let about = h_flex()
            .h(LINE)
            .gap_1p5()
            .children(kind.map(|kind| kind.icon(cx).flex_shrink_0()))
            .children(look.map(|it| {
                let icon = match &it.emoji {
                    Some(emoji) => div().text_xs().child(emoji.clone()).into_any_element(),
                    None => Icon::new(it.icon)
                        .xsmall()
                        .text_color(roles.text_muted)
                        .into_any_element(),
                };
                // As wide for both, so the titles line up.
                h_flex().w_4().flex_shrink_0().justify_center().child(icon)
            }))
            .children(key.map(muted))
            .child(
                div()
                    .flex_auto()
                    .min_w_0()
                    .children(title.map(|title| name("summary", title))),
            )
            .children(
                look.and_then(|it| it.space.clone())
                    .filter(|_| !is_narrow)
                    .map(|space| {
                        let mut space_name = div().min_w(px(48.)).max_w(px(160.));
                        // It gives its room to the title.
                        space_name.style().flex_shrink = Some(1000.);
                        space_name
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(name("space", space))
                    }),
            )
            .children(more.filter(|_| !is_narrow).map(muted));
        let text = text.filter(|_| lines > 0).map(|text| {
            clamped("text", text.to_string(), lines)
                .line_height(LINE)
                .h(LINE * lines as f32)
                .text_color(roles.text_muted)
        });
        let place = self.cursor_at.clone();
        line.id(row_id)
            .role(Role::ListBoxOption)
            .aria_label(label.join(", "))
            .aria_selected(is_open)
            .when(has_ring, |line| line.aria_active_descendant())
            .test_support()
            .group("notice")
            .when(is_current, |line| {
                line.on_prepaint(move |bounds, _, _| place.set(Some(bounds)))
            })
            .on_open(cx.listener(move |this, _, window, cx| {
                this.cursor = Some(subject);
                this.focus.focus(window, cx);
                this.open(at, window, cx);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.cursor = Some(subject);
                    cx.notify();
                    let at = event.position;
                    this.in_shell(window, cx, move |shell, window, cx| match subject {
                        Subject::Item(item) => shell.open_card_menu(item, window, cx),
                        Subject::Page(page) => shell.content_menu(page, at, window, cx),
                    });
                }),
            )
            .child(
                h_flex()
                    .size_full()
                    .items_start()
                    .py(px(10.))
                    .pl_1()
                    .pr_3()
                    .gap_2()
                    .rounded(cx.theme().radius)
                    .text_sm()
                    .map(|row| match is_open {
                        true => row.bg(roles.selected),
                        false => row.hover(|row| row.bg(roles.hover)),
                    })
                    .when(has_ring, |row| {
                        row.shadow(vec![ring(roles.accent_text, 2.)])
                    })
                    .child(dot)
                    .child(div().flex_shrink_0().child(picture))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(head)
                            .child(about)
                            .children(text),
                    ),
            )
            .into_any_element()
    }

    /// For when there is nothing in the list.
    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(reason) = &self.failed {
            let again = Button::new("try-again")
                .label("Try again")
                .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
            let header = EmptyHeader::new()
                .title(EmptyTitle::new().child("Jirst can't read your notifications"))
                .description(EmptyDescription::new().child(reason.clone()));
            return Empty::new()
                .header(header)
                .content(EmptyContent::new().child(again))
                .into_any_element();
        }
        let why = self.without_pages.filter(|_| self.shows(Side::Confluence));
        // Those that "Only unread" leaves out come first, because they can be shown.
        if let Some(text) = why.filter(|_| self.left_out == 0) {
            let line = div().id("nothing").role(Role::Status).aria_label(text);
            let about = EmptyDescription::new().child(line.child(text).test_support());
            let title = EmptyTitle::new().child("Nothing here yet");
            return Empty::new()
                .header(EmptyHeader::new().title(title).description(about))
                .into_any_element();
        }
        let read = self.left_out;
        let text: SharedString = match (read, self.is_direct) {
            (0, is_direct) => match (is_direct, self.has_confluence, self.only) {
                (true, true, Some(Side::Confluence)) => {
                    "Mentions, replies, action items and comments on your pages show up here."
                }
                (true, ..) => "Mentions, comments and work assigned to you show up here.",
                (false, true, Some(Side::Confluence)) => {
                    "Changes to pages you watch, own or wrote show up here, and new pages in spaces \
                     you watch."
                }
                (false, true, None) => {
                    "Other changes to the work and pages you watch or that are yours show up here."
                }
                (false, ..) => {
                    "Other changes to work you watch, reported or are assigned to show up here."
                }
            }
            .into(),
            (1, _) => "There is 1 notification that you read.".into(),
            (count, _) => format!("There are {count} notifications that you read.").into(),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child("You're all caught up"))
            .description(
                EmptyDescription::new().child(
                    div()
                        .id("nothing")
                        .role(Role::Status)
                        .aria_label(text.clone())
                        .child(text)
                        .test_support(),
                ),
            );
        let show = (read > 0).then(|| {
            Button::new("show-read")
                .label("Show them")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.only_unread = false;
                    this.read(cx);
                    this.focus.focus(window, cx);
                }))
        });
        let empty = Empty::new().header(header);
        let empty = empty.when_some(show, |empty, show| {
            empty.content(EmptyContent::new().child(show))
        });
        empty.into_any_element()
    }

    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let list = cx.weak_entity();
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = list.update(cx, |list, cx| list.show_tab(at == 0, cx));
        };
        let count = self.count();
        let shown = |unread| Some(unread).filter(|it| *it > 0);
        let names = [("Direct", shown(count.0)), ("Watching", shown(count.1))];
        let is_direct = self.is_direct;
        let unread = if is_direct { count.0 } else { count.1 };
        let tabs = counted_tabs(
            "Notifications",
            names.into_iter(),
            Some(usize::from(!self.is_direct)),
            open,
            &self.tabs_scroll,
            cx.roles().page,
            cx,
        );
        let only_unread = Switch::new("only-unread")
            .label("Only unread")
            .checked(self.only_unread)
            .on_change(cx.listener(|this, is_on: &bool, _, cx| {
                this.only_unread = *is_on;
                this.show_new(cx);
            }));
        let only = self.only;
        let sides = self.has_confluence.then(|| {
            let list = cx.weak_entity();
            Button::new("notices-of")
                .ghost()
                .small()
                // Its text lines up with the tabs when it is below them.
                .ml(px(-8.))
                .accessibility_label(format!("Show: {}", side_name(only)))
                .child(side_name(only))
                .child(Icon::new(IconName::ChevronDown).xsmall())
                .dropdown_menu(move |menu, _, _| {
                    let all = [None, Some(Side::Jira), Some(Side::Confluence)];
                    all.into_iter().fold(menu, |menu, side| {
                        let list = list.clone();
                        let item = PopupMenuItem::new(side_name(side)).checked(side == only);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = list.update(cx, |list, cx| list.show_only(side, cx));
                        }))
                    })
                })
        });
        let all = Button::new("mark-all")
            .ghost()
            .small()
            .label("Mark all as read")
            .disabled(unread <= self.new.len())
            .on_click(cx.listener(move |this, _, window, cx| {
                let unseen: Vec<String> = this.new.iter().cloned().collect();
                this.in_shell(window, cx, move |shell, _, cx| {
                    shell.mark_all_read(is_direct, only, unseen, cx);
                });
            }));
        let settings = Button::new("notification-settings")
            .ghost()
            .small()
            .icon(IconName::Settings)
            .tooltip("Notification settings")
            .accessibility_label("Notification settings")
            .on_click(cx.listener(|this, _, window, cx| {
                this.in_shell(window, cx, Shell::open_notification_settings);
            }));
        let is_narrow = self.row_width() < if self.has_confluence { TOOLS } else { NARROW };
        let mut settings = Some(settings);
        h_flex()
            .flex_shrink_0()
            .w_full()
            .max_w(WIDEST)
            .flex_wrap()
            .justify_between()
            .items_start()
            .child(match is_narrow {
                // All of it doesn't fit beside each other.
                true => h_flex()
                    .w_full()
                    .pr_4()
                    .justify_between()
                    .child(tabs)
                    .children(settings.take())
                    .into_any_element(),
                false => tabs,
            })
            .child(
                h_flex()
                    // As much as the tabs keep free above them.
                    .mt_0p5()
                    .min_h_8()
                    .max_w_full()
                    .flex_wrap()
                    .px_4()
                    .gap_2()
                    .text_sm()
                    .children(sides)
                    .child(only_unread)
                    .child(all)
                    .children(settings),
            )
    }
}

impl Render for Notifications {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let content = match self.rows.is_empty() {
            true => self.nothing(cx),
            false => {
                let sizes = self.rows.iter().map(|row| size(px(0.), self.height(row)));
                let rows = v_virtual_list(
                    cx.entity(),
                    "notices",
                    Rc::new(sizes.collect()),
                    |this, range: Range<usize>, window, cx| {
                        if this.has_more && range.end == this.rows.len() {
                            cx.defer_in(window, |this, _, cx| this.read_more(cx));
                        }
                        let has_keyboard =
                            this.focus.is_focused(window) && window.last_input_was_keyboard();
                        this.rows[range]
                            .iter()
                            .map(|row| this.row(row, has_keyboard, cx))
                            .collect::<Vec<_>>()
                    },
                );
                let new = (!self.new.is_empty()).then(|| {
                    let new = Button::new("show-new")
                        .ghost()
                        .small()
                        .icon(IconName::ArrowUp)
                        .label(format!("{} new", self.new.len()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_new(cx);
                            // The button is gone now.
                            this.cursor = this.groups.first().map(Group::subject);
                            this.focus.focus(window, cx);
                        }));
                    h_flex()
                        .absolute()
                        .top_2()
                        .w_full()
                        .max_w(WIDEST)
                        .justify_center()
                        .child(
                            div()
                                .rounded(cx.theme().radius)
                                .bg(roles.menu)
                                .shadow(lifted_shadow(cx))
                                .child(new),
                        )
                });
                let list = div()
                    .id("notices-list")
                    .role(Role::ListBox)
                    .aria_label("Notifications")
                    .key_context(CARDS)
                    .track_focus(&self.focus)
                    .test_support()
                    .size_full()
                    .child(rows.size_full().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll);
                div()
                    .id("notices-area")
                    .relative()
                    .size_full()
                    .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                        this.is_pointed_at = *is_over;
                        if !is_over && !this.new.is_empty() && this.is_at_top() {
                            this.read(cx);
                        }
                    }))
                    .child(list)
                    // Not in the list, where Enter opens a work item.
                    .children(new)
                    .into_any_element()
            }
        };
        // Someone who gets here with Tab starts at the first one.
        if self.cursor.is_none()
            && self.focus.is_focused(window)
            && window.last_input_was_keyboard()
        {
            self.cursor = self.groups.first().map(Group::subject);
        }
        let link = |id, label: &'static str, path: &'static str| {
            Button::new(id)
                .link()
                .xsmall()
                .icon(IconName::ExternalLink)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(shell) = this.shell.upgrade() {
                        let site = &shell.read(cx).session().credentials.site;
                        cx.open_url(&format!("{site}/{path}"));
                    }
                }))
        };
        let in_jira = link("jiras-own", "Open Jira", "jira");
        let foot = h_flex()
            .flex_shrink_0()
            .max_w(WIDEST)
            .px_4()
            .py_2()
            .flex_wrap()
            .gap_2()
            .text_xs()
            .text_color(roles.text_muted)
            .child(div().max_w_full().child(match self.has_confluence {
                true => "What you read here stays unread in Jira and Confluence.",
                false => "What you read here stays unread in Jira, behind the bell there.",
            }))
            .when(self.shows(Side::Jira), |foot| foot.child(in_jira))
            .when(
                self.has_confluence && self.shows(Side::Confluence),
                |foot| foot.child(link("confluences-own", "Open Confluence", "wiki")),
            );
        // The rows that are there are of the other side then.
        let partial = self.failed.as_ref().filter(|_| !self.rows.is_empty());
        let partial = partial.map(|why| {
            let text = SharedString::from(format!("Some notifications are missing: {why}"));
            let line = div()
                .id("notices-missing")
                .role(Role::Status)
                .aria_label(text.clone())
                .test_support()
                .child(text);
            let again = Button::new("try-again")
                .link()
                .xsmall()
                .label("Try again")
                .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
            h_flex()
                .flex_shrink_0()
                .flex_wrap()
                .gap_2()
                .px_4()
                .pt_2()
                .text_xs()
                .text_color(roles.text_muted)
                .child(line)
                .child(again)
        });
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(self.tools(cx))
            .child(div().flex_1().min_h_0().child(content))
            // Below the list, so the rows stay where they are.
            .children(partial)
            .child(foot)
    }
}
