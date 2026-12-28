//! The page with every plan, and what someone can do with one.

use chrono::{DateTime, Local, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, App, Context, IntoElement, Render, Role, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    facts::Named,
    plan::{Plan, PlanError, PlanState, fresh},
};

use super::{PlanScreen, changes, count_of, file, name, name::Ask, new};
use crate::{
    edit::{ask, comment::confirm},
    screens::Screen,
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::{Hint, name as cut_off, section},
    window_tabs::opens::*,
};

/// How long a plan stays in the trash. The core empties it.
const KEEPS: TimeDelta = TimeDelta::days(60);

type All = Vec<(String, Result<Plan, PlanError>)>;

pub struct PlansPage {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    all: All,
    /// The plans that Jira has.
    pub in_jira: Vec<Named>,
    _asking: Task<()>,
}

/// Does something with the main window, which can be busy with what is on it now.
pub(super) fn with_shell(
    shell: &WeakEntity<Shell>,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let shell = shell.clone();
    window.defer(cx, move |window, cx| {
        let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
    });
}

impl PlansPage {
    pub fn new(shell: &Shell, this: WeakEntity<Shell>, cx: &mut Context<Self>) -> PlansPage {
        let questions = shell.editing.questions.clone();
        let asking = ask(questions, |jira| jira.jira_plans(), cx);
        let asking = cx.spawn(async move |page, cx| {
            // Most sites have none, and without a connection there is nothing to copy either.
            let plans = asking.await.unwrap_or_default();
            let _ = page.update(cx, |page: &mut PlansPage, cx| {
                page.in_jira = plans;
                cx.notify();
            });
        });
        let mut page = PlansPage {
            shell: this,
            copy: shell.copy.clone(),
            all: Vec::new(),
            in_jira: Vec::new(),
            _asking: asking,
        };
        page.read(cx);
        page
    }

    /// Reads the plans again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.all = super::stored(&self.copy);
        let name = |it: &(String, Result<Plan, PlanError>)| {
            // Those that can't be read come last.
            let name = it.1.as_ref().map(|plan| plan.name.to_lowercase());
            (name.is_err(), name.unwrap_or_default())
        };
        self.all.sort_by_cached_key(name);
        cx.notify();
    }

    fn create_button(&self, cx: &mut Context<Self>) -> Button {
        let shell = self.shell.clone();
        Button::new("create-plan")
            .icon(IconName::Plus)
            .label("Create plan")
            .on_click(cx.listener(move |_, _, window, cx| {
                with_shell(&shell, new::create, window, cx);
            }))
    }

    fn file_button(&self, cx: &mut Context<Self>) -> Button {
        let shell = self.shell.clone();
        Button::new("open-plan-file")
            .label("Open a file")
            .on_click(cx.listener(move |_, _, window, cx| {
                with_shell(&shell, Shell::open_plan_file, window, cx);
            }))
    }

    fn copy_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if self.in_jira.is_empty() {
            return None;
        }
        let button = Button::new("copy-from-jira").label("Copy a plan from Jira");
        Some(button.on_click(cx.listener(|this, _, window, cx| {
            let plans = this.in_jira.clone();
            let ask = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                new::copy_from_jira(shell, plans, window, cx);
            };
            with_shell(&this.shell, ask, window, cx);
        })))
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let (id, plan) = &self.all[at];
        let roles = cx.roles();
        let muted = |text: String| {
            let line = div().text_sm().text_color(roles.text_muted);
            line.flex_shrink_0().child(text)
        };
        let row = h_flex()
            .id(SharedString::from(format!("plan-{id}")))
            .role(Role::ListItem)
            .test_support()
            .w_full()
            .h(px(40.))
            .gap_3()
            .border_b_1()
            .border_color(roles.line);
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                let save = {
                    let id = id.clone();
                    let button = Button::new(SharedString::from(format!("save-{id}")));
                    let button = button.small().label("Save to a file");
                    let why = error.to_string();
                    let button = button.accessibility_label(format!("Save to a file. {why}"));
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.save(&id, window, cx);
                    }))
                };
                let why = error.to_string();
                return row
                    .aria_label(format!("Can't be read. {why}"))
                    .child(div().flex_shrink_0().child("Can't be read"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(roles.text_muted)
                            .child(cut_off("why", why)),
                    )
                    .child(save)
                    .into_any_element();
            }
        };
        let title = SharedString::from(plan.name.clone());
        let about = match plan.state {
            PlanState::Active => {
                let count: usize = plan.scenarios.iter().map(count_of).sum();
                match count {
                    0 => String::new(),
                    count => format!("{} not in Jira", changes(count)),
                }
            }
            PlanState::Archived(since) => format!("Archived on {}", day(since)),
            PlanState::Trash(since) => format!("Goes for good on {}", day(since + KEEPS)),
        };
        let label = match about.is_empty() {
            true => title.to_string(),
            false => format!("{title}, {about}"),
        };
        let open = match plan.state {
            PlanState::Active => {
                let id = id.clone();
                Button::new(SharedString::from(format!("open-plan-{id}")))
                    .link()
                    .accessibility_label(format!("Open {title}"))
                    .min_w_0()
                    .child(cut_off("name", title))
                    .on_open(cx.listener(move |this, _, window, cx| {
                        let id = id.clone();
                        with_shell(
                            &this.shell,
                            move |shell, window, cx| shell.open_plan(&id, window, cx),
                            window,
                            cx,
                        );
                    }))
                    .into_any_element()
            }
            _ => cut_off("name", title),
        };
        let menu = more_button(plan, self.shell.clone(), None);
        row.aria_label(label)
            .child(div().flex_1().min_w_0().child(h_flex().child(open)))
            .child(muted(about))
            .child(menu)
            .into_any_element()
    }

    fn save(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = id.to_string();
        let save = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.save_plan_file(&id, window, cx);
        };
        with_shell(&self.shell, save, window, cx);
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = "A plan shows the work of several boards, spaces and filters over time. Try out \
                    other dates and another order in it, and save to Jira what you want to keep.";
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child("No plans yet"))
            .description(EmptyDescription::new().child(text));
        let buttons = h_flex().justify_center().gap_2();
        let buttons = buttons.child(self.create_button(cx));
        let buttons = buttons.children(self.copy_button(cx));
        let content = EmptyContent::new().child(buttons.child(self.file_button(cx)));
        div()
            .id("no-plans")
            .role(Role::Status)
            .aria_label("No plans yet")
            .aria_description(text)
            .test_support()
            .size_full()
            .child(Empty::new().header(header).content(content))
            .into_any_element()
    }
}

fn day(at: DateTime<Utc>) -> String {
    crate::panel::day_text(at.with_timezone(&Local).date_naive())
}

impl Render for PlansPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = v_flex()
            .id("plans-page")
            .size_full()
            .bg(cx.roles().page)
            .overflow_y_scroll();
        if self.all.is_empty() {
            return page.child(self.nothing(cx));
        }
        let state = |it: &(String, Result<Plan, PlanError>)| match &it.1 {
            Ok(plan) if matches!(plan.state, PlanState::Archived(_)) => 1,
            Ok(plan) if matches!(plan.state, PlanState::Trash(_)) => 2,
            _ => 0,
        };
        let groups = ["", "Archived", "Trash"].into_iter().enumerate();
        let groups = groups.filter_map(|(group, title)| {
            let rows = (0..self.all.len()).filter(|at| state(&self.all[*at]) == group);
            let rows: Vec<usize> = rows.collect();
            if rows.is_empty() {
                return None;
            }
            let label = if title.is_empty() { "Plans" } else { title };
            let head = (!title.is_empty()).then(|| section(title, cx).pt_6().pb_1());
            let rows: Vec<AnyElement> = rows.into_iter().map(|at| self.row(at, cx)).collect();
            let list = v_flex()
                .id(label)
                .role(Role::List)
                .aria_label(label)
                .test_support();
            Some(v_flex().children(head).child(list.children(rows)))
        });
        let groups: Vec<_> = groups.collect();
        let only_you = div()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child("Only you see your plans. They are on this computer.");
        let bar = h_flex()
            .flex_wrap()
            .gap_2()
            .pb_2()
            .child(only_you)
            .child(div().flex_1())
            .children(self.copy_button(cx))
            .child(self.file_button(cx))
            .child(self.create_button(cx));
        page.child(
            v_flex()
                .w_full()
                .max_w(px(960.))
                .px_4()
                .pb_4()
                .child(bar)
                .children(groups),
        )
    }
}

/// What someone can do with a plan as a whole.
pub(super) fn more_button(
    plan: &Plan,
    shell: WeakEntity<Shell>,
    // The plan that is open, which has its settings here too.
    screen: Option<WeakEntity<PlanScreen>>,
) -> impl IntoElement + use<> {
    let (id, title, state) = (plan.id.clone(), plan.name.clone(), plan.state);
    Button::new(SharedString::from(format!("more-plan-{id}")))
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .accessibility_label(format!("More actions for {title}"))
        .hint("More actions")
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            type Act = fn(&mut Shell, &str, &mut Window, &mut Context<Shell>);
            let entry = |menu: PopupMenu, label: &'static str, act: Act| {
                let (id, shell) = (id.clone(), shell.clone());
                let line = PopupMenuItem::new(label);
                menu.item(line.on_click(move |_, window, cx| {
                    let id = id.clone();
                    let act =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            act(shell, &id, window, cx);
                        };
                    with_shell(&shell, act, window, cx);
                }))
            };
            let archive: Act = |shell, id, window, cx| {
                shell.set_plan_state(id, PlanState::Archived(Utc::now()), window, cx);
            };
            let trash: Act = |shell, id, window, cx| {
                shell.set_plan_state(id, PlanState::Trash(Utc::now()), window, cx);
            };
            let restore: Act = |shell, id, window, cx| {
                shell.set_plan_state(id, PlanState::Active, window, cx);
            };
            let file: Act = |shell, id, window, cx| shell.save_plan_file(id, window, cx);
            let menu = match screen.clone() {
                Some(screen) => {
                    let line = PopupMenuItem::new("Plan settings");
                    menu.item(line.on_click(move |_, window, cx| {
                        let _ = screen.update(cx, |_, cx| {
                            cx.defer_in(window, |this, window, cx| this.open_settings(window, cx));
                        });
                    }))
                }
                None => menu,
            };
            match state {
                PlanState::Active => {
                    let menu = entry(menu, "Rename", Shell::rename_plan);
                    let menu = entry(menu, "Duplicate", Shell::duplicate_plan);
                    let menu = entry(menu, "Save to a file", file).separator();
                    let menu = entry(menu, "Archive", archive);
                    entry(menu, "Move to trash", trash)
                }
                PlanState::Archived(_) => {
                    let menu = entry(menu, "Restore", restore);
                    let menu = entry(menu, "Save to a file", file).separator();
                    entry(menu, "Move to trash", trash)
                }
                PlanState::Trash(_) => {
                    let menu = entry(menu, "Restore", restore).separator();
                    entry(menu, "Delete now", Shell::delete_plan_now)
                }
            }
        })
}

impl Shell {
    fn plan(&self, id: &str) -> Option<Plan> {
        let mut all = super::stored(&self.copy).into_iter();
        all.find(|(it, _)| it == id)?.1.ok()
    }

    /// Shows what changed about the plans themselves.
    pub(super) fn plans_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.screens.plans_page() {
            page.update(cx, |page, cx| page.read(cx));
        }
        for plan in self.screens.plans() {
            plan.update(cx, |plan, cx| plan.news(cx));
        }
        cx.notify();
    }

    /// Changes a plan apart from its scenarios. A message says why it didn't work.
    fn set_plan(&mut self, id: &str, act: impl FnOnce(&mut Plan), cx: &mut Context<Self>) -> bool {
        let done = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.change_plan(id, act).map_err(|it| it.to_string()),
            None => Err(super::CLOSING.into()),
        };
        self.plans_changed(cx);
        match done {
            Ok(()) => true,
            Err(why) => {
                self.say(why, cx);
                false
            }
        }
    }

    fn set_plan_state(
        &mut self,
        id: &str,
        state: PlanState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.set_plan(id, |plan| plan.state = state, cx) && state != PlanState::Active {
            self.leave_plan(id, window, cx);
        }
    }

    /// A plan that isn't in use any more doesn't stay open.
    fn leave_plan(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.screens.here.as_ref().map(|it| &it.screen);
        if matches!(here, Some(Screen::Plan { id: open }) if open == id) {
            self.go(Screen::Plans, window, cx);
        }
        self.screens.forget_plan(id);
    }

    fn rename_plan(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.plan(id) else { return };
        let (shell, id) = (cx.weak_entity(), id.to_string());
        let about = Ask {
            title: "Rename plan".into(),
            text: SharedString::default(),
            button: "Rename",
            now: plan.name,
            must_be: None,
        };
        let send = move |name: String, _: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                shell.set_plan(&id, |plan| plan.name = name, cx);
            });
        };
        name::ask(about, send, window, cx);
    }

    fn duplicate_plan(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut plan) = self.plan(id) else {
            return;
        };
        let ids = fresh(&mut plan);
        plan.name = format!("Copy of {}", plan.name);
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            // The views that someone saved go along.
            let setting = |id: &str| format!("app.views.plan.{id}");
            if let Ok(Some(mut views)) = store.setting(&setting(id)) {
                for (was, id) in &ids {
                    views = views.replace(&was.to_string(), &id.to_string());
                }
                let _ = store.set_setting(&setting(&plan.id), &views);
            }
        }
        self.keep_plan(plan, window, cx);
    }

    /// Saves a new plan and opens it. `false` when that didn't work.
    pub(super) fn keep_plan(
        &mut self,
        plan: Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.add_plan(&plan).map_err(|it| it.to_string()),
            None => Err(super::CLOSING.into()),
        };
        if let Err(why) = saved {
            self.say(why, cx);
            return false;
        }
        self.plans_changed(cx);
        self.open_plan(&plan.id, window, cx);
        true
    }

    fn save_plan_file(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let site = self.session().credentials.site.clone();
        let found = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|store| {
                let all = store.plans().ok()?;
                let (_, plan) = all.into_iter().find(|(it, _)| it == id)?;
                let name = match &plan {
                    Ok(plan) => plan.name.clone(),
                    Err(_) => file::UNREADABLE.into(),
                };
                Some((name, file::bytes(store, id, &plan, &site)?))
            })
        };
        if let Some((name, bytes)) = found {
            file::save(&name, bytes, window, cx);
        }
    }

    fn delete_plan_now(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.plan(id) else { return };
        let (shell, id) = (cx.weak_entity(), id.to_string());
        let delete = move |window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                if let Some(store) = shell.copy.store.borrow_mut().as_mut()
                    && let Err(error) = store.delete_plan(&id)
                {
                    shell.say(error.to_string(), cx);
                }
                shell.leave_plan(&id, window, cx);
                shell.plans_changed(cx);
            });
        };
        // Nobody could type that.
        if plan.name.trim().is_empty() {
            let title = "Delete this plan for good?";
            return confirm(title, ("Delete", "Cancel"), delete, window, cx);
        }
        let about = Ask {
            title: format!("Delete {} for good?", plan.name).into(),
            text: "Its scenarios and everything that isn't in Jira go with it. Type the name of \
                   the plan to delete it."
                .into(),
            button: "Delete",
            now: String::new(),
            must_be: Some(plan.name),
        };
        name::ask(about, move |_, window, cx| delete(window, cx), window, cx);
    }
}
