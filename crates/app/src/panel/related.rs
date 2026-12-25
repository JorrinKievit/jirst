//! The work items around the open one: its parent, child items and linked work items.

use gpui_kit::{
    AnyElement, App, Context, ElementId, FontWeight, IntoElement, Role, SharedString,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{ActiveTheme, Icon, h_flex, progress::Progress, tooltip::Tooltip, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    facts::{Facts, Index},
    jql::Names,
};
use serde_json::Value;

use super::{Content, Open, Panel, ROWS, more, part};
use crate::{
    board::card::{browse_url, is_done, summary, work_type, work_type_of},
    theme::{ActiveRoles, ring},
    ui::{Lozenge, Priority, StatusCategory, WorkType, name, person, section},
};

/// Linked work items with the same relation to the open one.
pub(super) struct Group {
    /// In the words of the site, such as "is blocked by".
    relation: SharedString,
    items: Vec<Linked>,
}

/// A linked work item as the open one describes it. If it's in the local copy, that is newer.
struct Linked {
    id: Option<u64>,
    key: String,
    fields: Value,
}

pub(super) fn links(all: &Value) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for link in all.as_array().into_iter().flatten() {
        // Each link has one of the two: the other end is the open work item itself.
        let ends = [("inwardIssue", "inward"), ("outwardIssue", "outward")];
        for (end, relation) in ends {
            let item = &link[end];
            let Some(key) = item["key"].as_str() else {
                continue;
            };
            let relation = link["type"][relation].as_str().unwrap_or("is linked to");
            let linked = Linked {
                id: item["id"].as_str().and_then(|id| id.parse().ok()),
                key: key.into(),
                fields: item["fields"].clone(),
            };
            match groups.iter_mut().find(|group| group.relation == relation) {
                Some(group) => group.items.push(linked),
                None => groups.push(Group {
                    relation: relation.to_string().into(),
                    items: vec![linked],
                }),
            }
        }
    }
    groups
}

/// A work item on one line.
struct Row {
    key: SharedString,
    summary: SharedString,
    kind: WorkType,
    priority: Option<(Priority, SharedString)>,
    assignee: Option<SharedString>,
    status: Option<(SharedString, StatusCategory)>,
    is_done: bool,
}

impl Row {
    fn of(item: &Facts, names: &Names) -> Row {
        let status = item.first("status").map(|status| {
            let category = StatusCategory::of(names.status_category(&status.id));
            (status.name.to_string().into(), category)
        });
        let priority = item.first("priority").and_then(|priority| {
            let level = Priority::ALL[names.priority_level(&priority.id)?];
            Some((level, priority.name.to_string().into()))
        });
        Row {
            key: item.key.to_string().into(),
            summary: summary(item),
            kind: work_type(item, names),
            priority,
            assignee: item.first("assignee").map(|it| it.name.to_string().into()),
            status,
            is_done: is_done(item, names),
        }
    }

    fn of_link(linked: &Linked, names: &Names) -> Row {
        let text = |value: &Value| {
            value
                .as_str()
                .map(|text| SharedString::from(text.to_string()))
        };
        let fields = &linked.fields;
        let category = StatusCategory::of(fields["status"]["statusCategory"]["key"].as_str());
        let level = fields["priority"]["id"].as_str();
        let level = level.and_then(|id| names.priority_level(id));
        let key = SharedString::from(linked.key.clone());
        let kind = fields["issuetype"]["id"].as_str();
        Row {
            summary: text(&fields["summary"]).unwrap_or(key.clone()),
            key,
            kind: kind.map_or(WorkType::Other, |id| work_type_of(id, names)),
            priority: level
                .zip(text(&fields["priority"]["name"]))
                .map(|(level, name)| (Priority::ALL[level], name)),
            // Jira doesn't say who has it.
            assignee: None,
            status: text(&fields["status"]["name"]).map(|name| (name, category)),
            is_done: category == StatusCategory::Done,
        }
    }

    fn label(&self) -> String {
        let status = self.status.iter().map(|(status, _)| status.to_string());
        let priority = self
            .priority
            .iter()
            .map(|(_, name)| format!("{name} priority"));
        let about = [format!("{} {}", self.key, self.summary)].into_iter();
        let about = about.chain(status).chain(priority);
        let about = about.chain(self.assignee.iter().map(ToString::to_string));
        about.collect::<Vec<_>>().join(", ")
    }
}

/// What every line that opens a work item looks like. End it with `a11y_disabled(false)`: with
/// that, Tab scrolls to it.
fn pressable(id: impl Into<ElementId>, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    let roles = cx.roles();
    h_flex()
        .id(id)
        .role(Role::Link)
        .tab_index(0)
        .min_w_0()
        .rounded(cx.theme().radius)
        .cursor_pointer()
        .hover(|row| row.bg(roles.raised_hover))
        .active(|row| row.bg(roles.pressed))
        .focus_visible(|row| row.shadow(vec![ring(roles.accent_text, 2.)]))
}

impl Panel {
    fn facts<'a>(&self, cx: &'a App) -> Option<(&'a Index, &'a Names)> {
        let area = self.board_area.read(cx);
        area.index().zip(area.names())
    }

    fn row(&self, row: Row, has_people: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let key = row.key.to_string();
        let label = row.label();
        let priority = row.priority.map(|(level, name)| {
            let icon = div().id("priority").flex_shrink_0().child(level.icon(cx));
            icon.tooltip(move |window, cx| {
                Tooltip::new(format!("{name} priority")).build(window, cx)
            })
        });
        let who = row.assignee.clone().unwrap_or("Unassigned".into());
        let who = has_people.then(|| {
            let icon = div().id("assignee").flex_shrink_0();
            icon.child(person(row.assignee, cx))
                .tooltip(move |window, cx| Tooltip::new(who.clone()).build(window, cx))
        });
        let status = row.status.map(|(name, category)| {
            let status = Lozenge::new(name, category);
            let cell = h_flex().flex_shrink_0().child(status);
            match self.is_wide {
                // Below each other.
                true => cell.w(px(112.)),
                false => cell.max_w(px(80.)),
            }
        });
        let title = row.summary.clone();
        let summary = div()
            .id("summary")
            .flex_1()
            .min_w_0()
            .truncate()
            .child(row.summary)
            // Also for a short one, because there is little room here.
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx));
        pressable(SharedString::from(format!("item-{}", row.key)), cx)
            .aria_label(label)
            .test_support()
            .h_8()
            .px_2()
            .gap_2()
            .text_sm()
            .on_click(cx.listener(move |this, _, _, cx| this.open_by_key(&key, cx)))
            .child(row.kind.icon(cx).flex_shrink_0())
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .when(row.is_done, |key| key.line_through())
                    .child(row.key),
            )
            .child(summary)
            .children(priority)
            .children(who)
            .children(status)
            .a11y_disabled(false)
            .into_any_element()
    }

    fn open_by_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let url = browse_url(&self.session.credentials.site, key);
        self.open_key(key.into(), url, cx);
    }

    /// A work item in the details, by its summary.
    pub(super) fn link_to(
        &self,
        id: SharedString,
        key: String,
        summary: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = format!("{key} {summary}");
        let facts = self.facts(cx);
        let kind = facts.and_then(|(index, names)| Some(work_type(index.by_key(&key)?, names)));
        let icon = kind.unwrap_or(WorkType::Other).icon(cx);
        let line = pressable(id, cx).aria_label(label).test_support().gap_2();
        line.on_click(cx.listener(move |this, _, _, cx| this.open_by_key(&key, cx)))
            .child(h_flex().w_6().flex_shrink_0().justify_center().child(icon))
            .child(name("value", summary))
            .a11y_disabled(false)
            .into_any_element()
    }

    /// The key of the parent at the top, in front of the key of the work item.
    pub(super) fn parent(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let parent = &self.content()?.item.fields["parent"];
        let key = parent["key"].as_str()?.to_string();
        let facts = self.facts(cx);
        let here = facts.and_then(|(index, names)| Some((index.by_key(&key)?, names)));
        let (kind, title) = match here {
            Some((item, names)) => (work_type(item, names), summary(item)),
            None => {
                let kind = parent["fields"]["issuetype"]["id"].as_str().zip(facts);
                let kind = kind.map_or(WorkType::Other, |(id, (_, names))| work_type_of(id, names));
                let title = parent["fields"]["summary"].as_str().unwrap_or(&key);
                (kind, title.to_string().into())
            }
        };
        let label = SharedString::from(format!("Parent {key} {title}"));
        let hint = title.clone();
        let line = pressable("parent", cx)
            .aria_label(label)
            .test_support()
            .ml_neg_1()
            .px_1()
            .h_6()
            .gap_1p5()
            .font_weight(FontWeight::SEMIBOLD)
            .child(kind.icon(cx).flex_shrink_0())
            .child(div().min_w_0().truncate().child(key.clone()))
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.open_by_key(&key, cx)))
            .a11y_disabled(false);
        let slash = Icon::new(IconName::ChevronRight).size_3().flex_shrink_0();
        let both = h_flex().min_w_0().gap_1p5().child(line).child(slash);
        Some(both.into_any_element())
    }

    pub(super) fn children(&self, open: &Open, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (rows, done, total) = {
            let (index, names) = self.facts(cx)?;
            let all = index.children(open.view.id).iter();
            let all: Vec<&Facts> = all.filter_map(|id| index.item(*id)).collect();
            let done = all.iter().filter(|item| is_done(item, names)).count();
            let shown = all.iter().take(open.view.children);
            let rows: Vec<Row> = shown.map(|item| Row::of(item, names)).collect();
            (rows, done, all.len())
        };
        if total == 0 {
            return None;
        }
        let count = format!("{done} of {total} done");
        let bar = Progress::new("children-done")
            .value(done as f32 / total as f32 * 100.)
            .accessibility_label(count.clone());
        let left = total - rows.len();
        let rows = rows.into_iter().map(|row| self.row(row, true, cx));
        let rows: Vec<_> = rows.collect();
        let more = (left > 0).then(|| {
            let more = more("more-children", format!("Show {} more", left.min(ROWS)));
            h_flex().child(more.on_click(cx.listener(|this, _, _, cx| {
                if let Some(open) = &mut this.open {
                    open.view.children += ROWS;
                }
                cx.notify();
            })))
        });
        let count = section(count, cx).into_any_element();
        let children = part("Child items", Some(count), cx)
            .child(bar)
            .child(v_flex().pt_1().mx_neg_2().children(rows))
            .children(more);
        Some(children.into_any_element())
    }

    pub(super) fn links(&self, content: &Content, cx: &mut Context<Self>) -> Option<AnyElement> {
        if content.links.is_empty() {
            return None;
        }
        let groups: Vec<_> = {
            let (index, names) = self.facts(cx)?;
            let groups = content.links.iter().map(|group| {
                let rows = group.items.iter().map(|linked| {
                    let here = linked.id.and_then(|id| index.item(id));
                    match here {
                        Some(item) => (Row::of(item, names), true),
                        None => (Row::of_link(linked, names), false),
                    }
                });
                (group.relation.clone(), rows.collect::<Vec<_>>())
            });
            groups.collect()
        };
        let groups = groups.into_iter().map(|(relation, rows)| {
            let rows = rows.into_iter();
            let rows: Vec<_> = rows
                .map(|(row, is_here)| self.row(row, is_here, cx))
                .collect();
            let title = div()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(relation.clone());
            v_flex()
                .id(relation.clone())
                .role(Role::Group)
                .aria_label(relation)
                .test_support()
                .child(title)
                .child(v_flex().mx_neg_2().children(rows))
        });
        let groups: Vec<_> = groups.collect();
        let links = part("Linked work items", None, cx);
        Some(
            links
                .child(v_flex().gap_3().children(groups))
                .into_any_element(),
        )
    }
}
