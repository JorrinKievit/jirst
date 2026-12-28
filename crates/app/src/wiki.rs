//! Confluence, next to Jira in the same window.
//!
//! A feature has a file of its own in here. It adds a line to [`screens::make`] for a screen, to
//! [`keys::KEYS`] for its shortcuts and to [`commands::COMMANDS`] for the palette. The main window
//! asks the functions below for everything else, so it doesn't change with a new feature.

mod actions;
mod ask;
pub mod blog;
mod choices;
pub mod commands;
mod comment_field;
mod comments;
pub mod comparison;
pub mod copy;
pub mod create;
pub mod database;
mod details;
pub mod drafts;
pub mod edit;
mod edit_bar;
mod edit_link;
mod edit_media;
mod entries;
mod export;
mod file_forms;
pub mod finder;
mod first_publish;
mod halves;
mod header;
pub mod home;
pub mod hover;
mod import;
mod inline;
mod jira_work;
pub mod keys;
pub mod labels;
pub mod links;
pub(crate) mod macro_browser;
pub mod macro_form;
mod macros;
pub mod make_item;
pub mod manage;
mod manage_bar;
mod media;
mod missing_page;
mod move_dialog;
mod outline;
mod owner;
pub mod page;
pub mod page_files;
mod page_labels;
pub mod people;
pub(crate) mod pick;
pub mod present;
pub mod profile;
mod related;
mod restrict;
pub mod results;
mod rows;
pub mod screens;
pub mod search;
mod search_filters;
mod share;
pub mod side;
pub mod side_panel;
pub mod space;
mod space_create;
mod space_people;
pub mod space_settings;
mod space_shortcuts;
pub mod spaces;
mod status;
pub mod tasks;
mod template_edit;
mod template_form;
pub mod templates;
mod title_look;
mod trash;
pub mod tree;
mod tree_drag;
mod tree_menu;
pub mod tree_view;
mod usual_keys;
mod versions;
mod waiting;
mod watching;

#[cfg(test)]
mod action_tests;
#[cfg(test)]
mod comments_tests;
#[cfg(test)]
mod create_tests;
#[cfg(test)]
mod docs_tests;
#[cfg(test)]
mod edit_media_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod home_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod macro_form_tests;
#[cfg(test)]
mod make_item_tests;
#[cfg(test)]
mod manage_tests;
#[cfg(test)]
mod media_tests;
#[cfg(test)]
mod notices_tests;
#[cfg(test)]
mod order_tests;
#[cfg(test)]
mod page_files_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod people_tests;
#[cfg(test)]
mod present_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod space_settings_tests;
#[cfg(test)]
mod space_tests;
#[cfg(test)]
mod tab_tests;
#[cfg(test)]
mod tasks_tests;
#[cfg(test)]
mod template_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tree_tests;
#[cfg(test)]
mod versions_tests;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(crate) use self::macros::{ChartPart, chart_in_editor};

use gpui_kit::{
    AnyElement, App, Context, Entity, ListOffset, Role, SharedString, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    session::Session,
    wiki::{WikiCommand, WikiEvent, WikiSync},
};

use self::{copy::WikiCopy, finder::Finder, page::PageView, tree_view::TreeView};
use crate::{
    shell::{LocalCopy, Shell},
    space::docs::Docs,
    theme::ActiveRoles,
    ui,
};

/// What the main window keeps for the side of Confluence.
pub(crate) struct Wiki {
    pub copy: WikiCopy,
    /// From the first time that someone is on that side.
    pub tree: Option<Entity<TreeView>>,
    /// For everything that searches.
    pub finder: Entity<Finder>,
    /// For every name.
    pub people: Entity<profile::People>,
    pub side: side_panel::SidePanel,
    /// The drafts on the screen that Confluence doesn't have, to know when someone leaves one.
    pub drafts: Vec<u64>,
    /// The titles of the red links that new pages started from.
    // ponytail: until Jirst closes. After that only the links with its new title are found.
    pub started: HashMap<u64, String>,
    /// How far someone was in pages whose view is gone, for "Back".
    pub places: Places,
    /// The login stopped working, so nothing new comes.
    pub is_signed_out: bool,
    /// What doesn't work in sync, in its own words.
    pub problem: Option<SharedString>,
    /// Looks for the work item of a link. Going somewhere else stops it.
    pub going: Option<Task<()>>,
    /// What the macros of all pages share.
    pub macros: macros::Common,
    /// What someone is still writing in comments.
    pub halves: Entity<halves::Halves>,
    /// What Confluence said about pages.
    pub details: details::Common,
    /// Asks Confluence about the versions of a page. `None` without a way to it.
    pub versions: Rc<RefCell<Option<versions::Asks>>>,
    /// Answers in the place of Confluence, in tests.
    pub around: Option<Arc<dyn actions::AskAround>>,
    /// The last change of what is around content. The next one waits for it.
    pub changing: Option<Task<()>>,
    /// The page that had the keyboard when the palette opened.
    pub palette_page: std::cell::Cell<Option<u64>>,
    /// When each message with "Undo" goes.
    pub undos: HashMap<u64, Task<()>>,
    /// The edits that someone was told of because Confluence refused them.
    pub told: HashSet<i64>,
    /// The live docs that someone chose to only read.
    pub only_read: Rc<RefCell<HashSet<u64>>>,
    /// What Confluence doesn't have yet, for the list and the number in the status bar.
    pub waiting: Vec<waiting::Row>,
    /// New spaces that Confluence doesn't have yet, by their temporary id.
    pub coming: HashMap<u64, space_create::Coming>,
    /// Waiting edits that someone took back, to tell those from what arrived.
    pub dropped: Arc<Mutex<HashSet<i64>>>,
    /// Spaces that were made since the start. Their overview can come later than they do.
    pub fresh: HashSet<u64>,
    pub templates: templates::Common,
    /// The tab "Docs" of a space in Jira.
    pub docs: Docs,
}

pub(crate) type Places = Rc<RefCell<HashMap<u64, ListOffset>>>;

impl Wiki {
    pub fn new(
        session: &Session,
        jira: &LocalCopy,
        sync: Option<&WikiSync>,
        cx: &mut Context<Shell>,
    ) -> Wiki {
        let copy = WikiCopy::new(session, jira.reader());
        let finder = Finder::new(session, copy.clone(), jira.clone(), sync);
        media::tidy_files(&copy, session, &[], cx);
        let people = profile::People::start(&copy, jira, sync, cx);
        let halves = cx.new(|_| halves::Halves::new(copy.clone()));
        Wiki {
            copy,
            people,
            halves,
            tree: None,
            finder: cx.new(|_| finder),
            side: side_panel::SidePanel::default(),
            drafts: Vec::new(),
            started: HashMap::new(),
            places: Places::default(),
            is_signed_out: false,
            problem: None,
            going: None,
            macros: macros::Common::default(),
            details: details::Common::default(),
            versions: Rc::default(),
            around: None,
            changing: None,
            palette_page: Default::default(),
            told: Default::default(),
            undos: HashMap::new(),
            only_read: Rc::default(),
            waiting: Vec::new(),
            coming: HashMap::new(),
            dropped: Arc::default(),
            fresh: HashSet::new(),
            templates: Default::default(),
            docs: Docs::default(),
        }
    }
}

impl Shell {
    /// Above the open screen of Confluence. A page has its own title below it, so this says what it
    /// is.
    pub(crate) fn wiki_title(&self, cx: &App) -> Option<SharedString> {
        let screen = self.screens.wiki()?;
        let page = self.open_page();
        let name = |page: &PageView| match page.is_overview() {
            true => "Overview",
            false => page.kind(),
        };
        Some(page.map_or(screen.name(), |it| name(it.read(cx))).into())
    }

    /// The page on the main screen.
    pub(crate) fn open_page(&self) -> Option<Entity<PageView>> {
        self.screens.view()?.downcast().ok()
    }

    /// Every page that has a view, also when it isn't on the screen.
    pub(crate) fn wiki_pages(&self) -> Vec<Entity<PageView>> {
        let beside = self.wiki.side.pages().into_iter();
        let beside = beside.chain(self.screens.window.side_pages());
        self.screens.pages().chain(beside).collect()
    }

    /// The page on the main screen and the one beside it.
    pub(crate) fn shown_pages(&self) -> [Option<Entity<PageView>>; 2] {
        [self.open_page(), self.side_page()]
    }

    /// The page that someone reads: the one beside the main screen when the keyboard is there or
    /// nothing else is in view.
    pub(crate) fn read_page(&self, window: &Window, cx: &App) -> Option<Entity<PageView>> {
        let [main, side] = self.shown_pages();
        let in_side = self.side_covers(window, cx) || self.side_has_keyboard(window, cx);
        side.filter(|_| in_side || main.is_none()).or(main)
    }

    /// Something else came on the screen.
    pub(crate) fn screen_changed(&mut self, cx: &mut Context<Self>) {
        self.look_at_open(cx);
        self.leave_drafts(cx);
        let shown = self.shown_pages();
        let is_shown = |page: &Entity<PageView>| shown.iter().flatten().any(|it| it == page);
        for page in self.wiki_pages().iter().filter(|it| !is_shown(it)) {
            if let Some(editor) = page.read(cx).editor.clone() {
                editor.update(cx, |it, cx| it.leave_live(cx));
            }
        }
    }

    /// Has sync keep fresh what is on the screen. The side panel was opened last.
    fn look_at_open(&self, cx: &App) {
        let Some(sync) = self.sync.as_ref().and_then(|it| it.wiki()) else {
            return;
        };
        if !self.has_tree_here() {
            return;
        }
        let [main, side] = self.shown_pages().map(|it| it.map(|it| it.read(cx)));
        // The one at the side was opened last, but a page that shows nothing yet comes first.
        let first = main.filter(|it| side.is_none() || it.waits_for_sync());
        let id = first.or(side).map(|it| it.id);
        if let Some(id) = id {
            sync.look(WikiCommand::Open(id));
        }
    }

    /// The pages on the screen hear it. The others read the copy when they come back, but one that is
    /// gone is gone everywhere.
    pub(crate) fn tell_pages(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        if let WikiEvent::SignIn = event {
            self.wiki.is_signed_out = true;
        }
        self.wiki.details.hear(event);
        let shown = self.shown_pages();
        let waits = |page: &Entity<PageView>| {
            let page = page.read(cx);
            page.trouble.is_some() || page.waits_for_sync()
        };
        let main_waits = shown[0].as_ref().is_some_and(waits);
        let is_for_all = matches!(
            event,
            WikiEvent::Gone(_)
                | WikiEvent::SignIn
                | WikiEvent::CantOpen(..)
                | WikiEvent::Unreadable { .. }
        );
        for page in self.wiki_pages() {
            // An open editor keeps up, also behind another screen.
            let is_edited = page.read(cx).editor.is_some();
            if is_for_all || is_edited || shown.contains(&Some(page.clone())) {
                page.update(cx, |page, cx| page.hear(event, cx));
            } else {
                page.update(cx, |page, cx| page.hear_hidden(event, cx));
            }
        }
        self.look_at_other(event, main_waits, cx);
        cx.notify();
    }

    /// Sync looks at one page at a time. When it has the main page that had to wait, it goes on with
    /// the one at the side. When that works again, it's the turn of a main page that didn't come.
    fn look_at_other(&self, event: &WikiEvent, main_waited: bool, cx: &App) {
        let [Some(main), Some(side)] = self.shown_pages() else {
            return;
        };
        let (main, side) = (main.read(cx).id, side.read(cx).id);
        let (WikiEvent::Changed(ids) | WikiEvent::Gone(ids)) = event else {
            // Sync tries again by itself.
            return;
        };
        if !main_waited || main == side {
            return;
        }
        if ids.contains(&main) {
            self.look_at_open(cx);
        } else if ids.contains(&side)
            && let Some(sync) = self.sync.as_ref().and_then(|it| it.wiki())
        {
            sync.look(WikiCommand::Open(main));
        }
    }

    /// The buttons at the right above it, where Jira has "Create".
    pub(crate) fn wiki_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let waiting = self.side_counts().0;
        let is_free = !self.shows_side() && self.panel.read(cx).item().is_none();
        // A page has it in its own row.
        let has_next = waiting > 0 && is_free && self.open_page().is_none();
        let next = has_next.then(|| {
            let next = side_panel::next(waiting, "Show what waits in the side panel");
            next.on_click(cx.listener(|shell, _, window, cx| shell.show_waiting(window, cx)))
                .into_any_element()
        });
        next.into_iter().chain(self.create_button(cx)).collect()
    }

    /// Below the screens in the sidebar, in the room that they leave.
    pub(crate) fn wiki_sidebar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tree = div().flex_1().min_h_0().child(self.wiki.tree.clone()?);
        let all = v_flex().size_full().child(tree);
        Some(all.children(self.wiki_problem(cx)).into_any_element())
    }

    /// Why nothing new comes from Confluence. The status bar says it of Jira.
    fn wiki_problem(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let why = self.wiki.problem.clone()?;
        let said = format!("Not up to date: {}", why.trim_end_matches('.'));
        let roles = cx.roles();
        let again = Button::new("sync-confluence")
            .link()
            .xsmall()
            .label("Try again")
            .accessibility_label("Try Confluence again")
            .on_click(cx.listener(|shell, _, _, _| {
                if let Some(sync) = shell.sync.as_ref().and_then(|it| it.wiki()) {
                    sync.look(WikiCommand::Now);
                }
            }));
        let row = h_flex()
            .id("confluence-problem")
            .role(Role::Status)
            .aria_label(format!("Confluence: {said}"))
            .test_support()
            .flex_shrink_0()
            .px_3()
            .py_1p5()
            .gap_1p5()
            .border_t_1()
            .border_color(roles.line)
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                Icon::new(IconName::TriangleAlert)
                    .xsmall()
                    .flex_shrink_0()
                    .text_color(roles.warning),
            )
            .child(div().flex_1().min_w_0().child(ui::name("problem", said)))
            .child(div().flex_shrink_0().child(again));
        Some(row.into_any_element())
    }
}
