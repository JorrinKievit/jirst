//! The versions of every space in a plan, and releases over several spaces.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Focusable, FontWeight, IntoElement, Pixels, Render,
    Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::ListEvent,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    model::RefKind,
    plan::{CrossRelease, Plan, PlanVersion, spaces, versions},
};
use serde_json::Value;

use super::{
    PlanScreen,
    new::{label, trouble},
    page::with_shell,
    sources::{self, Choices},
};
use crate::{
    board::BoardArea,
    edit::many::{buttons, show_dialog},
    fields::choice::Pick,
    releases::{OFFLINE, Version, date, progress, progress_text},
    screens::Screen,
    shell::Shell,
    space::summary::quiet,
    theme::ActiveRoles,
    ui::{name, wrong},
};

pub const READY: bool = true;

/// The name of a version that isn't in the list, such as an archived one.
fn name_of(id: &str, area: &Entity<BoardArea>, cx: &App) -> SharedString {
    let version = area
        .read(cx)
        .names()
        .and_then(|it| it.thing(RefKind::Version, id));
    version.map_or("A version that is gone".into(), |it| {
        it.0.to_string().into()
    })
}

const AT_ONCE: &str = "Creating or editing a version changes Jira at once. Leaving one out only \
                       changes this plan.";
/// With less room than this, the dates are below the name.
const WIDE: Pixels = px(760.);
const OURS: &str = "Jira doesn't know these. They stay in this plan, on this computer.";

pub struct ReleasesPage {
    plan: WeakEntity<PlanScreen>,
    scroll: ScrollHandle,
    width: Rc<Cell<Pixels>>,
    _listening: Subscription,
}

/// A version with the names that go with it.
struct Shown {
    version: PlanVersion,
    name: SharedString,
    space: SharedString,
}

/// What the form is about: the place of a release in the plan, or a new one.
struct CrossForm {
    plan: WeakEntity<PlanScreen>,
    at: Option<usize>,
    name: Entity<InputState>,
    versions: Choices,
    /// What is wrong with the name, and with the versions.
    problems: [Option<&'static str>; 2],
    _changing: [Subscription; 2],
}

impl PlanScreen {
    /// Every version of the spaces in the plan. None while it can't be shown.
    fn versions(&self, cx: &App) -> Vec<Shown> {
        let area = self.area.read(cx);
        let (Some(plan), Some(opened), Some(names)) = (&self.plan, &self.opened, area.names())
        else {
            return Vec::new();
        };
        let today = Utc::now().with_timezone(&names.zone()).date_naive();
        let of = spaces(plan, opened, names);
        let named = |kind, id: &str| {
            let thing = names.thing(kind, id);
            thing.map_or(SharedString::default(), |it| it.0.to_string().into())
        };
        let all = versions(plan, opened, &of, names, today).into_iter();
        all.map(|version| Shown {
            name: named(RefKind::Version, &version.id),
            space: named(RefKind::Space, &version.space),
            version,
        })
        .collect()
    }

    /// Asks for the name and versions of a release over several spaces.
    fn ask_release(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let now = at
            .and_then(|at| self.plan.as_ref()?.releases.get(at))
            .cloned();
        let (title, chosen) = match &now {
            Some(now) => (format!("Edit {}", now.name), now.versions.clone()),
            None => ("Create cross-space release".into(), Vec::new()),
        };
        let picks = self.versions(cx).into_iter().map(|it| {
            let mut pick = Pick::new(it.version.id, it.name, Value::Null);
            pick.detail = Some(it.space);
            pick
        });
        let mut picks: Vec<Pick> = picks.collect();
        // The list of the plan has no archived ones.
        for id in &chosen {
            if picks.iter().all(|it| *it.id != **id) {
                picks.push(Pick::new(
                    id.clone(),
                    name_of(id, &self.area, cx),
                    Value::Null,
                ));
            }
        }
        let list = sources::several(picks, &chosen, window, cx);
        let plan = cx.weak_entity();
        let was = now.map(|it| it.name).unwrap_or_default();
        let form = cx.new(|cx: &mut Context<CrossForm>| {
            let name = cx.new(|cx| InputState::new(window, cx).default_value(was.clone()));
            let typing = cx.subscribe(&name, |this: &mut CrossForm, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.problems[0] = None;
                    cx.notify();
                }
            });
            let choosing = cx.subscribe(&list, |this: &mut CrossForm, _, event, cx| {
                if matches!(event, ListEvent::Confirm(_)) {
                    this.problems[1] = None;
                    cx.notify();
                }
            });
            CrossForm {
                plan,
                at,
                name,
                versions: list,
                problems: [None; 2],
                _changing: [typing, choosing],
            }
        });
        let is_changed = move |form: &CrossForm, cx: &App| {
            form.name.read(cx).value().trim() != was || sources::ids(&form.versions, cx) != chosen
        };
        let lose = "Discard these changes?";
        show_dialog(title, lose, &form, is_changed, CrossForm::send, window, cx);
        let first = form.read(cx).name.focus_handle(cx);
        first.focus(window, cx);
    }
}

impl CrossForm {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        let versions = sources::ids(&self.versions, cx);
        self.problems = [
            name.is_empty().then_some("Fill this in"),
            versions.is_empty().then_some("Choose at least one"),
        ];
        cx.notify();
        match self.problems {
            [Some(_), _] => return self.name.focus_handle(cx).focus(window, cx),
            [_, Some(_)] => return self.versions.focus_handle(cx).focus(window, cx),
            _ => {}
        }
        let new = CrossRelease { name, versions };
        let at = self.at;
        let _ = self.plan.update(cx, |plan, cx| {
            plan.set(
                |plan| match at.and_then(|at| plan.releases.get_mut(at)) {
                    Some(old) => *old = new,
                    None => plan.releases.push(new),
                },
                cx,
            );
        });
        window.close_dialog(cx);
    }
}

impl Render for CrossForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.name.focus_handle(cx).is_focused(window);
        let input = Input::new(&self.name).id("release-name").aria_label("Name");
        let [of_name, of_versions] = self.problems;
        let input = match of_name {
            Some(_) => wrong(input, is_focused, cx).into_any_element(),
            None => input.into_any_element(),
        };
        let send = Button::new("save-release")
            .label(if self.at.is_some() { "Save" } else { "Create" })
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let muted = div().text_sm().text_color(cx.roles().text_muted);
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Name"))
                    .child(input)
                    .children(of_name.map(|it| trouble("name-problem", it.into(), cx))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Versions"))
                    .child(sources::field(&self.versions, "Search versions", cx))
                    .children(of_versions.map(|it| trouble("versions-problem", it.into(), cx))),
            )
            .child(muted.child("It stays in this plan. Jira doesn't get it."))
            .child(buttons(send))
    }
}

impl ReleasesPage {
    pub fn new(this: WeakEntity<PlanScreen>, cx: &mut Context<PlanScreen>) -> Entity<ReleasesPage> {
        let screen = cx.entity();
        cx.new(|cx| ReleasesPage {
            plan: this,
            scroll: ScrollHandle::new(),
            // Until the first frame is there.
            width: Rc::new(Cell::new(WIDE)),
            _listening: cx.observe(&screen, |_, _, cx| cx.notify()),
        })
    }

    /// Does something with the plan, which draws this and so is busy now.
    fn tell(
        &self,
        act: impl FnOnce(&mut PlanScreen, &mut Window, &mut Context<PlanScreen>) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let plan = self.plan.clone();
        window.defer(cx, move |window, cx| {
            let _ = plan.update(cx, |plan, cx| act(plan, window, cx));
        });
    }

    /// "Create version", for one space or with a choice.
    fn create(&self, shell: &Entity<Shell>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let screen = self.plan.upgrade()?;
        let screen = screen.read(cx);
        let (plan, opened) = (screen.plan.as_ref()?, screen.opened.as_ref()?);
        let names = screen.area.read(cx).names()?;
        let shell_now = shell.read(cx);
        let of = spaces(plan, opened, names).into_iter();
        // Business spaces have none.
        let of = of.filter(|id| {
            let space = shell_now.space(id);
            let is_business = space.is_none_or(|it| it.json["projectTypeKey"] == "business");
            !is_business && shell_now.may_in(id).versions
        });
        let of: Vec<(String, String)> = of
            .filter_map(|id| Some((shell_now.space(&id)?.name.clone(), id)))
            .collect();
        if of.is_empty() {
            return None;
        }
        let is_offline = shell_now.is_offline();
        let shell = shell.downgrade();
        let button = Button::new("create-plan-version")
            .small()
            .icon(IconName::Plus)
            .label("Create version")
            .disabled(is_offline)
            .when(is_offline, |it| it.tooltip(OFFLINE));
        if let [(_, id)] = &of[..] {
            let id = id.clone();
            let button = button.on_click(move |_, window, cx| {
                let id = id.clone();
                let ask = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.create_version(&id, window, cx);
                };
                with_shell(&shell, ask, window, cx);
            });
            return Some(button.into_any_element());
        }
        let button = button.dropdown_caret(true);
        let menu = button.dropdown_menu(move |menu: PopupMenu, _, _| {
            of.iter().fold(menu, |menu, (name, id)| {
                let (shell, id) = (shell.clone(), id.clone());
                let line = PopupMenuItem::new(name.clone());
                menu.item(line.on_click(move |_, window, cx| {
                    let id = id.clone();
                    let ask =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.create_version(&id, window, cx);
                        };
                    with_shell(&shell, ask, window, cx);
                }))
            })
        });
        Some(menu.into_any_element())
    }

    fn row(
        &self,
        shown: &Shown,
        in_jira: Option<Version>,
        shell: &Entity<Shell>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let it = &shown.version;
        let id = it.id.clone();
        let state = match (it.is_left_out, it.is_released) {
            (true, _) => "Left out of the plan",
            (_, true) => "Released",
            _ => "Unreleased",
        };
        let late = match (it.is_overdue, it.too_late.len()) {
            _ if it.is_left_out => None,
            (true, _) => Some("Overdue".to_string()),
            (_, 0) => None,
            (_, 1) => Some("1 work item ends later".into()),
            (_, count) => Some(format!("{count} work items end later")),
        };
        let dates = dates_of(it.start, it.release);
        let words = progress_text(it.counts);
        let label = [
            shown.name.to_string(),
            shown.space.to_string(),
            state.into(),
            dates.clone(),
            words.clone(),
            late.clone().unwrap_or_default(),
        ];
        let label: Vec<_> = label.into_iter().filter(|it| !it.is_empty()).collect();
        let open = {
            let to = Screen::Releases {
                space: it.space.clone(),
                board: None,
                version: Some(id.clone()),
            };
            let shell = shell.downgrade();
            Button::new(SharedString::from(format!("open-version-{id}")))
                .link()
                .min_w_0()
                .max_w_full()
                .accessibility_label(format!("Open {}", shown.name))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(name("version-name", shown.name.clone())),
                )
                .on_click(move |_, window, cx| {
                    let to = to.clone();
                    let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<_>| {
                        shell.go(to, window, cx);
                    };
                    with_shell(&shell, go, window, cx);
                })
        };
        let too_late = it.too_late.clone();
        let late = late.map(|text| {
            let icon = Icon::new(IconName::TriangleAlert).size_3();
            let line = h_flex()
                .gap_1()
                .text_xs()
                .text_color(roles.danger)
                .child(icon)
                .child(text.clone());
            match it.is_overdue || too_late.is_empty() {
                true => line.into_any_element(),
                false => Button::new(SharedString::from(format!("late-in-{id}")))
                    .link()
                    .xsmall()
                    .accessibility_label(format!("{text}. Show on the timeline"))
                    .child(line)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let items = too_late.clone();
                        let show =
                            move |plan: &mut PlanScreen,
                                  window: &mut Window,
                                  cx: &mut Context<PlanScreen>| {
                                plan.show_on_timeline(&items, window, cx);
                            };
                        this.tell(show, window, cx);
                    }))
                    .into_any_element(),
            }
        });
        let edit = in_jira.and_then(|version| {
            let shell_now = shell.read(cx);
            let may = shell_now.may_in(&version.space).versions;
            may.then(|| {
                let (is_offline, shell) = (shell_now.is_offline(), shell.downgrade());
                Button::new(SharedString::from(format!("edit-version-{id}")))
                    .ghost()
                    .small()
                    .label("Edit")
                    .accessibility_label(format!("Edit {}", shown.name))
                    .disabled(is_offline)
                    .when(is_offline, |it| it.tooltip(OFFLINE))
                    .on_click(move |_, window, cx| {
                        let version = version.clone();
                        let edit =
                            move |shell: &mut Shell, window: &mut Window, cx: &mut Context<_>| {
                                shell.edit_version(&version, window, cx);
                            };
                        with_shell(&shell, edit, window, cx);
                    })
            })
        });
        let is_out = it.is_left_out;
        let leave = Button::new(SharedString::from(format!("leave-out-{id}")))
            .ghost()
            .small()
            .label(if is_out { "Put back" } else { "Leave out" })
            .accessibility_label(match is_out {
                true => format!("Put the work of {} back in the plan", shown.name),
                false => format!("Leave the work of {} out of the plan", shown.name),
            })
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, window, cx| {
                    let id = id.clone();
                    let act = move |plan: &mut PlanScreen,
                                    _: &mut Window,
                                    cx: &mut Context<PlanScreen>| {
                        plan.set(
                            |plan| {
                                let all = &mut plan.leave_out.versions;
                                all.retain(|it| *it != id);
                                if !is_out {
                                    all.push(id);
                                }
                            },
                            cx,
                        );
                    };
                    this.tell(act, window, cx);
                }
            }));
        let is_wide = self.width.get() >= WIDE;
        let when = v_flex().items_start().child(dates).children(late);
        let (beside, below) = match is_wide {
            true => (Some(when), None),
            false => (None, Some(when)),
        };
        let muted = |text: SharedString| {
            let line = div().text_xs().text_color(roles.text_muted);
            line.child(text)
        };
        line(cx)
            .id(SharedString::from(format!("version-row-{id}")))
            .role(Role::Row)
            .aria_label(label.join(", "))
            .test_support()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(120.))
                    .items_start()
                    .when(is_out, |it| it.text_color(roles.text_muted))
                    .child(open)
                    // The state first, because a long name of a space is cut off.
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(name("version-space", format!("{state}, {}", shown.space))),
                    )
                    .children(below.map(|it| it.text_xs())),
            )
            .child(
                v_flex()
                    .w(px(if is_wide { 200. } else { 170. }))
                    .flex_shrink_0()
                    .gap_1()
                    .when(!is_out, |cell| {
                        let bar = progress(format!("plan-progress-{id}"), it.counts, cx);
                        cell.child(bar).child(muted(words.into()))
                    }),
            )
            .children(beside.map(|it| it.w(px(210.)).flex_shrink_0()))
            .child(
                h_flex()
                    .w(px(150.))
                    .flex_shrink_0()
                    .justify_end()
                    .children(edit)
                    .child(leave),
            )
            .into_any_element()
    }

    fn cross_row(
        &self,
        at: usize,
        release: &CrossRelease,
        dates: String,
        named: &HashMap<String, SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let of = release.versions.iter();
        let of = of.map(|id| named.get(id).cloned().unwrap_or_default());
        let of = of.collect::<Vec<SharedString>>().join(", ");
        let title = release.name.clone();
        let edit = Button::new(("edit-release", at))
            .ghost()
            .small()
            .label("Edit")
            .accessibility_label(format!("Edit {title}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let ask = move |plan: &mut PlanScreen,
                                window: &mut Window,
                                cx: &mut Context<PlanScreen>| {
                    plan.ask_release(Some(at), window, cx);
                };
                this.tell(ask, window, cx);
            }));
        let remove = Button::new(("remove-release", at))
            .ghost()
            .small()
            .label("Remove")
            .accessibility_label(format!("Remove {title}. You can undo this."))
            .on_click(cx.listener({
                let release = release.clone();
                move |this, _, window, cx| {
                    let release = release.clone();
                    let act = move |plan: &mut PlanScreen,
                                    _: &mut Window,
                                    cx: &mut Context<PlanScreen>| {
                        let drop_one = |plan: &mut Plan| {
                            let at = plan.releases.iter().position(|it| *it == release);
                            at.map(|at| plan.releases.remove(at));
                        };
                        plan.set(drop_one, cx);
                    };
                    this.tell(act, window, cx);
                }
            }));
        line(cx)
            .id(("cross-release", at))
            .role(Role::Row)
            .aria_label(format!("{title}, {dates}, {of}"))
            .test_support()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(120.))
                    .child(name("release-name", title))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.roles().text_muted)
                            .child(name("versions-of-it", of)),
                    ),
            )
            .child(div().w(px(210.)).flex_shrink_0().child(dates))
            .child(
                h_flex()
                    .w(px(150.))
                    .flex_shrink_0()
                    .justify_end()
                    .child(edit)
                    .child(remove),
            )
            .into_any_element()
    }
}

/// Such as "3 Jan 2027 to 12 Feb 2027".
fn dates_of(start: Option<chrono::NaiveDate>, end: Option<chrono::NaiveDate>) -> String {
    match (start, end) {
        (Some(start), Some(end)) => format!("{} to {}", date(start), date(end)),
        (Some(start), None) => format!("From {}", date(start)),
        (None, Some(end)) => date(end),
        (None, None) => "No dates".into(),
    }
}

fn line(cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .min_h(px(48.))
        .gap_3()
        .px_1()
        .py_1()
        .border_b_1()
        .border_color(cx.roles().line)
        .text_sm()
}

/// The name of a list, what to know about it, and its button.
fn head(
    id: &'static str,
    title: &'static str,
    about: &'static str,
    button: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .items_end()
        .gap_4()
        .pb_2()
        .child(
            v_flex()
                .id(id)
                .role(Role::Heading)
                .aria_label(title)
                .aria_description(about)
                .test_support()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(about),
                ),
        )
        .children(button)
}

impl Render for ReleasesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.plan.upgrade();
        let shell = screen.as_ref().and_then(|it| it.read(cx).shell.upgrade());
        let Some((screen, shell)) = screen.zip(shell) else {
            return div().into_any_element();
        };
        let (all, releases) = {
            let screen = screen.read(cx);
            let names = screen.area.read(cx).names();
            let releases = screen.plan.iter().flat_map(|it| &it.releases);
            let releases = releases.map(|it| {
                let dates = names.map_or((None, None), |names| it.dates(names));
                (it.clone(), dates_of(dates.0, dates.1))
            });
            (screen.versions(cx), releases.collect::<Vec<_>>())
        };
        // As Jira has them, for the form.
        let mut in_jira: HashMap<String, Version> = HashMap::new();
        let mut last = "";
        for shown in &all {
            if shown.version.space != last {
                last = &shown.version.space;
                let its = shell.read(cx).versions(last, cx).into_iter();
                in_jira.extend(its.map(|it| (it.id.clone(), it)));
            }
        }
        let named = all.iter().map(|it| {
            let name = format!("{} ({})", it.name, it.space);
            (it.version.id.clone(), name.into())
        });
        let mut named: HashMap<String, SharedString> = named.collect();
        let area = &screen.read(cx).area;
        for id in releases.iter().flat_map(|it| &it.0.versions) {
            let name = named.entry(id.clone());
            name.or_insert_with(|| name_of(id, area, cx));
        }
        let crossed = releases.iter().enumerate();
        let crossed: Vec<_> = crossed
            .map(|(at, (it, dates))| self.cross_row(at, it, dates.clone(), &named, cx))
            .collect();
        // ponytail: every version is drawn. Put them in a virtual list when a plan has hundreds.
        let rows: Vec<_> = all
            .iter()
            .map(|it| self.row(it, in_jira.remove(&it.version.id), &shell, cx))
            .collect();
        let create = self.create(&shell, cx);
        let together = Button::new("create-release")
            .small()
            .icon(IconName::Plus)
            .label("Create cross-space release")
            .disabled(all.is_empty())
            .when(all.is_empty(), |it| it.tooltip("It needs a version"))
            .on_click(cx.listener(|this, _, window, cx| {
                let ask =
                    |plan: &mut PlanScreen, window: &mut Window, cx: &mut Context<PlanScreen>| {
                        plan.ask_release(None, window, cx);
                    };
                this.tell(ask, window, cx);
            }));
        let table = |label: &'static str, rows: Vec<AnyElement>| {
            let table = v_flex().id(label).role(Role::Table).aria_label(label);
            table.children(rows).test_support()
        };
        let (no_versions, none_together) = (rows.is_empty(), crossed.is_empty());
        let together = Some(together.into_any_element());
        let content = v_flex()
            .px_4()
            .pt_2()
            .pb_4()
            .gap_8()
            .child(
                v_flex()
                    .child(head("versions-head", "Versions", AT_ONCE, create, cx))
                    .child(table("Versions", rows))
                    .when(no_versions, |it| {
                        it.child(quiet("The spaces of this plan have no versions", cx))
                    }),
            )
            .child(
                v_flex()
                    .child(head(
                        "crossed-head",
                        "Cross-space releases",
                        OURS,
                        together,
                        cx,
                    ))
                    .child(table("Cross-space releases", crossed))
                    .when(none_together, |it| {
                        it.child(quiet(
                            "No cross-space releases yet. Use one for versions that go out together.",
                            cx,
                        ))
                    }),
            );
        let (width, this) = (self.width.clone(), cx.weak_entity());
        div()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(
                div()
                    .id("plan-releases")
                    .aria_label("Releases")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content)
                    .test_support(),
            )
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }
}
