//! The activity stream: who did what, the newest first.

use gpui_kit::{
    AnyElement, App, Context, IntoElement, Role, SharedString, Window,
    base::TestSupportExt,
    component::{h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    dashboards::{Activity, Did, Filled},
    log::{Entry, Logged},
    model::RefKind,
};

use super::{Around, GadgetView, link, nothing, press, rows_that_fit};
use crate::{
    board::card::{shown_key, summary},
    dashboards::{Known, gadget::GadgetFrame},
    panel::time_text,
    shell::ago,
    theme::ActiveRoles,
    ui::{clamped, person},
};

pub struct Stream;

impl GadgetView for Stream {
    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Activity(all) = filled else {
            return div().into_any_element();
        };
        if all.is_empty() {
            return nothing("Nothing happened yet", cx);
        }
        let name_of = |id: &str, cx: &App| -> Option<String> {
            let shell = around.shell.upgrade()?;
            Some(shell.read(cx).known_person(id, cx)?.to_string())
        };
        let rows = all.iter().enumerate().map(|(at, it)| {
            let did = match &it.did {
                Did::Created => "created this".into(),
                Did::Commented(_) => "commented".into(),
                Did::Changed(entries) => changed(entries, &around.known, &|id| name_of(id, cx)),
            };
            row(at, it, did, around, cx)
        });
        let rows: Vec<_> = rows.collect();
        let list = v_flex().id("stream").role(Role::List).size_full();
        list.aria_label(around.title.clone())
            .child(rows_that_fit(rows, px(12.), around))
            .into_any_element()
    }
}

fn row(at: usize, it: &Activity, did: String, around: &Around, cx: &App) -> AnyElement {
    let roles = cx.roles();
    let who = it.who.as_ref().map_or("Someone", |who| &who.name);
    let who = SharedString::from(who.to_string());
    let who_id = it.who.as_ref().map(|who| who.id.to_string());
    let item = around.known.index.item(it.item);
    let about = item.map(|item| format!("{} {}", shown_key(&item.key), summary(item)));
    let about = about.unwrap_or_else(|| "A work item that is gone".into());
    let id = it.item;
    let open = press(around, move |shell, window, cx| {
        shell.open_item(id, window, cx)
    });
    let said = match &it.did {
        Did::Commented(text) if !text.trim().is_empty() => {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            Some(clamped("comment", text, 2).text_color(roles.text_muted))
        }
        _ => None,
    };
    let whole = time_text(it.at);
    h_flex()
        .id(("activity", at))
        .role(Role::ListItem)
        .aria_label(format!("{who} {did}: {about}"))
        .aria_description(whole.clone())
        .test_support()
        .items_start()
        .gap_2()
        .text_sm()
        .child(
            div()
                .flex_shrink_0()
                .child(person(Some(who.clone()), cx).of(who_id)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .child(div().w_full().child(format!("{who} {did}")))
                .child(link(format!("open-activity-{at}"), about, around, open))
                .children(said),
        )
        .child(
            div()
                .id("when")
                .flex_shrink_0()
                .text_xs()
                .text_color(roles.text_muted)
                .child(ago(it.at, around.now))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx)),
        )
        .into_any_element()
}

/// What someone changed in one go. The first change says it, and the others are counted.
fn changed(entries: &[Entry], known: &Known, person: &dyn Fn(&str) -> Option<String>) -> String {
    // What matters most to others comes first.
    let place = |it: &&Entry| match it.field {
        Logged::Status => 0,
        Logged::Assignee => 1,
        Logged::Resolution => 3,
        _ => 2,
    };
    let Some(first) = entries.iter().min_by_key(place) else {
        return "changed this".into();
    };
    // Jira sets this one along with the status.
    let others = entries
        .iter()
        .filter(|it| it.id != first.id || it.field != first.field);
    let others =
        others.filter(|it| !(it.field == Logged::Resolution && first.field == Logged::Status));
    let said = change(first, known, person);
    match others.count() {
        0 => said,
        1 => format!("{said} and changed something else"),
        count => format!("{said} and changed {count} other things"),
    }
}

fn change(entry: &Entry, known: &Known, person: &dyn Fn(&str) -> Option<String>) -> String {
    let to = entry.to.as_deref().filter(|it| !it.is_empty());
    let named = |kind| to.and_then(|id| known.name(kind, id));
    // A field that goes by the id of something the site has.
    let set = |what: &str, kind| match (to, named(kind)) {
        (None, _) => format!("removed the {what}"),
        (_, Some(name)) => format!("changed the {what} to {name}"),
        _ => format!("changed the {what}"),
    };
    // One that can have several, of which one came or went.
    let one = |what: &str, kind| {
        let from = entry.from.as_deref().filter(|it| !it.is_empty());
        let came = named(kind).map(|name| format!("added the {what} {name}"));
        let went = from.and_then(|id| known.name(kind, id));
        let went = went.map(|name| format!("removed the {what} {name}"));
        came.or(went)
            .unwrap_or_else(|| format!("changed the {what}s"))
    };
    match &entry.field {
        Logged::Status => match to.and_then(|id| known.names.status_name(id)) {
            Some(name) => format!("changed the status to {name}"),
            None => "changed the status".into(),
        },
        Logged::Assignee => match to {
            None => "removed the assignee".into(),
            Some(id) => match person(id) {
                Some(name) => format!("assigned this to {name}"),
                None => "changed the assignee".into(),
            },
        },
        Logged::Resolution => match to {
            Some(_) => "resolved this".into(),
            None => "reopened this".into(),
        },
        Logged::Priority => set("priority", RefKind::Priority),
        Logged::WorkType => set("work type", RefKind::WorkType),
        Logged::Space => set("space", RefKind::Space),
        Logged::FixVersions => one("fix version", RefKind::Version),
        Logged::Components => one("component", RefKind::Component),
        Logged::Sprint => {
            // All of them, and the last one is where it is now.
            let last = to.and_then(|all| all.rsplit(',').next()).map(str::trim);
            match last.and_then(|id| known.name(RefKind::Sprint, id)) {
                Some(name) => format!("moved this to {name}"),
                None => "changed the sprint".into(),
            }
        }
        Logged::Flag => match to {
            Some(_) => "flagged this".into(),
            None => "removed the flag".into(),
        },
        Logged::Summary => "changed the summary".into(),
        Logged::Description => "changed the description".into(),
        Logged::Labels => "changed the labels".into(),
        Logged::DueDate => match to {
            Some(_) => "changed the due date".into(),
            None => "removed the due date".into(),
        },
        Logged::Attachment => match to {
            Some(_) => "added an attachment".into(),
            None => "removed an attachment".into(),
        },
        Logged::Child => "changed the child items".into(),
        Logged::TimeSpent => "logged time".into(),
        Logged::Estimate(_) | Logged::OriginalTime => "changed the estimate".into(),
        Logged::TimeLeft => "changed the time that is left".into(),
    }
}
