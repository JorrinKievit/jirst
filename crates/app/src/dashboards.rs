//! Dashboards: the list of them, and one with its gadgets.

mod edit;
pub mod gadget;
mod gadgets;
pub mod list;
pub mod page;
pub mod share;
#[cfg(test)]
pub(crate) mod tests;

use gpui_kit::{App, Context, SharedString, Window};
use jirst_core::{
    facts::Index,
    jql::{Clause, Names, Query, parse, write},
    model::RefKind,
    search::{self, Typed},
    sync::SyncEvent,
};

use crate::{
    all_work::Search,
    screens::{Screen, TopEntry},
    shell::Shell,
};
use list::Dashboards;

/// The setting with the id of the dashboard that was open last.
const LAST: &str = "app.dashboard";

/// What the site has, from one moment. All gadgets of a dashboard share it.
pub struct Known {
    pub index: Index,
    pub names: Names,
}

impl Known {
    fn name(&self, kind: RefKind, id: &str) -> Option<SharedString> {
        let (name, _) = self.names.thing(kind, id)?;
        Some(name.to_string().into())
    }
}

/// The work items of one query that another one finds too, in the order of the first.
fn both(jql: &str, more: &str) -> Option<String> {
    let (query, more) = (parse(jql).ok()?, parse(more).ok()?);
    let clause = match (query.clause, more.clause) {
        (Some(one), Some(other)) => {
            let parts = |clause| match clause {
                Clause::And(all) => all,
                other => vec![other],
            };
            Some(Clause::And([parts(one), parts(other)].concat()))
        }
        (one, other) => one.or(other),
    };
    Some(write(&Query {
        clause,
        order: query.order,
    }))
}

impl Shell {
    /// Where an entry of the sidebar goes. "Dashboards" is the one that was open last, and from
    /// there the list.
    pub(crate) fn screen_of(&self, entry: &TopEntry) -> Screen {
        let screen = (entry.screen)();
        if screen != Screen::Dashboards || self.screens.dashboard().is_some() {
            return screen;
        }
        let find = || {
            let store = self.copy.store.borrow();
            let store = store.as_ref()?;
            let last = store.setting(LAST).ok()??;
            let all = store.dashboards().ok()?;
            all.into_iter().find(|it| it.id == last)
        };
        find().map_or(screen, |it| Screen::Dashboard(it.id))
    }

    pub(crate) fn has_dashboards(&self) -> bool {
        let store = self.copy.store.borrow();
        let all = store.as_ref().and_then(|it| it.dashboards().ok());
        all.is_some_and(|all| !all.is_empty())
    }

    pub(crate) fn dashboard_name(&self, cx: &App) -> Option<SharedString> {
        let id = self.screens.dashboard()?;
        let pages = self.screens.dashboard_pages();
        let page = pages.into_iter().find(|it| it.read(cx).id() == id)?;
        page.read(cx).name()
    }

    /// Has sync keep the open dashboard fresh, and no other.
    pub(crate) fn dashboard_opened(&mut self, cx: &mut Context<Self>) {
        let id = self.screens.dashboard().map(String::from);
        if let Some(sync) = &self.sync {
            sync.open_dashboard(id.clone());
        }
        let Some(id) = id else {
            // A star that someone changed there moves the row only now.
            if let Some(list) = self
                .screens
                .view()
                .and_then(|it| it.downcast::<Dashboards>().ok())
            {
                list.update(cx, |list, cx| list.opened(cx));
            }
            return;
        };
        self.set(LAST, &id, cx);
        let page = self.screens.dashboard_pages();
        let page = page.into_iter().find(|it| it.read(cx).id() == id);
        if let Some(page) = page {
            page.update(cx, |page, cx| page.opened(cx));
        }
    }

    /// Has sync look at an open dashboard again.
    pub(crate) fn fetch_dashboard(&self, id: &str) {
        let is_open = self.screens.dashboard() == Some(id);
        if let Some(sync) = self.sync.as_ref().filter(|_| is_open) {
            sync.open_dashboard(Some(id.into()));
        }
    }

    pub(crate) fn tell_dashboards(&self, event: &SyncEvent, cx: &mut Context<Self>) {
        let on_wall = self.wallboard.iter();
        let on_wall = on_wall.flat_map(|it| it.read(cx).pages().collect::<Vec<_>>());
        let pages: Vec<_> = self.screens.dashboard_pages().chain(on_wall).collect();
        for page in pages {
            page.update(cx, |page, cx| page.on_sync(event, cx));
        }
        if let Some(list) = self.screens.dashboard_list() {
            let is_about_it = matches!(
                event,
                SyncEvent::ReferencesChanged | SyncEvent::DashboardChanged { id: None }
            );
            if is_about_it {
                list.update(cx, |list, cx| list.read(cx));
            }
        }
    }

    /// Shows what a query finds in "All work".
    pub(crate) fn search_for(
        &mut self,
        search: Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go(Screen::AllWork, window, cx);
        if let Some(all_work) = self.screens.all_work() {
            // It asks this one things, which is busy now.
            window.defer(cx, move |window, cx| {
                all_work.update(cx, |it, cx| it.search(search, window, cx));
            });
        }
    }

    /// Shows a work item of the local copy, by its key.
    pub(crate) fn open_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.board_area.read(cx).index();
        if let Some(id) = index.and_then(|index| Some(index.by_key(key)?.id)) {
            self.open_item(id, window, cx);
        }
    }

    /// Opens a link from a text: a work item that is here in the panel, and anything else in the
    /// browser.
    pub(crate) fn follow_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Typed::Key(key, _) = search::read(url, &self.session().credentials.site) {
            let index = self.board_area.read(cx).index();
            if index.is_some_and(|index| index.by_key(&key).is_some()) {
                return self.open_key(&key, window, cx);
            }
        }
        cx.open_url(url);
    }

    /// The open one.
    pub(crate) fn dashboard_in_browser(&self, cx: &mut Context<Self>) {
        let id = self.screens.dashboard();
        let store = self.copy.store.borrow();
        let all = store.as_ref().and_then(|it| it.dashboards().ok());
        let found = all.into_iter().flatten().find(|it| Some(&*it.id) == id);
        if let Some(found) = found {
            cx.open_url(&found.url);
        }
    }

    pub(crate) fn open_version(
        &mut self,
        space: &str,
        version: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = Screen::Releases {
            board: self.first_board(space),
            space: space.into(),
            version: Some(version.into()),
        };
        self.go(to, window, cx);
    }

    /// The board of a space that comes first.
    pub(crate) fn first_board(&self, space: &str) -> Option<String> {
        let mut boards = self.boards.iter();
        let board = boards.find(|it| it.is_software && it.space_id.as_deref() == Some(space));
        board.map(|it| it.id.clone())
    }
}
