//! What someone can do with a work item. The "..." of the panel, the menu of a card and the
//! palette all show this list.

use gpui_kit::{
    Action, ClipboardItem, Context, Window, assets::IconName, component::notification::Notification,
};
use jirst_core::{
    edits::{Person, is_new},
    forms::May,
    model::WorkItem,
};

use crate::{
    board::{End, card::browse_url},
    edit::comment::DESCRIPTION,
    shell::Shell,
    shortcuts::{
        Assign, AssignToMe, Comment, EditDescription, EditLabels, MoveToBottom, MoveToTop,
    },
};

/// Actions of one group are together, with a line between the groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Change,
    Order,
    Share,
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
}

// The palette asks what these need on a page of its own.
pub const STATUS: &str = "Change status";
pub const ASSIGN: &str = "Assign to";
// What a work item and permissions don't tell. See [`Shell::actions`].
const TO_ME: &str = "Assign to me";
const TO_TOP: &str = "Move to top";
const TO_BOTTOM: &str = "Move to bottom";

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
        },
        Entry {
            name: ASSIGN,
            group: Group::Change,
            icon: IconName::User,
            key: Some(|| Box::new(Assign)),
            shown: |_, may| may.assign,
            run: Shell::choose_assignee,
        },
        Entry {
            name: TO_ME,
            group: Group::Change,
            icon: IconName::User,
            key: Some(|| Box::new(AssignToMe)),
            shown: |_, may| may.assign,
            run: |shell, item, _, cx| shell.assign_to_me(item, cx),
        },
        Entry {
            name: "Edit labels",
            group: Group::Change,
            icon: IconName::Tag,
            key: Some(|| Box::new(EditLabels)),
            shown: |_, may| may.edit,
            run: Shell::edit_labels,
        },
        Entry {
            name: "Comment",
            group: Group::Change,
            icon: IconName::MessageSquare,
            key: Some(|| Box::new(Comment)),
            shown: |_, may| may.comment,
            run: Shell::comment,
        },
        Entry {
            name: "Edit description",
            group: Group::Change,
            icon: IconName::Pencil,
            key: Some(|| Box::new(EditDescription)),
            shown: |_, may| may.edit,
            run: Shell::edit_description,
        },
        Entry {
            name: "Link work item",
            group: Group::Change,
            icon: IconName::Link,
            key: None,
            shown: |_, may| may.link,
            run: Shell::choose_link,
        },
        Entry {
            name: TO_TOP,
            group: Group::Order,
            icon: IconName::ArrowUp,
            key: Some(|| Box::new(MoveToTop)),
            shown: |_, may| may.schedule,
            run: |shell, item, _, cx| {
                let area = shell.board_area.clone();
                area.update(cx, |area, cx| area.rank(item, End::Top, cx));
            },
        },
        Entry {
            name: TO_BOTTOM,
            group: Group::Order,
            icon: IconName::ArrowDown,
            key: Some(|| Box::new(MoveToBottom)),
            shown: |_, may| may.schedule,
            run: |shell, item, _, cx| {
                let area = shell.board_area.clone();
                area.update(cx, |area, cx| area.rank(item, End::Bottom, cx));
            },
        },
        Entry {
            name: "Copy link",
            group: Group::Share,
            icon: IconName::Copy,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| {
                if let Some(key) = shell.item(item).map(|item| item.key) {
                    let url = browse_url(&shell.session().credentials.site, &key);
                    shell.copy_text(url.into(), format!("Copied the link to {key}"), cx);
                }
            },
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
        },
        Entry {
            name: "Open in browser",
            group: Group::Share,
            icon: IconName::ExternalLink,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| {
                if let Some(key) = shell.item(item).map(|item| item.key) {
                    cx.open_url(&browse_url(&shell.session().credentials.site, &key));
                }
            },
        },
    ]
}

impl Shell {
    /// What someone can do with this work item now. None when it isn't here.
    pub(crate) fn actions(&self, id: u64, cx: &Context<Self>) -> Vec<Entry> {
        let Some(item) = self.item(id) else {
            return Vec::new();
        };
        let may = {
            let store = self.copy.store.borrow();
            let space = item.fields["project"]["id"].as_str().unwrap_or_default();
            store.as_ref().and_then(|store| store.may(space).ok()?)
        };
        let may = may.unwrap_or_else(May::everything);
        let assignee = Person::of(&item.fields["assignee"]);
        let is_mine = assignee.is_some_and(|it| it.id == self.me().id);
        let area = self.board_area.read(cx);
        let mut all = entries();
        all.retain(|entry| {
            (entry.shown)(&item, &may)
                // Jira doesn't have it yet, so it has no key and no page.
                && !(entry.group == Group::Share && is_new(id))
                && match entry.name {
                    TO_ME => !is_mine,
                    TO_TOP => area.place_at(id, End::Top).is_some(),
                    TO_BOTTOM => area.place_at(id, End::Bottom).is_some(),
                    _ => true,
                }
        });
        all
    }

    fn copy_text(&self, text: String, said: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notify(Notification::success(said), cx);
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
