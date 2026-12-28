//! The versions of every space in a plan, and releases over several spaces.

use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};

use chrono::{NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, Pixels, Render, Role, ScrollHandle, ScrollStrategy, SharedString, Size,
    Subscription, WeakEntity, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        Disableable, Icon, Sizable, VirtualListScrollHandle, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::ListEvent,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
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
    releases::{OFFLINE, date, progress, progress_text, row_after, still_at},
    screens::Screen,
    shell::Shell,
    shortcuts::LIST,
    space::summary::quiet,
    theme::ActiveRoles,
    ui::{follows_focus, name, stay_in_view, wrong},
    window_tabs::opens::*,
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
/// With less room than this, the columns are as narrow as they can be.
const SMALL: Pixels = px(540.);
/// The name of a list and the line about it.
const HEAD: Pixels = px(53.);
const OURS: &str = "Jira doesn't know these. They stay in this plan, on this computer.";

pub struct ReleasesPage {
    plan: WeakEntity<PlanScreen>,
    kept: Option<Kept>,
    /// The plan has news.
    is_stale: bool,
    /// The version that the keyboard is on. Tab goes only through the buttons of that one.
    cursor: usize,
    /// Someone put the cursor there. Only then the list goes along with that version.
    is_pointed: bool,
    /// The name in that row.
    pub(super) row_focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    /// Of both lists together, when they don't fit.
    page_scroll: ScrollHandle,
    page: Rc<Cell<Size<Pixels>>>,
    _listening: Subscription,
}

/// What the page shows. It takes all work of the plan to make, so not every frame does.
struct Kept {
    day: Option<NaiveDate>,
    spaces: Vec<String>,
    versions: Rc<Vec<Shown>>,
    crossed: Rc<Vec<Crossed>>,
}

struct Crossed {
    release: CrossRelease,
    dates: String,
    /// The names of its versions.
    of: String,
}

/// The versions someone may change in Jira, by space.
struct May {
    spaces: HashMap<String, bool>,
    is_offline: bool,
}

/// A version with the names that go with it.
struct Shown {
    version: PlanVersion,
    name: SharedString,
    space: SharedString,
}

impl Shown {
    /// What is wrong with its release date.
    fn late(&self) -> Option<String> {
        let it = &self.version;
        match (it.is_overdue, it.too_late.len()) {
            _ if it.is_left_out => None,
            (true, _) => Some("Overdue".to_string()),
            (_, 0) => None,
            (_, 1) => Some("1 work item ends later".into()),
            (_, count) => Some(format!("{count} work items end later")),
        }
    }

    /// How high its row is. The list has to know before it draws.
    fn height(&self, is_wide: bool) -> Pixels {
        let it = &self.version;
        let is_late = !it.is_left_out && (it.is_overdue || !it.too_late.is_empty());
        match (is_wide, is_late) {
            (true, _) => px(48.),
            (false, false) => px(64.),
            (false, true) => px(80.),
        }
    }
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
        self.versions_of(&self.version_spaces(cx), cx)
    }

    fn version_spaces(&self, cx: &App) -> Vec<String> {
        let names = self.area.read(cx).names();
        match (&self.plan, &self.opened, names) {
            (Some(plan), Some(opened), Some(names)) => spaces(plan, opened, names),
            _ => Vec::new(),
        }
    }

    /// The day it is for this person.
    fn day(&self, cx: &App) -> Option<NaiveDate> {
        let names = self.area.read(cx).names()?;
        Some(Utc::now().with_timezone(&names.zone()).date_naive())
    }

    fn versions_of(&self, of: &[String], cx: &App) -> Vec<Shown> {
        let area = self.area.read(cx);
        let (Some(plan), Some(opened), Some(names)) = (&self.plan, &self.opened, area.names())
        else {
            return Vec::new();
        };
        let Some(today) = self.day(cx) else {
            return Vec::new();
        };
        let named = |kind, id: &str| {
            let thing = names.thing(kind, id);
            thing.map_or(SharedString::default(), |it| it.0.to_string().into())
        };
        let all = versions(plan, opened, of, names, today).into_iter();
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
            kept: None,
            is_stale: true,
            cursor: 0,
            is_pointed: false,
            row_focus: cx.focus_handle(),
            scroll: VirtualListScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            // Until the first frame is there.
            page: Rc::new(Cell::new(size(WIDE, WIDE))),
            _listening: cx.observe(&screen, |this: &mut ReleasesPage, _, cx| {
                this.is_stale = true;
                cx.notify();
            }),
        })
    }

    /// Works out again what shows, when the plan has news or it is another day.
    fn keep(&mut self, screen: &Entity<PlanScreen>, cx: &App) {
        let screen = screen.read(cx);
        let day = screen.day(cx);
        let is_today = self.kept.as_ref().is_some_and(|kept| kept.day == day);
        if is_today && !self.is_stale {
            return;
        }
        self.is_stale = false;
        let spaces = screen.version_spaces(cx);
        let versions = screen.versions_of(&spaces, cx);
        let releases = screen.plan.iter().flat_map(|it| &it.releases);
        let crossed = releases.map(|release| {
            let names = screen.area.read(cx).names();
            let dates = names.map_or((None, None), |names| release.dates(names));
            let of = release.versions.iter().map(|id| {
                let version = versions.iter().find(|it| it.version.id == *id);
                version.map_or_else(
                    || name_of(id, &screen.area, cx).to_string(),
                    |it| format!("{} ({})", it.name, it.space),
                )
            });
            Crossed {
                release: release.clone(),
                dates: dates_of(dates.0, dates.1),
                of: of.collect::<Vec<_>>().join(", "),
            }
        });
        let crossed = Rc::new(crossed.collect());
        let was = self.kept.as_ref().filter(|_| self.is_pointed);
        let was = was.and_then(|it| Some(it.versions.get(self.cursor)?.version.id.clone()));
        let id = |row: usize| &versions[row].version.id;
        let now = still_at(self.cursor, was, versions.len(), id);
        if now != self.cursor {
            self.cursor = now;
            self.scroll.scroll_to_item(now, ScrollStrategy::Nearest);
        }
        self.kept = Some(Kept {
            day,
            spaces,
            versions: Rc::new(versions),
            crossed,
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.kept.as_ref().map_or(0, |it| it.versions.len());
        if let Some(to) = row_after(self.cursor, count, event) {
            (self.cursor, self.is_pointed) = (to, true);
            cx.stop_propagation();
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
            // The versions are at the top of it.
            self.page_scroll.set_offset(point(px(0.), px(0.)));
            self.row_focus.focus(window, cx);
            cx.notify();
        }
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
        let shell_now = shell.read(cx);
        let of = self.kept.as_ref()?.spaces.iter();
        // Business spaces have none.
        let of = of.filter(|id| {
            let space = shell_now.space(id);
            let is_business = space.is_none_or(|it| it.json["projectTypeKey"] == "business");
            !is_business && shell_now.may_in(id).versions
        });
        let of: Vec<(String, String)> = of
            .filter_map(|id| Some((shell_now.space(id)?.name.clone(), id.clone())))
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
        (at, shown): (usize, &Shown),
        may: &May,
        shell: &Entity<Shell>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let it = &shown.version;
        let id = it.id.clone();
        let has_cursor = at == self.cursor;
        let state = match (it.is_left_out, it.is_released) {
            (true, _) => "Left out of the plan",
            (_, true) => "Released",
            _ => "Unreleased",
        };
        let late = shown.late();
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
                .tab_stop(has_cursor)
                .when(has_cursor, |open| open.track_focus(&self.row_focus))
                .accessibility_label(format!("Open {}", shown.name))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(name("version-name", shown.name.clone())),
                )
                .on_open(move |_, window, cx| {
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
                    .tab_stop(has_cursor)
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
        let edit = may.spaces.get(&it.space).is_some_and(|may| *may).then(|| {
            let (shell, space, id) = (shell.downgrade(), it.space.clone(), id.clone());
            Button::new(SharedString::from(format!("edit-version-{id}")))
                .ghost()
                .small()
                .label("Edit")
                .tab_stop(has_cursor)
                .accessibility_label(format!("Edit {}", shown.name))
                .disabled(may.is_offline)
                .when(may.is_offline, |it| it.tooltip(OFFLINE))
                .on_click(move |_, window, cx| {
                    let (space, id) = (space.clone(), id.clone());
                    let edit =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            // As Jira has it, for the form.
                            let all = shell.versions(&space, cx);
                            if let Some(version) = all.iter().find(|it| it.id == id) {
                                shell.edit_version(version, window, cx);
                            }
                        };
                    with_shell(&shell, edit, window, cx);
                })
        });
        let is_out = it.is_left_out;
        let leave = Button::new(SharedString::from(format!("leave-out-{id}")))
            .ghost()
            .small()
            .label(if is_out { "Put back" } else { "Leave out" })
            .tab_stop(has_cursor)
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
        let is_wide = self.page.get().width >= WIDE;
        let is_small = self.page.get().width < SMALL;
        let when = v_flex()
            .items_start()
            .whitespace_nowrap()
            .child(dates)
            .children(late);
        let (beside, below) = match is_wide {
            true => (Some(when), None),
            false => (None, Some(when)),
        };
        let muted = |text: SharedString| {
            let line = div().text_xs().text_color(roles.text_muted);
            line.child(text)
        };
        let row = line(cx)
            .h_full()
            .id(SharedString::from(format!("version-row-{id}")))
            .role(Role::Row)
            .aria_position_in_set(at)
            .aria_label(label.join(", "))
            .test_support()
            .child(
                v_flex()
                    .id(SharedString::from(format!("version-cell-{id}")))
                    .test_support()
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
                    .w(px(match (is_wide, is_small) {
                        (true, _) => 200.,
                        (_, true) => 100.,
                        _ => 170.,
                    }))
                    .flex_shrink_0()
                    .gap_1()
                    .when(!is_out, |cell| {
                        let bar = progress(format!("plan-progress-{id}"), it.counts, cx);
                        cell.child(bar).child(muted(words.into()).truncate())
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
            );
        // Beside the scrollbar.
        let row = div().w_full().h(shown.height(is_wide)).px_4().child(row);
        // Before its buttons get it, because those keep it to themselves.
        let row = row.capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
            (this.cursor, this.is_pointed) = (at, true);
            cx.notify();
        }));
        row.into_any_element()
    }

    fn cross_row(&self, at: usize, crossed: &Crossed, cx: &mut Context<Self>) -> AnyElement {
        let Crossed { release, dates, of } = crossed;
        let (dates, of) = (dates.clone(), of.clone());
        let title = release.name.clone();
        let is_small = self.page.get().width < SMALL;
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
            .child(
                div()
                    .w(px(if is_small { 100. } else { 210. }))
                    .flex_shrink_0()
                    .child(dates),
            )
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
fn dates_of(start: Option<NaiveDate>, end: Option<NaiveDate>) -> String {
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.plan.upgrade();
        let shell = screen.as_ref().and_then(|it| it.read(cx).shell.upgrade());
        let Some((screen, shell)) = screen.zip(shell) else {
            return div().into_any_element();
        };
        self.is_pointed |= self.row_focus.is_focused(window);
        self.keep(&screen, cx);
        let Some(kept) = &self.kept else {
            return div().into_any_element();
        };
        let (all, crossed) = (kept.versions.clone(), kept.crossed.clone());
        let may = {
            let shell = shell.read(cx);
            let spaces = kept.spaces.iter();
            let spaces = spaces.map(|id| (id.clone(), shell.may_in(id).versions));
            May {
                spaces: spaces.collect(),
                is_offline: shell.is_offline(),
            }
        };
        let crossed: Vec<_> = crossed
            .iter()
            .enumerate()
            .map(|(at, it)| {
                let row = self.cross_row(at, it, cx);
                follows_focus(("crossed", at), row, &self.page_scroll, window, cx)
            })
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
        let is_wide = self.page.get().width >= WIDE;
        let sizes = all.iter().map(|it| size(px(0.), it.height(is_wide)));
        let sizes: Rc<Vec<_>> = Rc::new(sizes.collect());
        let height = sizes.iter().map(|it| it.height).sum::<Pixels>();
        let (no_versions, count) = (all.is_empty(), all.len());
        let rows = v_virtual_list(
            cx.entity(),
            "plan-version-rows",
            sizes,
            move |this, range: Range<usize>, _, cx| {
                stay_in_view(&mut this.cursor, &range, all.len());
                let rows = range.filter_map(|at| Some((at, all.get(at)?)));
                rows.map(|it| this.row(it, &may, &shell, cx))
                    .collect::<Vec<_>>()
            },
        );
        // As high as its rows, or as what is left of the page.
        let versions = v_flex()
            .id("Versions")
            .role(Role::Table)
            .aria_label("Versions")
            .aria_size_of_set(count)
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_key))
            .test_support()
            .h(height)
            .min_h_0()
            .relative()
            .child(rows.flex_1().min_h_0().track_scroll(&self.scroll))
            // Where more rows are below it. Otherwise it is the line of the last one.
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_4()
                    .right_4()
                    .h(px(1.))
                    .bg(cx.roles().line),
            )
            .vertical_scrollbar(&self.scroll);
        let none_together = crossed.is_empty();
        let together = Some(together.into_any_element());
        let crossed = v_flex()
            .id("Cross-space releases")
            .role(Role::Table)
            .aria_label("Cross-space releases")
            .test_support()
            .px_4()
            .children(crossed);
        // With many cross-space releases, or in a low window, the page scrolls. The heading of
        // those stays in it.
        let room = (self.page.get().height * 0.6 - HEAD).max(px(123.));
        let least = HEAD + height.min(room);
        let content = v_flex()
            .id("plan-releases")
            .aria_label("Releases")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .pt_2()
            .pb_4()
            .gap_8()
            .child(
                v_flex()
                    .min_h(least)
                    .child(div().flex_shrink_0().px_4().child(head(
                        "versions-head",
                        "Versions",
                        AT_ONCE,
                        create,
                        cx,
                    )))
                    .when(!no_versions, |it| it.child(versions))
                    .when(no_versions, |it| {
                        let quiet = quiet("The spaces of this plan have no versions", cx);
                        it.child(div().px_4().child(quiet))
                    }),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .child(div().flex_shrink_0().px_4().child(head(
                        "crossed-head",
                        "Cross-space releases",
                        OURS,
                        together,
                        cx,
                    )))
                    .when(!none_together, |it| it.child(crossed))
                    .when(none_together, |it| {
                        let text = "No cross-space releases yet. Use one for versions that go \
                                    out together.";
                        it.child(div().px_4().child(quiet(text, cx)))
                    }),
            );
        let (page, this) = (self.page.clone(), cx.weak_entity());
        div()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if page.replace(bounds.size) != bounds.size {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(content)
            .vertical_scrollbar(&self.page_scroll)
            .into_any_element()
    }
}
