//! What someone can do with a work item. The "..." of the panel, the menu of a card and the
//! palette all show this list.

use gpui_kit::{Action, ClipboardItem, Context, Window, assets::IconName};
use jirst_core::{
    development::branch_name,
    edits::{Change, Person, is_new},
    forms::May,
    model::WorkItem,
    store::{Store, StoreError},
};

use super::links;
use crate::{
    board::{End, card::browse_url},
    edit::{
        comment::DESCRIPTION,
        move_item::may_move,
        remove::{Closed, is_subtask},
    },
    message::Notification,
    shell::Shell,
    shortcuts::{
        Assign, AssignToMe, Comment, EditDescription, EditLabels, LogTime, MoveToBottom, MoveToTop,
        ToggleWatch,
    },
};

/// Actions of one group are together, with a line between the groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Change,
    Order,
    /// Only on this computer.
    Mine,
    Share,
    /// What happens to the work item as a whole.
    Whole,
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub name: &'static str,
    pub group: Group,
    pub icon: IconName,
    /// The shortcut that does the same.
    pub key: Option<fn() -> Box<dyn Action>>,
    pub shown: fn(&WorkItem, &May) -> bool,
    pub run: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
    /// The same for several at once. `None` for what is about one.
    pub several: Option<Several>,
}

type Several = fn(&mut Shell, Vec<u64>, &mut Window, &mut Context<Shell>);

pub(crate) const TO_TAB: &str = "Open in a tab";
// The palette asks what these need on a page of its own.
pub const STATUS: &str = "Change status";
pub const ASSIGN: &str = "Assign to";
// What a work item and permissions don't tell. See [`Shell::actions`].
pub(crate) const TO_ME: &str = "Assign to me";
pub const COMMENT: &str = "Comment";
pub const EDIT_DESCRIPTION: &str = "Edit description";
pub(crate) const EDIT_FIELDS: &str = "Edit fields";
const ADD_FLAG: &str = "Add flag";
const REMOVE_FLAG: &str = "Remove flag";
pub(crate) const TO_TOP: &str = "Move to top";
pub(crate) const TO_BOTTOM: &str = "Move to bottom";
pub(crate) const LINK: &str = "Link work item";
const LINK_PAGE: &str = "Link Confluence page";
pub(crate) const PARENT: &str = "Change parent";
const REMOVE_LINK: &str = "Remove link";
const REMOVE_COVER: &str = "Remove cover";
pub(crate) const CREATE_CHILD: &str = "Create child item";
pub const LOG_TIME: &str = "Log time";
const TO_SUBTASK: &str = "Convert to sub-task";
const SPLIT: &str = "Split work item";
const RESTORE: &str = "Restore";
pub const WATCH: &str = "Watch";
pub const STOP_WATCHING: &str = "Stop watching";
pub const ADD_VOTE: &str = "Add vote";
pub const REMOVE_VOTE: &str = "Remove vote";
pub const SHOW_VOTERS: &str = "Show voters";
const SHARE: &str = "Share";
const MUTE: &str = "Mute";
const UNMUTE: &str = "Unmute";

fn is_watched(item: &WorkItem) -> bool {
    item.fields["watches"]["isWatching"] == true
}

fn has_voted(item: &WorkItem) -> bool {
    item.fields["votes"]["hasVoted"] == true
}

/// Jira refuses a change to the votes of a resolved one.
fn can_vote(item: &WorkItem) -> bool {
    item.fields["resolution"].is_null()
}

/// All of them, in the order on screen.
pub fn entries() -> Vec<Entry> {
    vec![
        Entry {
            name: STATUS,
            group: Group::Change,
            icon: IconName::ArrowRight,
            key: None,
            shown: |_, may| may.transition,
            run: Shell::choose_status,
            several: Some(Shell::choose_status_of),
        },
        Entry {
            name: EDIT_FIELDS,
            group: Group::Change,
            icon: IconName::ListChecks,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.edit_fields(vec![item], window, cx),
            several: Some(Shell::edit_fields),
        },
        Entry {
            name: ASSIGN,
            group: Group::Change,
            icon: IconName::User,
            key: Some(|| Box::new(Assign)),
            shown: |_, may| may.assign,
            run: Shell::choose_assignee,
            several: Some(Shell::choose_assignee_of),
        },
        Entry {
            name: TO_ME,
            group: Group::Change,
            icon: IconName::User,
            key: Some(|| Box::new(AssignToMe)),
            shown: |_, may| may.assign,
            run: |shell, item, _, cx| shell.assign_to_me(item, cx),
            several: Some(|shell, items, _, cx| shell.assign_all(items, Some(shell.me()), cx)),
        },
        Entry {
            name: "Edit labels",
            group: Group::Change,
            icon: IconName::Tag,
            key: Some(|| Box::new(EditLabels)),
            shown: |_, may| may.edit,
            run: Shell::edit_labels,
            several: None,
        },
        Entry {
            name: COMMENT,
            group: Group::Change,
            icon: IconName::MessageSquare,
            key: Some(|| Box::new(Comment)),
            shown: |_, may| may.comment,
            run: Shell::comment,
            several: Some(Shell::comment_on),
        },
        Entry {
            name: "Mention the agent",
            group: Group::Change,
            icon: IconName::Bot,
            key: None,
            // On a request it would be an internal note, and a mention in that wakes nobody.
            shown: |item, may| {
                let is_request = item.fields["project"]["projectTypeKey"] == "service_desk";
                may.comment && !is_request && !jirst_core::agents::of(item).is_empty()
            },
            run: Shell::talk_to_agent,
            several: None,
        },
        Entry {
            name: ADD_FLAG,
            group: Group::Change,
            icon: IconName::Flag,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.ask_flag(vec![item], true, window, cx),
            several: Some(|shell, items, window, cx| shell.ask_flag(items, true, window, cx)),
        },
        Entry {
            name: REMOVE_FLAG,
            group: Group::Change,
            icon: IconName::FlagOff,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.ask_flag(vec![item], false, window, cx),
            several: Some(|shell, items, window, cx| shell.ask_flag(items, false, window, cx)),
        },
        Entry {
            name: WATCH,
            group: Group::Change,
            icon: IconName::Eye,
            key: Some(|| Box::new(ToggleWatch)),
            shown: |item, _| !is_watched(item),
            run: |shell, item, _, cx| shell.watch_all(vec![item], true, cx),
            several: Some(|shell, items, _, cx| shell.watch_all(items, true, cx)),
        },
        Entry {
            name: STOP_WATCHING,
            group: Group::Change,
            icon: IconName::EyeOff,
            key: Some(|| Box::new(ToggleWatch)),
            shown: |item, _| is_watched(item),
            run: |shell, item, _, cx| shell.watch_all(vec![item], false, cx),
            several: Some(|shell, items, _, cx| shell.watch_all(items, false, cx)),
        },
        Entry {
            name: ADD_VOTE,
            group: Group::Change,
            icon: IconName::ThumbsUp,
            key: None,
            shown: |item, _| can_vote(item) && !has_voted(item),
            run: |shell, item, _, cx| {
                shell.edit(item, Change::Vote { on: true }, cx);
            },
            several: None,
        },
        Entry {
            name: REMOVE_VOTE,
            group: Group::Change,
            icon: IconName::ThumbsDown,
            key: None,
            shown: |item, _| can_vote(item) && has_voted(item),
            run: |shell, item, _, cx| {
                shell.edit(item, Change::Vote { on: false }, cx);
            },
            several: None,
        },
        Entry {
            name: SHOW_VOTERS,
            group: Group::Change,
            icon: IconName::Users,
            key: None,
            shown: |item, may| {
                let votes = item.fields["votes"]["votes"].as_u64();
                may.see_watchers && votes.is_some_and(|votes| votes > 0)
            },
            run: Shell::show_voters,
            several: None,
        },
        Entry {
            name: LOG_TIME,
            group: Group::Change,
            icon: IconName::Clock,
            key: Some(|| Box::new(LogTime)),
            shown: |_, may| may.log_work,
            run: Shell::log_time,
            several: None,
        },
        Entry {
            name: EDIT_DESCRIPTION,
            group: Group::Change,
            icon: IconName::Pencil,
            key: Some(|| Box::new(EditDescription)),
            shown: |_, may| may.edit,
            run: Shell::edit_description,
            several: None,
        },
        Entry {
            name: LINK,
            group: Group::Change,
            icon: IconName::Link,
            key: None,
            shown: |_, may| may.link,
            run: Shell::choose_link,
            several: None,
        },
        Entry {
            name: LINK_PAGE,
            group: Group::Change,
            icon: IconName::BookOpen,
            key: None,
            shown: |_, may| may.link,
            run: Shell::choose_page,
            several: None,
        },
        Entry {
            name: "Add attachment",
            group: Group::Change,
            icon: IconName::Paperclip,
            key: None,
            shown: |_, may| may.attach,
            run: |shell, item, _, cx| shell.choose_files(item, cx),
            several: None,
        },
        Entry {
            name: REMOVE_LINK,
            group: Group::Change,
            icon: IconName::Unlink,
            key: None,
            shown: |item, may| may.link && !links::removable(item).is_empty(),
            run: Shell::choose_unlink,
            several: None,
        },
        Entry {
            name: PARENT,
            group: Group::Change,
            icon: IconName::ListTree,
            key: None,
            shown: |_, may| may.edit,
            run: Shell::choose_parent,
            several: None,
        },
        // The panel has its own way.
        Entry {
            name: CREATE_CHILD,
            group: Group::Change,
            icon: IconName::Plus,
            key: None,
            shown: |_, may| may.create,
            run: |shell, item, _, cx| {
                if let Some(table) = shell.work_table(cx) {
                    table.update(cx, |table, cx| table.create_below(item, cx));
                }
            },
            several: None,
        },
        Entry {
            name: TO_TOP,
            group: Group::Order,
            icon: IconName::ArrowUp,
            key: Some(|| Box::new(MoveToTop)),
            shown: |_, may| may.schedule,
            run: |shell, item, _, cx| shell.rank_item(item, End::Top, cx),
            several: None,
        },
        Entry {
            name: TO_BOTTOM,
            group: Group::Order,
            icon: IconName::ArrowDown,
            key: Some(|| Box::new(MoveToBottom)),
            shown: |_, may| may.schedule,
            run: |shell, item, _, cx| shell.rank_item(item, End::Bottom, cx),
            several: None,
        },
        Entry {
            name: "Select cover",
            group: Group::Mine,
            icon: IconName::Image,
            key: None,
            shown: |_, _| true,
            run: Shell::choose_cover,
            several: None,
        },
        Entry {
            name: REMOVE_COVER,
            group: Group::Mine,
            icon: IconName::ImageOff,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| shell.set_cover(item, None, cx),
            several: None,
        },
        Entry {
            name: MUTE,
            group: Group::Mine,
            icon: IconName::BellOff,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| shell.mute(item, true, cx),
            several: None,
        },
        Entry {
            name: UNMUTE,
            group: Group::Mine,
            icon: IconName::Bell,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| shell.mute(item, false, cx),
            several: None,
        },
        Entry {
            name: SHARE,
            group: Group::Share,
            icon: IconName::Share2,
            key: None,
            shown: |_, _| true,
            run: Shell::share,
            several: None,
        },
        Entry {
            name: "Copy link",
            group: Group::Share,
            icon: IconName::Copy,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| shell.copy_item_link(item, cx),
            several: None,
        },
        Entry {
            name: "Copy key",
            group: Group::Share,
            icon: IconName::Copy,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| {
                if let Some(key) = shell.item(item).map(|item| item.key) {
                    shell.copy_text(key.clone(), format!("Copied {key}"), cx);
                }
            },
            several: None,
        },
        Entry {
            name: "Copy git command",
            group: Group::Share,
            icon: IconName::GitBranch,
            key: None,
            shown: |_, may| may.see_development,
            run: |shell, item, _, cx| shell.copy_git_command(item, cx),
            several: None,
        },
        Entry {
            name: "Open in browser",
            group: Group::Share,
            icon: IconName::ExternalLink,
            key: None,
            shown: |_, _| true,
            run: Shell::open_in_browser,
            several: None,
        },
        Entry {
            name: TO_TAB,
            group: Group::Share,
            icon: IconName::AppWindow,
            key: None,
            shown: |_, _| true,
            run: Shell::item_to_tab,
            several: Some(Shell::open_item_tabs),
        },
        Entry {
            name: "Clone",
            group: Group::Whole,
            icon: IconName::CopyPlus,
            key: None,
            shown: |_, may| may.create,
            run: Shell::clone_item,
            several: None,
        },
        Entry {
            name: SPLIT,
            group: Group::Whole,
            icon: IconName::Split,
            key: None,
            shown: |item, may| may.create && may.edit && may.link && !is_subtask(item),
            run: Shell::split_item,
            several: None,
        },
        Entry {
            name: "Move",
            group: Group::Whole,
            icon: IconName::FolderInput,
            key: None,
            shown: |_, may| may_move(may),
            run: |shell, item, window, cx| shell.move_items(vec![item], window, cx),
            several: Some(Shell::move_items),
        },
        Entry {
            name: "Move in browser",
            group: Group::Whole,
            icon: IconName::FolderInput,
            key: None,
            shown: |_, may| may.move_away && !may_move(may),
            run: |shell, item, _, cx| shell.move_in_browser(item, cx),
            several: None,
        },
        Entry {
            name: "Convert to work item",
            group: Group::Whole,
            icon: IconName::CornerLeftUp,
            key: None,
            shown: |item, may| may_move(may) && is_subtask(item),
            run: Shell::convert,
            several: None,
        },
        Entry {
            name: TO_SUBTASK,
            group: Group::Whole,
            icon: IconName::CornerDownRight,
            key: None,
            shown: |item, may| may_move(may) && !is_subtask(item),
            run: Shell::convert,
            several: None,
        },
        Entry {
            name: "Archive",
            group: Group::Whole,
            icon: IconName::Archive,
            key: None,
            shown: |item, may| may.administer && !is_subtask(item),
            run: |shell, item, window, cx| shell.archive(vec![item], window, cx),
            several: Some(Shell::archive),
        },
        Entry {
            name: "Archive in browser",
            group: Group::Whole,
            icon: IconName::Archive,
            key: None,
            shown: |item, may| may.archive && !may.administer && !is_subtask(item),
            run: Shell::open_in_browser,
            several: None,
        },
        Entry {
            name: RESTORE,
            group: Group::Whole,
            icon: IconName::ArchiveRestore,
            key: None,
            shown: |item, may| may.administer && !is_subtask(item),
            run: |shell, item, _, cx| shell.restore(vec![item], cx),
            several: None,
        },
        Entry {
            name: "Delete",
            group: Group::Whole,
            icon: IconName::Trash,
            key: None,
            shown: |_, may| may.delete,
            run: |shell, item, window, cx| shell.delete(vec![item], window, cx),
            several: Some(Shell::delete),
        },
    ]
}

impl Shell {
    /// What someone can do with this work item now. None when it isn't here.
    pub(crate) fn actions(&self, id: u64, cx: &Context<Self>) -> Vec<Entry> {
        let mut all = self.actions_on(id, entries(), cx);
        // One has the panel for the first, and a list in the menu of its bar for the other.
        all.retain(|entry| ![EDIT_FIELDS, crate::plan::CHANGE_SPRINT].contains(&entry.name));
        all
    }

    /// What someone can do with at least one of these at once.
    pub(crate) fn actions_of_several(&self, ids: &[u64], cx: &Context<Self>) -> Vec<Entry> {
        let mut all = match self.in_plan() {
            // It has some of its own.
            true => self.entries_in_plan(entries(), cx),
            false => entries(),
        };
        all.retain(|entry| entry.several.is_some());
        let mut found: Vec<&str> = Vec::new();
        let area = self.board_area.read(cx);
        for (at, id) in ids.iter().enumerate() {
            let is_flagged = area.is_flagged(*id);
            let missing = all.iter().filter(|it| !found.contains(&it.name));
            let missing = missing.filter(|it| match it.name {
                ADD_FLAG => !is_flagged,
                REMOVE_FLAG => is_flagged,
                // ponytail: reading a thousand of them takes too long for a menu, so what only a
                // later one can do is left out. The index would have to know who watches.
                _ => at < 100,
            });
            let missing: Vec<Entry> = missing.copied().collect();
            // Usually the first one can do nearly everything.
            if missing.is_empty() {
                continue;
            }
            found.extend(self.actions_on(*id, missing, cx).iter().map(|it| it.name));
        }
        all.retain(|entry| found.contains(&entry.name));
        all
    }

    /// What this person may do with a work item.
    pub(crate) fn may_with(&self, item: &WorkItem) -> May {
        let store = self.copy.store.borrow();
        let space = item.fields["project"]["id"].as_str().unwrap_or_default();
        let may = store.as_ref().and_then(|store| store.may(space).ok()?);
        // What goes away waits until Jira said that it can.
        may.unwrap_or_else(|| May {
            delete: false,
            administer: false,
            ..May::everything()
        })
    }

    fn actions_on(&self, id: u64, all: Vec<Entry>, cx: &Context<Self>) -> Vec<Entry> {
        let in_plan = self.in_plan();
        let mut all = match in_plan {
            true => self.entries_in_plan(all, cx),
            false => all,
        };
        let Some(item) = self.item(id) else {
            return Vec::new();
        };
        let may = self.may_with(&item);
        let assignee = Person::of(&item.fields["assignee"]);
        let is_mine = assignee.is_some_and(|it| it.id == self.me().id);
        let area = self.board_area.read(cx);
        let has_flags = area.names().is_some_and(|it| it.flag_field().is_some());
        let closed = self.closed(&item);
        let is_archived = closed == Some(Closed::Archived);
        let is_plain = self.level_of(&item) == 0;
        let has_votes = self.site_has(Store::has_votes);
        let has_pages = self.site_has(Store::has_confluence);
        let is_muted = self.is_muted(id);
        let has_watchers = self.site_has(Store::has_watchers);
        all.retain(|entry| {
            (entry.shown)(&item, &may)
                && (closed.is_none()
                    || entry.group == Group::Share
                    || entry.name == RESTORE)
                // Jira doesn't have it yet, so it has no key and no page.
                && !(matches!(entry.group, Group::Share | Group::Whole)
                    && is_new(id)
                    && entry.name != crate::plan::REMOVE)
                && match entry.name {
                    // It has one already, or it is only in a plan.
                    TO_TAB => {
                        let here = self.screens.here.as_ref();
                        let is_there = here.is_some_and(|it| it.item == Some(self.id_now(id)));
                        !is_there && (!in_plan || self.item_in_jira(id).is_some())
                    }
                    PARENT => in_plan || self.can_have_parent(&item),
                    LINK_PAGE => has_pages,
                    TO_ME => !is_mine,
                    WATCH | STOP_WATCHING => has_watchers,
                    ADD_VOTE | REMOVE_VOTE | SHOW_VOTERS => has_votes,
                    // Jira sends it, and the others only copy.
                    SHARE => closed.is_none(),
                    ADD_FLAG => has_flags && !area.is_flagged(id),
                    REMOVE_FLAG => has_flags && area.is_flagged(id),
                    MUTE => !is_muted && !is_new(id),
                    UNMUTE => is_muted,
                    REMOVE_COVER => self.has_cover(id, cx),
                    LOG_TIME => self.has_time(&item),
                    RESTORE => is_archived,
                    TO_SUBTASK => is_plain,
                    SPLIT => self.can_split(&item, cx),
                    CREATE_CHILD => {
                        let table = self.work_table(cx);
                        table.is_some_and(|it| it.read(cx).can_create_below(id, cx))
                    }
                    // The plan says why, when it can't.
                    TO_TOP | TO_BOTTOM if in_plan => true,
                    TO_TOP => area.place_at(id, End::Top).is_some(),
                    TO_BOTTOM => area.place_at(id, End::Bottom).is_some(),
                    _ => true,
                }
        });
        all
    }

    /// Whether the site has something turned on.
    pub(crate) fn site_has(&self, what: fn(&Store) -> Result<bool, StoreError>) -> bool {
        let store = self.copy.store.borrow();
        store.as_ref().is_none_or(|it| what(it).unwrap_or(true))
    }

    pub(crate) fn copy_item_link(&self, item: u64, cx: &mut Context<Self>) {
        if let Some(key) = self.item(item).map(|item| item.key) {
            let url = browse_url(&self.session().credentials.site, &key);
            self.copy_text(url.into(), format!("Copied the link to {key}"), cx);
        }
    }

    pub(crate) fn copy_git_command(&self, item: u64, cx: &mut Context<Self>) {
        if let Some(item) = self.item(item) {
            let summary = item.fields["summary"].as_str().unwrap_or_default();
            let branch = branch_name(&item.key, summary);
            let command = format!("git checkout -b {branch}");
            self.copy_text(command.clone(), format!("Copied {command}"), cx);
        }
    }

    fn rank_item(&mut self, item: u64, to: End, cx: &mut Context<Self>) {
        if let Some(plan) = self.screens.plan().filter(|_| self.in_plan()) {
            return plan.update(cx, |plan, cx| plan.rank(item, to, cx));
        }
        let area = self.board_area.clone();
        area.update(cx, |area, cx| area.rank(item, to, cx));
    }

    fn open_in_browser(&mut self, item: u64, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.item(item).map(|item| item.key) {
            cx.open_url(&browse_url(&self.session().credentials.site, &key));
        }
    }

    pub(crate) fn copy_text(&self, text: String, said: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notify(Notification::success(said), cx);
    }

    /// Something to know that nobody has to do anything about.
    pub(crate) fn inform(&self, text: String, cx: &mut Context<Self>) {
        self.notify(Notification::info(text), cx);
    }

    /// Opens the labels in the panel, as `L` does in Jira.
    pub(crate) fn edit_labels(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_field("labels", item, window, cx);
    }

    pub(crate) fn edit_description(
        &mut self,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_field(DESCRIPTION, item, window, cx);
    }

    fn edit_field(
        &mut self,
        field: &'static str,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.read(cx).item() != Some(item) {
            self.open_item(item, window, cx);
        }
        self.panel
            .update(cx, |panel, cx| panel.edit_soon(field, window, cx));
    }
}
