//! The page of one version: how far it is, its work items, related work and approvers.

use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, Render, Role, ScrollHandle,
    SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        link::Link,
        menu::DropdownMenu,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    adf::is_safe_link,
    api::ApiError,
    facts::Fact,
    releases::{items_in, part},
    site_changes::RelatedWork,
};

use super::{
    OFFLINE, Version, date, progress, progress_text,
    release::{notes_menu, version_menu},
    release_date,
};
use crate::{
    edit::{self, why},
    screens::Screen,
    shell::Shell,
    table::{ItemRow, ItemTable, ItemTableEvent, Setup, WORK},
    theme::ActiveRoles,
    ui::{self, READING, chosen, name, person, problem, section},
};

/// The table of work items, as someone set it up.
const TABLE: &str = "app.table.release";
/// The buttons above it. The other three are in the order of the counts.
const PARTS: [&str; 4] = ["All", "To do", "In progress", "Done"];

/// What people linked to a version, which isn't in the local copy.
enum Related {
    Asking,
    Known(Vec<RelatedWork>),
    Failed(SharedString),
}

pub struct Page {
    shell: WeakEntity<Shell>,
    space: String,
    board: Option<String>,
    version: String,
    /// The kind of work items that shows: 0 to 2. `None` for all of them.
    part: Option<usize>,
    table: Entity<ItemTable>,
    /// The table shows work items from before the last change.
    is_stale: bool,
    related: Related,
    was_offline: bool,
    scroll: ScrollHandle,
    _asking: Task<()>,
    _listening: [Subscription; 2],
}

impl Page {
    pub fn new(
        shell: &Shell,
        (space, board): (String, Option<String>),
        version: String,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Page> {
        let (this, area) = (cx.weak_entity(), shell.board_area.clone());
        cx.new(|cx| {
            let table = cx.new(|cx| ItemTable::new("Work items in this version", window, cx));
            table.update(cx, |table, cx| table.show_all(cx));
            let listening = cx.subscribe_in(&table, window, Self::in_table);
            let news = cx.observe(&area, |this: &mut Page, _, cx| {
                this.is_stale = true;
                cx.notify();
            });
            let mut page = Page {
                shell: this,
                space,
                board,
                version,
                part: None,
                table,
                is_stale: true,
                related: Related::Asking,
                was_offline: false,
                scroll: ScrollHandle::new(),
                _asking: Task::ready(()),
                _listening: [listening, news],
            };
            // The shell is still making this.
            let questions = shell.editing.questions.clone();
            page.ask_related(questions, cx);
            page
        })
    }

    fn ask_related(
        &mut self,
        questions: Option<std::sync::Arc<dyn jirst_core::ask::Questions>>,
        cx: &mut Context<Self>,
    ) {
        let version = self.version.clone();
        let asking = cx.background_spawn(async move {
            questions.ok_or(ApiError::Offline)?.related_work(&version)
        });
        self._asking = cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.related = match answer {
                    Ok(all) => Related::Known(all),
                    Err(ApiError::Offline) => Related::Failed(OFFLINE.into()),
                    Err(error) => Related::Failed(why(&error).into()),
                };
                cx.notify();
            });
        });
    }

    fn ask_again(&mut self, cx: &mut Context<Self>) {
        let shell = self.shell.upgrade();
        let questions = shell.and_then(|it| it.read(cx).editing.questions.clone());
        self.ask_related(questions, cx);
    }

    fn in_table(
        &mut self,
        _: &Entity<ItemTable>,
        event: &ItemTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        match event {
            ItemTableEvent::Open(key) => {
                let key = key.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        let index = shell.board_area.read(cx).index();
                        let id = index.and_then(|it| Some(it.by_key(&key)?.id));
                        if let Some(id) = id {
                            shell.open_item(id, window, cx);
                        }
                    });
                });
            }
            ItemTableEvent::SetUp(setup) => {
                // It holds only texts and numbers.
                let json = serde_json::to_string(setup).unwrap_or_default();
                let _ = shell.update(cx, |shell, cx| shell.set(TABLE, &json, cx));
            }
            // Nothing in it can be changed here.
            ItemTableEvent::Edit { .. } | ItemTableEvent::Remove(_) => {}
        }
    }

    /// Puts what changed in the table, just before it is drawn.
    fn fill(&mut self, shell: &Entity<Shell>, cx: &mut Context<Self>) {
        let shell = shell.read(cx);
        let area = shell.board_area.read(cx);
        let Some((index, names)) = area.index().zip(area.names()) else {
            return;
        };
        if !std::mem::take(&mut self.is_stale) {
            return;
        }
        let items = items_in(index, &self.version).into_iter();
        let items = items.filter(|it| self.part.is_none_or(|wanted| part(it, names) == wanted));
        let items: Vec<_> = items.collect();
        let (saved, time) = {
            let store = shell.copy.store.borrow();
            let store = store.as_ref();
            let saved = store.and_then(|it| it.setting(TABLE).ok()?);
            (
                saved,
                store.and_then(|it| it.work_time().ok()).unwrap_or_default(),
            )
        };
        let saved = saved.and_then(|json| serde_json::from_str::<Setup>(&json).ok());
        let saved = saved.filter(|it| it.columns.iter().any(|it| it == WORK));
        let mut setup = saved.unwrap_or_else(|| {
            let mut setup = Setup::of(&[WORK, "status", "assignee", "priority"]);
            // There is room for a name.
            setup.widths = HashMap::from([("assignee".into(), 160.), ("priority".into(), 100.)]);
            setup
        });
        let development = names.development_field();
        let is_it = |fact: Option<&Fact>| matches!(fact, Some(Fact::Development(_)));
        let has_it = |id: &str| items.iter().any(|it| is_it(it.get(id)));
        setup.columns.retain(|it| Some(&**it) != development);
        if let Some(id) = development.filter(|id| has_it(id)) {
            setup.columns.push(id.into());
        }
        let rows = items.iter();
        let rows = rows
            .map(|it| ItemRow::new(it, &setup, names, &time))
            .collect();
        let titles = [
            (WORK, "Work"),
            ("status", "Status"),
            ("assignee", "Assignee"),
            ("priority", "Priority"),
        ];
        let titles = titles
            .into_iter()
            .chain(development.map(|id| (id, "Development")));
        let titles = titles.map(|(id, title)| (id.to_string(), title.into()));
        let titles = titles.collect();
        self.table
            .update(cx, |table, cx| table.show(setup, titles, rows, cx));
    }

    fn to_list(&self, window: &mut Window, cx: &mut App) {
        let list = Screen::Releases {
            space: self.space.clone(),
            board: self.board.clone(),
            version: None,
        };
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.go(list, window, cx));
        });
    }

    fn gone(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child("This version is gone"))
            .description(EmptyDescription::new().child("Someone deleted it or merged it."));
        let back = Button::new("to-releases")
            .label("Show all releases")
            .on_click(cx.listener(|this, _, window, cx| this.to_list(window, cx)));
        let empty = Empty::new().header(header);
        empty
            .content(EmptyContent::new().child(back))
            .into_any_element()
    }

    fn head(
        &self,
        version: &Version,
        can_release: bool,
        is_offline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = Button::new("to-releases")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label("Releases")
            .on_click(cx.listener(|this, _, window, cx| this.to_list(window, cx)));
        let title = version.form.name.clone();
        let title = div()
            .id("version-title")
            .role(Role::Heading)
            .aria_label(title.clone())
            .test_support()
            .min_w_0()
            .child(title);
        let title = ui::title(title);
        let state = div()
            .flex_shrink_0()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(version.state());
        let release = (can_release && !version.is_released && !version.is_archived).then(|| {
            let version = version.clone();
            Button::new("release-version")
                .label("Release")
                .disabled(is_offline)
                .when(is_offline, |it| it.tooltip(OFFLINE))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let _ = this.shell.update(cx, |shell, cx| {
                        shell.release_version(&version, window, cx);
                    });
                }))
        });
        let copy = {
            let (shell, version) = (self.shell.clone(), version.clone());
            Button::new("release-notes")
                .label("Release notes")
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| notes_menu(menu, &shell, &version))
        };
        let more = {
            let (shell, version) = (self.shell.clone(), version.clone());
            Button::new("more-version")
                .ghost()
                .icon(IconName::Ellipsis)
                .tooltip("More actions")
                .accessibility_label("More actions")
                .dropdown_menu(move |menu, _, cx| version_menu(menu, &shell, &version, cx))
        };
        v_flex()
            .gap_2()
            .child(h_flex().ml(px(-8.)).child(back))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(160.))
                            .items_baseline()
                            .gap_3()
                            .child(title)
                            .child(state),
                    )
                    .children(release)
                    .child(copy)
                    .child(more),
            )
            .into_any_element()
    }

    fn facts(&self, version: &Version, driver: Option<SharedString>, cx: &App) -> Div {
        let fact = |label: &'static str, value: AnyElement| {
            v_flex().gap_1().child(section(label, cx)).child(value)
        };
        let none = |text| div().text_color(cx.roles().text_muted).child(text);
        let start = match version.form.start {
            Some(day) => div().child(date(day)),
            None => none("None"),
        };
        let release = match version.form.release {
            Some(_) => release_date(version, cx),
            None => none("None"),
        };
        let driver_id = version.form.driver.as_ref().map(|it| it.id.clone());
        let driver = match driver {
            Some(it) => h_flex()
                .gap_2()
                .child(person(Some(it.clone()), cx).of(driver_id))
                .child(name("driver", it)),
            None => none("Nobody"),
        };
        h_flex()
            .flex_wrap()
            .items_start()
            .gap_x_8()
            .gap_y_3()
            .text_sm()
            .child(fact("Start date", start.into_any_element()))
            .child(fact("Release date", release.into_any_element()))
            .child(fact("Driver", driver.into_any_element()))
    }

    fn work(&self, version: &Version, cx: &mut Context<Self>) -> Div {
        let counts = version.counts;
        let total: usize = counts.iter().sum();
        let parts = PARTS.iter().enumerate().map(|(at, label)| {
            let wanted = at.checked_sub(1);
            let count = wanted.map_or(total, |it| counts[it]);
            let is_on = self.part == wanted;
            chosen(Button::new(*label), is_on, cx)
                .ghost()
                .small()
                .toggled(is_on)
                .label(format!("{label} {count}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.part = wanted;
                    this.is_stale = true;
                    cx.notify();
                }))
        });
        let parts: Vec<_> = parts.collect();
        let is_empty = self.part.map_or(total, |it| counts[it]) == 0;
        let nothing = match (total, self.part) {
            (0, _) | (_, None) => {
                "No work items yet. Set this version as their fix version to see them here."
            }
            (_, Some(0)) => "Nothing left to do",
            (_, Some(1)) => "Nothing in progress",
            (_, Some(_)) => "Nothing done yet",
        };
        part_of("Work items", None, cx)
            .child(progress("version-progress", counts, cx))
            .child(h_flex().flex_wrap().gap_1().ml(px(-8.)).children(parts))
            .child(match is_empty {
                true => note(nothing, cx).into_any_element(),
                false => self.table.clone().into_any_element(),
            })
    }

    fn related(
        &self,
        version: &Version,
        may: bool,
        is_offline: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let add = may.then(|| {
            let version = version.clone();
            Button::new("add-related")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label("Add")
                .accessibility_label("Add related work")
                .disabled(is_offline)
                .when(is_offline, |it| it.tooltip(OFFLINE))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_related(&version, None, window, cx);
                }))
                .into_any_element()
        });
        let part = part_of("Related work", add, cx);
        match &self.related {
            Related::Asking => part.child(note("Asking Jira…", cx)),
            Related::Failed(reason) => {
                let again = Button::new("ask-related")
                    .small()
                    .label("Try again")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.related = Related::Asking;
                        this.ask_again(cx);
                        cx.notify();
                    }));
                let text = reason.clone();
                let reason = match *reason == OFFLINE {
                    true => note(text.clone(), cx).into_any_element(),
                    false => problem(text.clone(), cx).into_any_element(),
                };
                let reason = div()
                    .id("related-failed")
                    .role(Role::Note)
                    .aria_label(text)
                    .test_support()
                    .child(reason);
                part.child(h_flex().gap_2().child(reason).child(again))
            }
            Related::Known(all) if all.is_empty() => part.child(note(
                "Nothing yet. Add a design, a page or anything else with an address.",
                cx,
            )),
            Related::Known(all) => {
                let rows = all.iter().enumerate();
                let rows =
                    rows.map(|(at, it)| self.related_row(at, version, it, may, is_offline, cx));
                part.children(rows.collect::<Vec<_>>())
            }
        }
    }

    fn related_row(
        &self,
        at: usize,
        version: &Version,
        work: &RelatedWork,
        may: bool,
        is_offline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match work.title.is_empty() {
            true => work.url.clone(),
            false => work.title.clone(),
        };
        // What Jira made for a work item has no address, and Jirst can't change it.
        let has_address = is_safe_link(&work.url);
        let shown = match has_address {
            true => Link::new("address")
                .href(work.url.clone())
                .child(title.clone())
                .into_any_element(),
            false => name("title", title.clone()),
        };
        let hint = SharedString::from(title.clone());
        let tools = (may && has_address && work.id.is_some()).then(|| {
            type Act = fn(&mut Page, &Version, &RelatedWork, &mut Window, &mut Context<Page>);
            let tool = |label: &'static str, icon: IconName, act: Act| {
                let (version, work) = (version.clone(), work.clone());
                Button::new(SharedString::from(format!("{label}-{at}")))
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(if is_offline { OFFLINE } else { label })
                    .accessibility_label(format!("{label} {title}"))
                    .disabled(is_offline)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        act(this, &version, &work, window, cx);
                    }))
            };
            h_flex()
                .flex_shrink_0()
                .child(tool(
                    "Change",
                    IconName::Pencil,
                    |this, version, work, window, cx| {
                        this.change_related(version, Some(work.clone()), window, cx);
                    },
                ))
                .child(tool(
                    "Remove",
                    IconName::X,
                    |this, version, work, window, cx| {
                        let changed = this.look_again(cx);
                        let _ = this.shell.update(cx, |shell, cx| {
                            shell.remove_related_work(version, work, changed, window, cx);
                        });
                    },
                ))
        });
        h_flex()
            .h_8()
            .gap_2()
            .text_sm()
            .child(
                Icon::new(IconName::Globe)
                    .size_3p5()
                    .flex_shrink_0()
                    .text_color(cx.roles().text_muted),
            )
            .child(
                div()
                    .id(SharedString::from(format!("related-{at}")))
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                    .child(shown),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(160.))
                    .text_xs()
                    .text_color(cx.roles().text_muted)
                    .child(name("category", work.category.clone())),
            )
            .child(div().flex_1())
            .children(tools)
            .into_any_element()
    }

    /// Asks Jira again once a dialog changed something.
    fn look_again(&self, cx: &mut Context<Self>) -> impl Fn(&mut App) + 'static + use<> {
        let this = cx.weak_entity();
        move |cx| {
            let this = this.clone();
            // The shell is still at work when a dialog says this.
            cx.defer(move |cx| drop(this.update(cx, |this, cx| this.ask_again(cx))));
        }
    }

    fn change_related(
        &mut self,
        version: &Version,
        work: Option<RelatedWork>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.look_again(cx);
        let _ = self.shell.update(cx, |shell, cx| {
            shell.related_work(version, work, changed, window, cx);
        });
    }

    fn approvers(&self, version: &Version, shell: &Shell, cx: &App) -> Option<Div> {
        if version.approvers.is_empty() {
            return None;
        }
        let roles = cx.roles();
        let rows = version.approvers.iter().enumerate().map(|(at, it)| {
            let who = shell.person_name(&it.person, cx);
            let (icon, colour) = match it.said {
                "Approved" => (IconName::CircleCheck, roles.success),
                "Declined" => (IconName::CircleX, roles.danger),
                _ => (IconName::Clock, roles.text_muted),
            };
            let reason = (!it.reason.is_empty()).then(|| {
                let reason = div().min_w_0().text_color(roles.text_muted);
                reason.child(name("reason", it.reason.clone()))
            });
            h_flex()
                .id(("approver", at))
                .role(Role::ListItem)
                .aria_label(format!("{who}: {}", it.said))
                .test_support()
                .h_8()
                .gap_2()
                .text_sm()
                .child(person(Some(who.clone()), cx).of(Some(it.person.clone())))
                .child(div().min_w_0().child(name("name", who)))
                .child(Icon::new(icon).small().text_color(colour))
                .child(div().flex_shrink_0().child(it.said))
                .children(reason)
        });
        let rows: Vec<_> = rows.collect();
        let address = Link::new("address")
            .href(shell.version_url(version))
            .child("Approve in browser");
        let link = div().id("approve").test_support().text_sm();
        let link = link.child(address).into_any_element();
        Some(part_of("Approvers", Some(link), cx).children(rows))
    }
}

/// Starts where the headings do.
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().mx_neg_3().child(edit::note(text, cx))
}

/// A part of the page, with its name and something beside it.
fn part_of(title: &'static str, beside: Option<AnyElement>, cx: &App) -> Div {
    let title = div()
        .id(title)
        .role(Role::Heading)
        .aria_label(title)
        .test_support()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.roles().text)
        .child(title);
    let line = h_flex().h_6().gap_2().justify_between().child(title);
    v_flex().gap_2().child(line.children(beside))
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let (version, may, is_offline, driver) = {
            let shell = shell.read(cx);
            let mut all = shell.versions(&self.space, cx).into_iter();
            let version = all.find(|it| it.id == self.version);
            let driver = version.as_ref().and_then(|it| it.form.driver.as_ref());
            let driver = driver.map(|it| shell.person_name(&it.id, cx));
            let may = shell.may_in(&self.space).versions;
            (version, may, shell.is_offline(), driver)
        };
        // The connection is back, so what couldn't be asked can be now.
        let is_back = std::mem::replace(&mut self.was_offline, is_offline) && !is_offline;
        if is_back && matches!(self.related, Related::Failed(_)) {
            self.ask_again(cx);
        }
        let Some(version) = version else {
            return self.gone(cx);
        };
        self.fill(&shell, cx);
        let description = version.form.description.clone();
        let description = (!description.is_empty()).then(|| {
            div()
                .id("version-description")
                .aria_label(description.clone())
                .test_support()
                .max_w(px(720.))
                .text_sm()
                .line_height(relative(READING))
                .child(description)
        });
        let approvers = self.approvers(&version, shell.read(cx), cx);
        let page = v_flex()
            .id("version-page")
            .aria_label(progress_text(version.counts))
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                v_flex()
                    .px_4()
                    .pb_8()
                    .gap_6()
                    .child(self.head(&version, may, is_offline, cx))
                    .children(description)
                    .child(self.facts(&version, driver, cx))
                    .child(self.work(&version, cx))
                    .child(self.related(&version, may, is_offline, cx))
                    .children(approvers),
            );
        let page = div().size_full().child(page);
        page.vertical_scrollbar(&self.scroll).into_any_element()
    }
}
