//! What moving and changing rows of the backlog does.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    Bounds, Context, Pixels, WeakEntity, Window,
    component::menu::{PopupMenu, PopupMenuItem},
    point, px,
};
use jirst_core::{
    api::ApiError,
    backlog::{Dropped, ListKind, Spot},
    edits::Transition,
};

use super::{drop, why};
use crate::{
    board::{End, cannot_go},
    panel::InRow,
    shell::Shell,
};

/// Where to, and what to call that.
type Lists = Vec<(ListKind, String)>;

/// The lists, and then both ends of the one that the work items are in.
pub(super) fn move_menu(
    menu: PopupMenu,
    shell: &WeakEntity<Shell>,
    items: &[u64],
    lists: &Lists,
) -> PopupMenu {
    let entry = |name: String, to: Result<ListKind, End>| {
        let (shell, items) = (shell.clone(), items.to_vec());
        PopupMenuItem::new(name).on_click(move |_, _, cx| {
            let _ = shell.update(cx, |shell, cx| {
                let items: Vec<u64> = items.iter().map(|id| shell.id_now(*id)).collect();
                shell.board_area.update(cx, |area, cx| match to {
                    Ok(list) => area.move_items(&items, list, Spot::Bottom, cx),
                    Err(end) => area.rank_rows(&items, end, cx),
                });
            });
        })
    };
    let menu = lists.iter().fold(menu, |menu, (kind, name)| {
        menu.item(entry(name.clone(), Ok(*kind)))
    });
    menu.separator()
        .item(entry("Top".into(), Err(End::Top)))
        .item(entry("Bottom".into(), Err(End::Bottom)))
}

impl Shell {
    /// The lists of the backlog that these can go to. None on another screen.
    pub(crate) fn lists_to_move_to(&self, items: &[u64], cx: &Context<Self>) -> Lists {
        let area = self.board_area.read(cx);
        let Some(page) = area.page().filter(|_| !items.is_empty()) else {
            return Vec::new();
        };
        // One can be open in the panel and not be on this page.
        if items.iter().any(|item| area.list_of(*item).is_none()) {
            return Vec::new();
        }
        let may = |item: &u64| {
            self.item(*item)
                .is_some_and(|it| self.may_with(&it).schedule)
        };
        if !items.iter().take(1).all(may) {
            return Vec::new();
        }
        let is_there = |kind: ListKind| {
            let mut all = items.iter().filter_map(|item| area.list_of(*item));
            all.all(|list| list.kind == kind)
        };
        let others = page.lists.iter().filter(|list| !is_there(list.kind));
        others.map(|list| (list.kind, list.name.clone())).collect()
    }

    /// Does what a move on the backlog means.
    pub(crate) fn plan_items(
        &mut self,
        dropped: Dropped,
        to: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if dropped.to_status.is_empty() {
            return self.save_all(dropped.steps, cx);
        }
        // Now, because someone can be on another screen when Jira answers.
        let area = self.board_area.read(cx);
        let items = dropped.to_status.iter().map(|(item, _)| *item);
        let folded = items.filter_map(|item| Some((item, area.folded_in(item)?)));
        let folded: HashMap<u64, u64> = folded.collect();
        let (mut answers, mut unknown) = (Vec::new(), Vec::new());
        for (item, _) in &dropped.to_status {
            match self.known_moves(*item) {
                Some(all) => answers.push((*item, Ok(all))),
                None => unknown.push(*item),
            }
        }
        if unknown.is_empty() {
            return self.move_to_list(dropped, answers, &folded, to, window, cx);
        }
        // ponytail: they stay where they were until Jira answers. Sync keeps the moves of the
        // first 1,000 on the page, so that is rare. The board shows them in their new place.
        let asking = self.ask_all_transitions(unknown, cx);
        cx.spawn_in(window, async move |this, cx| {
            answers.extend(asking.await);
            // The answers can open a form.
            drop::let_go(&this, &[], cx).await;
            let _ = this.update_in(cx, |shell, window, cx| {
                // Someone can have opened a plan by now.
                shell.outside_plan(cx, |shell, cx| {
                    shell.move_to_list(dropped, answers, &folded, to, window, cx);
                });
            });
        })
        .detach();
    }

    /// Gives each the first status of the list that its workflow allows. Those that can't go there
    /// stay, and a message says so.
    fn move_to_list(
        &mut self,
        dropped: Dropped,
        answers: Vec<(u64, Result<Vec<Transition>, String>)>,
        folded: &HashMap<u64, u64>,
        to: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mut ways, mut stay, mut failed) = (Vec::new(), Vec::new(), None);
        let mut stays = HashSet::new();
        for (item, answer) in answers {
            let statuses = dropped.to_status.iter().find(|(id, _)| *id == item);
            let statuses = statuses.map_or(&[][..], |(_, all)| all);
            let all = match answer {
                Ok(all) => self.with_way_back(item, all),
                Err(reason) => {
                    failed = Some(reason);
                    stays.insert(item);
                    continue;
                }
            };
            let way = statuses.iter().find_map(|status| {
                let ways = all.iter().filter(|it| it.to.id == *status && !it.looped);
                ways.min_by_key(|it| it.has_form).cloned()
            });
            match way {
                Some(way) => ways.push((item, way)),
                None => {
                    stays.insert(item);
                    stay.push(self.key_now(item));
                }
            }
        }
        // What is folded in one that stays, stays with it. Behind a form it waits for that.
        let along = folded.iter().filter(|(_, parent)| stays.contains(parent));
        let along: Vec<u64> = along.map(|(item, _)| *item).collect();
        stays.extend(along);
        ways.retain(|(item, _)| !stays.contains(item));
        let asks = ways.iter().filter(|(_, way)| way.has_form);
        let asks: HashSet<u64> = asks.map(|(item, _)| *item).collect();
        let is_behind = |(item, _): &mut (u64, Transition)| {
            folded.get(item).is_some_and(|parent| asks.contains(parent))
        };
        for (item, way) in ways.extract_if(.., is_behind) {
            let waiting = self.editing.folded.entry(folded[&item]);
            waiting.or_default().push((item, way));
        }
        if !stay.is_empty() {
            self.say(cannot_go(&stay, &to), cx);
        }
        if let Some(reason) = failed {
            self.say(reason, cx);
        }
        let ranked = dropped.ranked.iter().filter(|id| !stays.contains(id));
        let ranked: Vec<u64> = ranked.copied().collect();
        self.move_all(ways, &ranked, dropped.place, window, cx);
    }

    /// Opens what changes a field of a row, at its value.
    pub(crate) fn edit_in_row(
        &mut self,
        item: u64,
        field: String,
        at: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let below = at.bottom_left() + point(px(0.), px(4.));
        match &*field {
            "status" => return self.choose_at(below, Shell::choose_status, item, window, cx),
            "assignee" => return self.choose_at(below, Shell::choose_assignee, item, window, cx),
            _ => {}
        }
        // Before the editor takes the keyboard.
        let back = window.focused(cx);
        let panel = self.panel.clone();
        match panel.update(cx, |panel, cx| panel.in_row(item, &field, window, cx)) {
            InRow::Editor(editor) => self.board_area.update(cx, |area, cx| {
                area.edit_over(item, &field, editor.clone(), (at, back), window, cx);
            }),
            InRow::Not => self.say("You can't change this field here".into(), cx),
            InRow::Unknown(about) => {
                let questions = self.editing.questions.clone();
                let asking = super::ask(questions, move |jira| jira.edit_form(item), cx);
                cx.spawn_in(window, async move |this, cx| {
                    let answer = asking.await;
                    let _ = this.update_in(cx, |shell, window, cx| match answer {
                        Ok(fields) => {
                            shell
                                .panel
                                .update(cx, |panel, _| panel.know_form(about, fields));
                            // Someone can be typing somewhere else by now.
                            let is_typing = window
                                .context_stack()
                                .iter()
                                .any(|it| it.contains("Input") || it.contains("RichText"));
                            if !is_typing {
                                shell.edit_in_row(item, field, at, window, cx);
                            }
                        }
                        Err(ApiError::Offline) => {
                            let why =
                                "Jirst needs a connection once to know what you can change here";
                            shell.say(why.into(), cx);
                        }
                        Err(error) => shell.say(why(&error), cx),
                    });
                })
                .detach();
            }
        }
    }

    /// Why a new work item isn't in the list where someone made it.
    pub(crate) fn not_in_list(
        &self,
        item: u64,
        list: ListKind,
        name: &str,
        cx: &Context<Self>,
    ) -> Option<String> {
        let area = self.board_area.read(cx);
        match area.list_of(item) {
            Some(now) if now.kind == list => None,
            Some(now) => Some(format!(
                "It is in {}, and can't go to {name} right away",
                now.name
            )),
            None => {
                let why = self.not_on_board(item, cx);
                why.or_else(|| Some("It isn't on this page".into()))
            }
        }
    }
}
