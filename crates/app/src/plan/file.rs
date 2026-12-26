//! Saving a plan in a file, also one that Jirst can't read.

use std::{env, io, path::PathBuf, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, IntoElement, PathPromptOptions, Render, Role, SharedString,
    WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    plan::{Plan, PlanError, PlanState, Taken, from_file, read_file, to_file},
    site::SiteUrl,
    store::Store,
};

use super::{changes, count_of, name_of, sources};
use crate::{
    all_work::export::why_not_written,
    edit::many::{buttons, show_dialog},
    message::Notification,
    shell::Shell,
    theme::ActiveRoles,
    ui::name as cut_off,
};

const OPEN_TO_ALL: &str = "The file isn't encrypted, so anyone who has it can read the plan: its \
                           name, its scenarios and the new work items.";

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

/// Says that anyone can read the file, and then asks where to save it.
pub fn save(name: &str, bytes: Vec<u8>, window: &mut Window, cx: &mut App) {
    let send = Rc::new((name.to_string(), bytes));
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let send = send.clone();
        let buttons = DialogButtonProps::default().ok_text("Choose where");
        dialog
            .bg(cx.roles().menu)
            .entrance(DialogEntrance::None)
            .title("Save this plan to a file?")
            .description(OPEN_TO_ALL)
            .button_props(buttons)
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                // After the dialog gave the keyboard back.
                let send = send.clone();
                window.defer(cx, move |window, cx| {
                    write(&send.0, send.1.clone(), window, cx)
                });
                true
            })
    });
}

fn write(name: &str, bytes: Vec<u8>, window: &mut Window, cx: &mut App) {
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

/// The largest file that it reads. One with ten thousand changes is a few megabytes.
const LARGEST: u64 = 64 << 20;

/// What is in a file that someone chose, before it becomes a plan.
struct Preview {
    shell: WeakEntity<Shell>,
    taken: Taken,
    sources: Vec<String>,
}

impl Shell {
    /// Has someone choose the file of a plan, and shows what is in it.
    pub(super) fn open_plan_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let opening = cx.spawn_in(window, async move |this, cx| {
            let path = match asking.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            // Someone cancelled it.
            let Some(path) = path else { return };
            let read = cx.background_spawn(async move {
                let read = || match std::fs::metadata(&path)?.len() {
                    ..=LARGEST => std::fs::read(&path),
                    _ => Err(io::Error::other("This file is too large for a plan.")),
                };
                let bytes = read().map_err(|error| why_not_written(&error))?;
                read_file(&bytes).map_err(|it| it.to_string())
            });
            let read = read.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                if let Err(why) = read.and_then(|file| shell.preview_plan(file, window, cx)) {
                    let note = Notification::error(why).title("The plan can't be opened");
                    window.push_notification(note, cx);
                }
            });
        });
        opening.detach();
    }

    fn preview_plan(
        &mut self,
        file: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        const NOT_YET: &str = "Jirst is still reading the local copy. Try again in a moment.";
        let taken = {
            let store = self.copy.store.borrow();
            let area = self.board_area.read(cx);
            let store = store.as_ref().ok_or(super::CLOSING)?;
            let known = area.index_outside_plans().zip(area.names());
            let (index, names) = known.ok_or(NOT_YET)?;
            let site = &self.session().credentials.site;
            from_file(file, site, store, index, names).map_err(|it| it.to_string())?
        };
        let sources = taken.plan.sources.iter();
        let sources = sources.map(|it| sources::name(&self.copy, it)).collect();
        let shell = cx.weak_entity();
        let form = cx.new(|_| Preview {
            shell,
            taken,
            sources,
        });
        let title = "Open a plan from a file";
        show_dialog(title, "", &form, |_, _| false, Preview::send, window, cx);
        Ok(())
    }
}

impl Preview {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (shell, plan) = (self.shell.clone(), self.taken.plan.clone());
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.keep_plan(plan, window, cx));
        });
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let part = |name: &'static str, lines: Vec<String>| {
            let label = format!("{name}: {}", lines.join(", "));
            let lines = lines.into_iter().map(|it| div().child(it));
            v_flex()
                .id(name)
                .role(Role::Group)
                .aria_label(label)
                .test_support()
                .gap_0p5()
                .text_sm()
                .child(div().text_color(muted).child(name))
                .children(lines)
        };
        let plan = &self.taken.plan;
        let scenarios = plan.scenarios.iter().enumerate();
        let scenarios = scenarios.map(|(at, scenario)| {
            let count = changes(count_of(scenario));
            format!("{}: {count}", name_of(plan, at))
        });
        let sources = match self.sources.is_empty() {
            true => vec!["None of them is on this site".into()],
            false => self.sources.clone(),
        };
        let left_out = &self.taken.left_out;
        let left_out = (!left_out.is_empty()).then(|| {
            let part = part("Not on this site, so left out", left_out.clone());
            part.max_h(px(160.)).overflow_y_scroll()
        });
        let open = Button::new("take-plan")
            .label("Open plan")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(part("Name", vec![plan.name.clone()]))
            .child(part("Sources", sources))
            .child(part("Changes that aren't in Jira", scenarios.collect()))
            .children(left_out)
            .child(buttons(open))
    }
}
