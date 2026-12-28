//! Work items made from the words of a page, and the links to them that the page gets.

use std::collections::BTreeMap;

use gpui_kit::{
    App, Context, WeakEntity, Window, actions,
    assets::IconName,
    component::{Sizable, button::Button},
    prelude::*,
};
use jirst_core::{
    edits::{Change, Step, is_new},
    wiki::{
        comments::{Words, letters},
        edits::{Why, WikiEdit},
        jira::{FromPage, ItemLink, Line, lines_around, on_one_line},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, json};

use super::{actions::plainly, keys::Keys, page::PageView, side::Side};
use crate::{
    create::Start,
    fields::text::LONGEST,
    palette::Command,
    shell::Shell,
    shortcuts::{self, Group, Shortcut},
};

/// More rows than this aren't made at once. Jirst only takes the first.
const MOST: usize = 100;
const NAME: &str = "Create a work item from the selected words";
const NO_WORDS: &str = "Select some text first. Words in a code block can't get a link";
const ONE: &str = "secondary-alt-i";

actions!(work_items_of_a_page, [MakeItem]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Work items of a page",
        shortcuts: &[Shortcut {
            name: NAME,
            side: Some(Side::Confluence),
            place: shortcuts::Place::Main,
            keys: &[ONE],
            action: || Box::new(MakeItem),
        }],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &MakeItem, window, cx| {
            shell.in_comments(PageView::make_item, window, cx);
        }))
    },
};

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let mut pages = shell.shown_pages().into_iter().flatten();
    let can_make = pages.any(|it| {
        let page = it.read(cx);
        page.can_have_comments() && page.reader.read(cx).selection(cx).is_some()
    });
    let command = Command {
        name: NAME.into(),
        icon: IconName::Plus,
        keys: Some(ONE),
        run: |shell, window, cx| shell.in_comments(PageView::make_item, window, cx),
    };
    can_make.then_some(command).into_iter().collect()
}

/// Above the selected words.
pub fn button(page: &WeakEntity<PageView>) -> Button {
    let (page, keys) = (page.clone(), shortcuts::spoken(ONE));
    Button::new("make-item")
        .small()
        .icon(IconName::Plus)
        .label("Create work item")
        .tooltip(format!("Create a work item from these words ({keys})"))
        .on_click(move |_, window, cx| {
            let _ = page.update(cx, |page, cx| page.make_item(window, cx));
        })
}

/// Where a new work item comes from. It stays in the dialog, also after a restart.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub from: FromPage,
    pub title: String,
    url: Option<String>,
    /// The rows of the table or list around the words, and whether each gets a work item.
    pub rows: Vec<(Line, bool)>,
    /// There are more rows than [`MOST`].
    is_cut: bool,
    /// One for each ticked row, instead of one for the words.
    pub is_each: bool,
}

impl Origin {
    pub fn ticked(&self) -> impl Iterator<Item = (FromPage, String)> {
        let page = self.from.page;
        let rows = self.rows.iter().filter(|it| it.1);
        rows.map(move |(line, _)| {
            let words = line.words.clone();
            (FromPage { page, words }, fitting(&line.summary))
        })
    }

    pub fn each_label(&self) -> String {
        let count = self.rows.len();
        match self.is_cut {
            true => format!("One for each of the first {count} rows"),
            false => format!("One for each of these {count} rows"),
        }
    }
}

/// As much as a summary can have.
fn fitting(text: &str) -> String {
    let cut: String = text.chars().take(LONGEST).collect();
    cut.trim_end().into()
}

/// What an edit puts in a page, such as "The link to AB-1".
pub fn named(edit: &WikiEdit) -> String {
    let links = edit.item_links();
    match &*links {
        [one] => format!("the link to {}", key_of(one)),
        _ => format!("links to {} work items", links.len()),
    }
}

fn key_of(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

/// The work item is there, and its link isn't.
pub fn not_linked(edit: &WikiEdit, why: &Why) -> String {
    let links = edit.item_links();
    match &*links {
        [one] => format!(
            "{} is in Jira, but its link isn't on this page: {why}",
            key_of(one)
        ),
        _ => format!(
            "{} work items are in Jira, but their links aren't on this page: {why}",
            links.len()
        ),
    }
}

impl PageView {
    /// The words that have a work item, and whose link isn't in the text: it waits for a key or for
    /// Confluence, or Confluence refused it.
    fn words_with_item(&self) -> Option<Vec<Words>> {
        let mut all = {
            let store = self.jira.store.borrow();
            store.as_ref()?.words_waiting(self.id).ok()?
        };
        let queued = self.copy.read(|store| store.words_to_link(self.id));
        all.extend(queued.ok()??);
        Some(all)
    }

    fn make_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.reader.read(cx).selected_letters(cx);
        let (Some(selected), Some(text)) = (selected, &self.text) else {
            return self.say(NO_WORDS, cx);
        };
        if is_new(self.id) {
            return self.say("Publish this page first", cx);
        }
        if selected.all != letters(&text.doc) {
            return self.say(
                "Jirst can't tell where these words are in this page, so it can't link them. \
                 Copy them into a new work item",
                cx,
            );
        }
        let words = selected.range.and_then(|range| {
            let words = Words::select(&text.doc, range)?;
            // Without the spaces around them.
            let range = words.letters(&text.doc)?;
            Some((words, range))
        });
        let Some((words, range)) = words else {
            return self.say(NO_WORDS, cx);
        };
        let summary = fitting(&on_one_line(&text.doc, &range));
        // Not knowing it could make the same work item twice.
        let Some(coming) = self.words_with_item() else {
            return self.say("Jirst can't read its local copy now. Try again", cx);
        };
        let mut lines = lines_around(&text.doc, &range, &coming, &self.site);
        let is_cut = lines.len() > MOST;
        lines.truncate(MOST);
        let is_in = |line: &Line| {
            let at = line.words.letters(&text.doc);
            at.is_some_and(|at| at.start < range.end && range.start < at.end)
        };
        // Who selects several rows means those.
        let is_each = lines.iter().filter(|it| is_in(it)).count() > 1;
        let rows = lines.into_iter().map(|line| {
            let is_on = !line.has_item && (!is_each || is_in(&line));
            (line, is_on)
        });
        let title = self.about.as_ref().map(|it| it.content.title.clone());
        let origin = Origin {
            from: FromPage {
                page: self.id,
                words,
            },
            title: title.unwrap_or_default(),
            url: self.url().map(String::from),
            rows: rows.collect(),
            is_cut,
            is_each,
        };
        self.with_shell(
            move |shell, window, cx| shell.make_from_page(origin, summary, window, cx),
            window,
            cx,
        );
    }
}

impl Shell {
    fn make_from_page(
        &mut self,
        origin: Origin,
        summary: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creating.is_some() {
            self.say("Finish or discard this new work item first".into(), cx);
        }
        let start = Start {
            fields: Map::from_iter([("summary".to_string(), json!(summary))]),
            page: Some(origin),
            ..Start::default()
        };
        self.create(start, window, cx);
    }

    /// The link from a new work item back to its page. Not where this person can't link.
    pub(crate) fn link_to_page(&self, page: &Origin, space: &str) -> Option<Step> {
        let may = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|it| it.may(space).ok()?)
        };
        let change = Change::WebLink {
            id: None,
            url: page.url.clone()?,
            title: page.title.clone(),
        };
        may.is_none_or(|it| it.link).then_some(Step {
            item: 0,
            change,
            after: Vec::new(),
        })
    }

    /// Remembers which words get a link, before the work items are there.
    pub(crate) fn expect_links(&self, all: &[(u64, FromPage)]) -> Result<(), String> {
        match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.link_later(all).map_err(|error| error.to_string()),
            None => Err("Jirst is closing".into()),
        }
    }

    pub(crate) fn forget_links(&self, items: &[u64]) {
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            // What stays has no work item, and goes with the next ones.
            let _ = store.forget_links(items);
        }
    }

    /// Gives Confluence the links to the work items that Jira has now. A link that can't go now
    /// waits, and giving it twice does nothing.
    pub(crate) fn link_made_items(&mut self, cx: &mut Context<Self>) {
        let ready = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|it| it.links_ready().ok())
        };
        let mut pages: BTreeMap<u64, Vec<ItemLink>> = BTreeMap::new();
        for link in ready.into_iter().flatten() {
            pages.entry(link.from.page).or_default().push(link);
        }
        for (page, links) in pages {
            let items: Vec<u64> = links.iter().map(|it| it.item).collect();
            let site = self.session().credentials.site.clone();
            let linking = self.change_around(
                page,
                move |store, now| plainly(store.link_items(&links, &site, now).map(Ok)),
                cx,
            );
            cx.spawn(async move |shell, cx| {
                if linking.await.is_ok() {
                    let _ = shell.update(cx, |shell, _| shell.forget_links(&items));
                }
            })
            .detach();
        }
    }
}
