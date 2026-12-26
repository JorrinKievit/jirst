//! What others did to your work: the bell, the list behind it, and the messages on the desktop.

pub mod settings;
#[cfg(test)]
mod tests;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    env,
    hash::{BuildHasher, Hasher, RandomState},
    ops::Range,
    rc::Rc,
    time::Instant,
};

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    MouseButton, Pixels, Render, Role, ScrollHandle, ScrollStrategy, SharedString,
    SystemNotification, SystemNotificationAction, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement,
        switch::Switch,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    notices::{Group, Notice, NoticeKind, Which, Wishes},
    search::Part,
    store::{Store, StoreError},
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
};

/// How many work items the list reads at once.
const PAGE: usize = 50;
/// From this many at the same time, they are one message on the desktop.
const MANY: usize = 5;
const WIDEST: Pixels = px(720.);
const NARROW: Pixels = px(400.);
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
        _ => (someone, notice.words.clone().into(), None),
    }
}

fn sentence(notice: &Notice) -> String {
    match parts(notice) {
        (Some(who), what, _) => format!("{who} {what}"),
        (None, what, _) => what.into(),
    }
}

fn comment_of(notice: &Notice) -> Option<&String> {
    match &notice.kind {
        NoticeKind::Mentioned { comment } => comment.as_ref(),
        NoticeKind::Commented { comment } => Some(comment),
        _ => None,
    }
}

/// The comment to go to: one that nobody read comes first.
fn comment_in(notices: &[Notice]) -> Option<String> {
    let unread = notices.iter().filter(|it| !it.read).find_map(comment_of);
    unread.or_else(|| comment_of(notices.first()?)).cloned()
}

/// What the main window knows of notifications.
#[derive(Default)]
pub struct Notices {
    /// Direct ones, and others.
    unread: (usize, usize),
    /// The messages of this run, by their tag. A click on one comes only while Jirst runs.
    shown: HashMap<SharedString, Shown>,
    /// The person can see this window now.
    is_active: bool,
}

impl Notices {
    pub fn new(window: &Window) -> Notices {
        Notices {
            is_active: window.is_window_active(),
            ..Notices::default()
        }
    }
}

struct Shown {
    items: Vec<u64>,
    /// The comment, for a message about one thing. The others open the list.
    about: Option<Option<String>>,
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
        self.notices.is_active
            && self.wallboard.is_none()
            && self.panel.read(cx).item() == Some(item)
    }

    /// Someone came back to the window, or left it.
    pub(crate) fn window_active(&mut self, is_active: bool, cx: &mut Context<Self>) {
        self.notices.is_active = is_active;
        let item = self.panel.read(cx).item();
        if let Some(item) = item.filter(|item| self.is_looking_at(*item, cx)) {
            self.mark_notices(&[item], cx);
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
        // A wallboard is for everyone in the room.
        let is_quiet = is_paused || self.wallboard.is_some();
        all.retain(|it| {
            let item = self.item(it.item);
            let space = item
                .as_ref()
                .and_then(|it| it.fields["project"]["id"].as_str());
            !is_quiet && !seen.contains(&it.item) && wishes.on_desktop(it, space)
        });
        let messages: Vec<(Vec<Notice>, bool)> = match all.len() {
            0 => Vec::new(),
            count if count >= MANY || (is_first && count > 1) => vec![(all, true)],
            // The newest comes last, so it is on top.
            _ => all.into_iter().rev().map(|it| (vec![it], false)).collect(),
        };
        for (about, is_many) in messages {
            let (title, body) = match is_many {
                true => (format!("{} new notifications", about.len()), String::new()),
                false => self.message(&about[0], &wishes),
            };
            let tag = random_tag();
            let ids: Vec<String> = about.iter().map(|it| it.id.clone()).collect();
            // First, because one that comes twice is worse than one that is missing.
            let told = self.with_store(|store| store.told(&ids, Some(&tag)).is_ok());
            if told != Some(true) {
                continue;
            }
            let shown = Shown {
                items: about.iter().map(|it| it.item).collect(),
                about: (!is_many).then(|| comment_of(&about[0]).cloned()),
            };
            self.notices.shown.insert(tag.clone().into(), shown);
            cx.show_system_notification(SystemNotification {
                tag: tag.into(),
                title: title.into(),
                body: body.into(),
                actions: vec![SystemNotificationAction {
                    id: desktop::READ.into(),
                    label: "Mark as read".into(),
                }],
            });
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

    /// Title and text of the message about one notice.
    fn message(&self, notice: &Notice, wishes: &Wishes) -> (String, String) {
        if !wishes.details {
            let kind = match notice.kind {
                NoticeKind::Assigned => "New assignment",
                NoticeKind::Mentioned { .. } => "New mention",
                NoticeKind::Commented { .. } => "New comment",
                _ => "New notification",
            };
            return (kind.into(), String::new());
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
        let is_last = self.with_store(|store| {
            let _ = store.forget_tag(tag);
            store.desktop_tags().is_ok_and(|tags| tags.is_empty())
        });
        if is_last == Some(true) {
            desktop::clear(cx).detach();
        }
        if action == Some(desktop::READ) {
            if let Some(shown) = shown {
                self.mark_notices(&shown.items, cx);
            }
            return;
        }
        cx.activate(true);
        window.activate_window();
        // It would open behind it.
        self.end_wallboard(window, cx);
        match shown {
            Some(Shown {
                items,
                about: Some(comment),
            }) => self.open_notice(items[0], comment, window, cx),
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

    /// Opens the work item of a notice, at the comment it is about.
    pub(crate) fn open_notice(
        &mut self,
        item: u64,
        comment: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.item(item).map(|item| item.key) else {
            return self.say("That work item isn't here any more".into(), cx);
        };
        self.open_edited(item, &key, window, cx);
        // From the desktop, the list can still be on another one.
        if let Some(list) = self.screens.notifications() {
            list.update(cx, |list, _| list.cursor = Some(item));
        }
        if let Some(comment) = comment {
            let panel = self.panel.clone();
            panel.update(cx, |panel, cx| panel.go_to_part(Part::Comment(comment), cx));
        }
        self.mark_notices(&[item], cx);
    }

    pub(crate) fn mark_notices(&mut self, items: &[u64], cx: &mut Context<Self>) {
        let saved = self.with_store(|store| store.mark_read(items, None));
        self.say_unsaved(saved, cx);
        self.notices_changed(cx);
    }

    /// Those of one tab, without the ones that nobody has seen yet.
    fn mark_all_read(&mut self, is_direct: bool, unseen: &[String], cx: &mut Context<Self>) {
        let read = self.with_store(|store| store.mark_all_read(is_direct, unseen));
        self.notices_changed(cx);
        let Some(read) = self.say_unsaved(read, cx) else {
            return;
        };
        let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            shell.with_store(|store| drop(store.mark_unread(&read)));
            shell.notices_changed(cx);
        };
        self.say_with_undo("undo-read", "Marked all as read".into(), undo, cx);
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
            let is_empty = store.desktop_tags().is_ok_and(|tags| tags.is_empty());
            (store.unread().unwrap_or_default(), finished, is_empty)
        });
        let Some((unread, finished, is_empty)) = read else {
            return;
        };
        for tag in &finished {
            self.notices.shown.remove(&**tag);
            cx.dismiss_system_notification(tag).detach();
        }
        if is_empty && !finished.is_empty() {
            desktop::clear(cx).detach();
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
        let (direct, watching) = self.notices.unread;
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

/// The number on the bell.
fn short(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=9 => Some(count.to_string()),
        _ => Some("9+".into()),
    }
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
    /// It has the facts of all work items.
    board_area: Entity<BoardArea>,
    panel: Entity<Panel>,
    /// Or the other ones.
    is_direct: bool,
    only_unread: bool,
    /// What was read stays until the list is read again, so nothing moves under the pointer.
    groups: Vec<Group>,
    rows: Vec<Row>,
    /// There are more in the local copy than in `groups`.
    has_more: bool,
    /// Why the local copy couldn't be read.
    failed: Option<SharedString>,
    /// How many read ones "Only unread" leaves out. Only counted for an empty list.
    left_out: usize,
    unread: (usize, usize),
    /// These came in while someone was somewhere in the list.
    new: HashSet<String>,
    is_pointed_at: bool,
    /// The work item that the keyboard is on.
    cursor: Option<u64>,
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
                board_area,
                panel,
                is_direct: true,
                only_unread: false,
                groups: Vec::new(),
                rows: Vec::new(),
                has_more: false,
                failed: None,
                left_out: 0,
                unread: (0, 0),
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
        let page = self.with_store(|store| store.notice_groups(which, most));
        let page = page.unwrap_or_else(|| Ok(Vec::new()));
        self.failed = page.as_ref().err().map(|error| error.to_string().into());
        page.unwrap_or_default()
    }

    /// Reads the list again, from the top.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.groups = self.page(PAGE);
        self.has_more = self.groups.len() == PAGE;
        self.new.clear();
        self.unread = self
            .with_store(|store| store.unread().unwrap_or_default())
            .unwrap_or_default();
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
                && !self.groups.iter().any(|old| old.item == it.item)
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
            let all = self.with_store(|store| store.notice_groups(which, usize::MAX >> 1));
            let all = all.and_then(Result::ok).unwrap_or_default();
            self.left_out = all.iter().map(|it| it.notices.len() - it.unread).sum();
        }
        cx.notify();
    }

    /// Shows what was read since, and takes away what is gone. Nothing else moves.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let notices = self.groups.iter().flat_map(|it| &it.notices);
        let shown = notices.map(|it| &it.id);
        let ids: Vec<String> = shown.chain(&self.new).cloned().collect();
        let found = self.with_store(|store| {
            let found = store.notices(&ids).unwrap_or_default();
            (found, store.unread().unwrap_or_default())
        });
        let Some((found, unread)) = found else { return };
        let read: HashMap<String, bool> = found.into_iter().map(|it| (it.id, it.read)).collect();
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
        self.unread = unread;
        self.arrange(cx);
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
        let new = self.with_store(|store| store.notices(ids).unwrap_or_default());
        let new = new.unwrap_or_default().into_iter();
        let new = new.filter(|it| it.direct == self.is_direct && !(self.only_unread && it.read));
        self.new.extend(new.map(|it| it.id));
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
        self.groups.iter().position(|it| it.item == cursor)
    }

    /// The work item that the keyboard is on.
    pub fn current(&self) -> Option<u64> {
        self.at_cursor().map(|at| self.groups[at].item)
    }

    /// Where the row of the keyboard is.
    pub fn spot(&self) -> Option<Bounds<Pixels>> {
        self.cursor_at.get().filter(|_| self.current().is_some())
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
        self.cursor = Some(self.groups[to].item);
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
        let (item, comment) = (group.item, comment_in(&group.notices));
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.open_notice(item, comment, window, cx);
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
    pub fn toggle_read(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.at_cursor() {
            self.toggle(at, window, cx);
        }
    }

    fn toggle(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (group, is_direct) = (&self.groups[at], self.is_direct);
        let (item, is_unread) = (group.item, group.unread > 0);
        // The older ones stay read.
        let newest = group.notices[0].id.clone();
        let unseen: Vec<String> = self.new.iter().cloned().collect();
        self.in_shell(window, cx, move |shell, _, cx| {
            let saved = shell.with_store(|store| match is_unread {
                true => store
                    .mark_read(&[item], Some(is_direct))
                    .and_then(|()| store.mark_unread(&unseen)),
                false => store.mark_unread(&[newest]),
            });
            shell.say_unsaved(saved, cx);
            shell.notices_changed(cx);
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
        let (item, notice, is_unread) = (group.item, &group.notices[0], group.unread > 0);
        let (who, what, text) = parts(notice);
        let area = self.board_area.read(cx);
        let facts = area.index().and_then(|index| index.item(item));
        let kind = facts
            .zip(area.names())
            .map(|(facts, names)| work_type(facts, names));
        let key = facts.map(|it| SharedString::from(it.key.clone()));
        let title = facts.map(summary);
        let when = when(notice.at, Utc::now());
        let exact = SharedString::from(time_text(notice.at));
        let more = match group.notices.len() - 1 {
            0 => None,
            count => Some(SharedString::from(format!("{count} earlier"))),
        };
        let label = [
            is_unread.then(|| "Unread".to_string()),
            Some(sentence(notice)),
            Some(format!(
                "{} {}",
                key.clone().unwrap_or_default(),
                title.clone().unwrap_or_default()
            )),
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
        let dot = Button::new(("mark", item))
            .ghost()
            .small()
            .w_6()
            .tab_stop(false)
            .tooltip(mark)
            .accessibility_label(format!("{mark}: {}", key.clone().unwrap_or_default()))
            .child(dot)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                // The keys go on from there.
                this.cursor = Some(item);
                this.focus.focus(window, cx);
                this.toggle(at, window, cx);
            }));
        let dot = div().flex_shrink_0().child(dot);
        let dot = match is_unread {
            true => dot,
            // It comes with the pointer. The keyboard has a key for it.
            false => unseen(dot).group_hover("notice", seen),
        };
        let is_current = self.cursor == Some(item);
        let has_ring = has_keyboard && is_current;
        let is_open = match self.panel.read(cx).item() {
            Some(open) => open == item,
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
            .children(key.map(muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(title.map(|title| name("summary", title))),
            )
            .children(more.filter(|_| !is_narrow).map(muted));
        let text = text.filter(|_| lines > 0).map(|text| {
            clamped("text", text.to_string(), lines)
                .line_height(LINE)
                .h(LINE * lines as f32)
                .text_color(roles.text_muted)
        });
        let place = self.cursor_at.clone();
        line.id(("notice", item))
            .role(Role::ListBoxOption)
            .aria_label(label.join(", "))
            .aria_selected(is_open)
            .when(has_ring, |line| line.aria_active_descendant())
            .test_support()
            .group("notice")
            .when(is_current, |line| {
                line.on_prepaint(move |bounds, _, _| place.set(Some(bounds)))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.cursor = Some(item);
                this.focus.focus(window, cx);
                this.open(at, window, cx);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.cursor = Some(item);
                    cx.notify();
                    this.in_shell(window, cx, move |shell, window, cx| {
                        shell.open_card_menu(item, window, cx);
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
        let read = self.left_out;
        let text: SharedString = match (read, self.is_direct) {
            (0, true) => "Mentions, comments and work assigned to you show up here.".into(),
            (0, false) => {
                "Other changes to work you watch, reported or are assigned to show up here.".into()
            }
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
        let shown = |unread| Some(unread).filter(|it| *it > 0);
        let names = [
            ("Direct", shown(self.unread.0)),
            ("Watching", shown(self.unread.1)),
        ];
        let is_direct = self.is_direct;
        let unread = if is_direct {
            self.unread.0
        } else {
            self.unread.1
        };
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
        let all = Button::new("mark-all")
            .ghost()
            .small()
            .label("Mark all as read")
            .disabled(unread <= self.new.len())
            .on_click(cx.listener(move |this, _, window, cx| {
                let unseen: Vec<String> = this.new.iter().cloned().collect();
                this.in_shell(window, cx, move |shell, _, cx| {
                    shell.mark_all_read(is_direct, &unseen, cx);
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
        let (is_narrow, mut settings) = (self.is_narrow(), Some(settings));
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
                    .h_8()
                    .px_4()
                    .gap_2()
                    .text_sm()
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
                            this.cursor = this.groups.first().map(|it| it.item);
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
            self.cursor = self.groups.first().map(|it| it.item);
        }
        let in_jira = Button::new("jiras-own")
            .link()
            .xsmall()
            .icon(IconName::ExternalLink)
            .label("Open Jira")
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(shell) = this.shell.upgrade() {
                    let site = &shell.read(cx).session().credentials.site;
                    cx.open_url(&format!("{site}/jira"));
                }
            }));
        let foot = h_flex()
            .flex_shrink_0()
            .max_w(WIDEST)
            .px_4()
            .py_2()
            .flex_wrap()
            .gap_2()
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                div()
                    .max_w_full()
                    .child("What you read here stays unread in Jira, behind the bell there."),
            )
            .child(in_jira);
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
            .child(foot)
    }
}
