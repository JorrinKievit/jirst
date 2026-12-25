//! Saving a plan in a file, also one that Jirst can't read.

use std::{env, path::PathBuf, rc::Rc};

use gpui_kit::{
    AnyElement, App, IntoElement, SharedString, Window,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        notification::Notification,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    plan::{Plan, PlanError, PlanState, to_file},
    site::SiteUrl,
    store::Store,
};

use crate::ui::name as cut_off;

/// What to call a plan that can't be read.
pub const UNREADABLE: &str = "A plan that can't be read";

/// A plan as it goes into a file.
pub struct Kept {
    pub name: SharedString,
    pub bytes: Vec<u8>,
}

/// One that can't be read goes in as it is.
pub fn bytes(
    store: &Store,
    id: &str,
    plan: &Result<Plan, PlanError>,
    site: &SiteUrl,
) -> Option<Vec<u8>> {
    match plan {
        Ok(plan) => Some(to_file(plan, site)),
        Err(_) => {
            let text = store.setting(&format!("app.plan.{id}")).ok()??;
            Some(text.into_bytes())
        }
    }
}

/// Every plan that someone would miss.
pub fn kept(store: &Store, site: &SiteUrl) -> Vec<Kept> {
    let plans = store.plans().unwrap_or_default();
    let kept = plans.into_iter().filter_map(|(id, plan)| {
        let name = match &plan {
            Ok(plan) if matches!(plan.state, PlanState::Trash(_)) => return None,
            Ok(plan) => plan.name.clone(),
            Err(_) => UNREADABLE.into(),
        };
        let bytes = bytes(store, &id, &plan, site)?;
        let name = name.into();
        Some(Kept { name, bytes })
    });
    kept.collect()
}

/// Asks where to save it.
pub fn save(name: &str, bytes: Vec<u8>, window: &mut Window, cx: &mut App) {
    // Signs that Windows doesn't allow in the name of a file.
    let name = name.replace(
        |it: char| it.is_control() || r#"<>:"/\|?*"#.contains(it),
        "-",
    );
    let folder = env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let asking = cx.prompt_for_new_path(&folder, Some(&format!("{name}.jirst-plan")));
    let saving = window.spawn(cx, async move |cx| {
        let saved = match asking.await {
            Ok(Ok(Some(path))) => {
                let writing = cx.background_spawn(async move { std::fs::write(path, bytes) });
                writing.await.map_err(|error| error.to_string())
            }
            // Someone cancelled it.
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(error)) => Err(error.to_string()),
        };
        let _ = cx.update(|window, cx| {
            let note = match saved {
                Ok(()) => Notification::success("Saved the plan in a file"),
                Err(error) => Notification::error(error).title("The plan isn't saved"),
            };
            window.push_notification(note, cx);
        });
    });
    saving.detach();
}

/// What goes with the local copy when someone signs out.
pub fn lost(kept: &Rc<Vec<Kept>>) -> Option<AnyElement> {
    if kept.is_empty() {
        return None;
    }
    let text = match kept.len() {
        1 => "This plan is only on this computer, and goes too:",
        _ => "These plans are only on this computer, and go too:",
    };
    let rows = (0..kept.len()).map(|at| {
        let all = kept.clone();
        let save = Button::new(("save-plan", at))
            .link()
            .small()
            .label("Save to a file")
            .accessibility_label(format!("Save {} to a file", kept[at].name))
            .on_click(move |_, window, cx| {
                save(&all[at].name, all[at].bytes.clone(), window, cx);
            });
        h_flex()
            .gap_3()
            .justify_between()
            .child(cut_off("plan-name", kept[at].name.clone()))
            .child(save)
    });
    let rows: Vec<_> = rows.collect();
    let list = v_flex()
        .id("lost-plans")
        .max_h(px(200.))
        .overflow_y_scroll();
    let list = v_flex()
        .gap_1()
        .text_sm()
        .child(div().child(text))
        .child(list.children(rows));
    Some(list.into_any_element())
}
