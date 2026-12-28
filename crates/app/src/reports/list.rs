//! The reports of a board, with what each is for.

use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, IntoElement, Render, Role, ScrollHandle, SharedString,
    Subscription, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Disableable, Icon,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};

use jirst_core::site::SiteUrl;

use super::{
    Group, Listed, Report, address,
    frame::{nothing_here, refused},
    go, reports,
};
use crate::{
    board::{BoardArea, board_url},
    screens::Screen,
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::section,
    window_tabs::opens::*,
};

/// The setting with the reports that were opened, the last one first.
const RECENT: &str = "app.recent_reports";

fn recent(copy: &LocalCopy) -> Vec<Report> {
    let store = copy.store.borrow();
    let stored = store
        .as_ref()
        .and_then(|it| it.setting(RECENT).ok().flatten());
    let stored: Vec<serde_json::Value> = stored
        .and_then(|it| serde_json::from_str(&it).ok())
        .unwrap_or_default();
    // Another version of Jirst can have reports that this one doesn't know.
    let known = stored
        .into_iter()
        .filter_map(|it| serde_json::from_value(it).ok());
    known.collect()
}

/// Remembers that someone opened this.
pub fn opened(copy: &LocalCopy, report: Report) {
    let mut all = recent(copy);
    all.retain(|it| *it != report);
    all.insert(0, report);
    if let (Ok(all), Some(store)) = (
        serde_json::to_string(&all),
        copy.store.borrow_mut().as_mut(),
    ) {
        // Without it, only the order of the list is different.
        let _ = store.set_setting(RECENT, &all);
    }
}

pub struct List {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    board: String,
    site: SiteUrl,
    area: Entity<BoardArea>,
    /// `None` while the columns of this board aren't here yet.
    all: Option<Vec<Listed>>,
    scroll: ScrollHandle,
    _news: Subscription,
}

impl List {
    pub fn new(
        this: WeakEntity<Shell>,
        shell: &Shell,
        board: &str,
        cx: &mut Context<Self>,
    ) -> List {
        let area = shell.board_area.clone();
        let news = cx.observe(&area, |this: &mut List, _: Entity<_>, cx| {
            this.read();
            cx.notify();
        });
        let mut list = List {
            shell: this,
            copy: shell.copy.clone(),
            board: board.into(),
            site: shell.session().credentials.site.clone(),
            area,
            all: None,
            scroll: ScrollHandle::new(),
            _news: news,
        };
        list.read();
        list
    }

    fn read(&mut self) {
        let store = self.copy.store.borrow();
        let settings = store
            .as_ref()
            .and_then(|it| it.board_settings(&self.board).ok()?);
        let closed = store
            .as_ref()
            .and_then(|it| it.closed_sprints(&self.board).ok());
        let tracks_time = store.as_ref().and_then(|it| it.tracks_time().ok());
        drop(store);
        let Some(settings) = settings else { return };
        let has_closed = closed.is_some_and(|it| !it.is_empty());
        let tracks_time = tracks_time.unwrap_or(true);
        self.all = Some(reports(&settings, has_closed, tracks_time));
    }

    /// Only Jira has this report.
    fn browse(&self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let url = area
            .names()
            .and_then(|names| address(&self.site, names, &self.board, "deployment-frequency"));
        // Its board has the same tabs.
        let url = url.unwrap_or_else(|| board_url(&self.site, &self.board));
        opened(&self.copy, Report::Deployments);
        cx.open_url(&url);
        cx.notify();
    }

    fn row(&self, listed: Listed, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let Listed { report, needs } = listed;
        let about = needs.unwrap_or(report.about());
        Button::new(SharedString::from(format!("report-{report:?}")))
            .ghost()
            .h_auto()
            .w_full()
            .px_3()
            .py_2()
            .justify_start()
            .disabled(needs.is_some())
            .accessibility_label(format!("{}. {about}", report.name()))
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        Icon::new(report.icon())
                            .size_4()
                            .flex_shrink_0()
                            .text_color(roles.text_muted),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(report.name()))
                            .child(
                                div()
                                    .w_full()
                                    .text_left()
                                    .whitespace_normal()
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(roles.text_muted)
                                    .child(about),
                            ),
                    ),
            )
            .on_open(cx.listener(move |this, _, window, cx| {
                if report == Report::Deployments {
                    return this.browse(cx);
                }
                let to = Screen::Reports {
                    board: this.board.clone(),
                    report: Some(report),
                    about: None,
                };
                go(&this.shell, to, window, cx);
            }))
            .into_any_element()
    }
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = match &self.all {
            None => {
                if let Some(nothing) = refused(&self.area, cx) {
                    return nothing;
                }
                let text = "Its reports show up in a moment.";
                return nothing_here("Getting this board from Jira", text.into(), None);
            }
            Some(all) => all.clone(),
        };
        let recent = recent(&self.copy);
        let place = |it: &Listed| recent.iter().position(|report| *report == it.report);
        let groups = Group::ALL.into_iter().filter_map(|group| {
            let all = listed.iter().filter(|it| it.report.group() == group);
            let mut all: Vec<Listed> = all.copied().collect();
            // The others stay in their own order.
            all.sort_by_key(|it| place(it).unwrap_or(usize::MAX));
            let rows: Vec<_> = all.into_iter().map(|it| self.row(it, cx)).collect();
            (!rows.is_empty()).then(|| {
                v_flex()
                    .id(group.name())
                    .role(Role::Group)
                    .aria_label(group.name())
                    .test_support()
                    .gap_1()
                    .child(section(group.name(), cx).px_3())
                    .children(rows)
            })
        });
        let groups: Vec<_> = groups.collect();
        let all = v_flex()
            .id("reports")
            .role(Role::Group)
            .aria_label("Reports")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                v_flex()
                    // Lines of text that someone can read.
                    .max_w(px(640.))
                    .px_1()
                    .py_2()
                    .gap_4()
                    .children(groups),
            );
        div()
            .size_full()
            .child(all)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }
}
