//! Links in the text that someone is writing: finding what one goes to, how it shows, and what
//! happens with a pasted address.

use std::collections::HashMap;

use gpui_kit::{
    App, AppContext, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Anchor},
    editor::{LinkAs, Selection, web_address},
    edits::is_new,
    facts::{Fact, Facts},
    search,
    wiki::{
        Content, FileOf, FilesOf,
        find::quick,
        links::{link_to, part_of, to_part},
    },
};
use serde_json::Value;
use url::Url;

use super::{
    choices::{Choices, Row},
    copy::WikiCopy,
    edit::EditPage,
    edit_media::cancel,
    finder::Finder,
    links::look_of,
};
use crate::{
    panel::rich_text::{Around, Open},
    theme::ActiveRoles,
    ui::{chosen, problem},
};

/// How links to each site show, as someone chose it last.
const REMEMBERED: &str = "app.wiki_links";
/// Of each kind.
const MOST: usize = 6;
/// The headings of this many pages are read for `Title#words`.
const PAGES: usize = 3;

const WAYS: [(LinkAs, &str, &str); 4] = [
    (LinkAs::Words, "words", "Words"),
    (LinkAs::Title, "title", "Title"),
    (LinkAs::Card, "card", "Card"),
    (LinkAs::Embed, "embed", "Embed"),
];

fn host(url: &str) -> Option<String> {
    Some(Url::parse(url).ok()?.host_str()?.to_string())
}

impl EditPage {
    /// By the name of the site. `None` when they can't be read.
    fn ways(&self, cx: &App) -> Option<HashMap<String, String>> {
        let read = self.shell.read_with(cx, |shell, _| {
            let store = shell.copy.store.borrow();
            store.as_ref()?.setting(REMEMBERED).ok()
        });
        match read.ok()?? {
            Some(json) => serde_json::from_str(&json).ok(),
            None => Some(HashMap::new()),
        }
    }

    /// How a link to this site shows, when nobody chose anything for this one.
    fn way_of(&self, url: &str, cx: &App) -> LinkAs {
        // Only a site has titles: not `mailto:`, and not a part of the page itself.
        let Some(host) = host(url) else {
            return LinkAs::Words;
        };
        let name = self.ways(cx).and_then(|it| it.get(&host).cloned());
        let way = WAYS.iter().find(|it| Some(it.1) == name.as_deref());
        way.map_or(LinkAs::Title, |it| it.0)
    }

    fn remember_way(&self, url: &str, how: LinkAs, cx: &mut Context<Self>) {
        let Some((host, mut ways)) = host(url).zip(self.ways(cx)) else {
            return;
        };
        let way = WAYS
            .iter()
            .find(|it| it.0 == how)
            .map_or("title", |it| it.1);
        if ways.insert(host, way.into()).as_deref() == Some(way) {
            return;
        }
        let json = serde_json::to_string(&ways).unwrap_or_default();
        self.with_shell(move |shell, cx| shell.set(REMEMBERED, &json, cx), cx);
    }

    /// Copies the address of a heading in the text, or of the page.
    pub(super) fn copy_link(
        &self,
        heading: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchors = adf::anchors(&adf::read(&self.doc(cx))).into_iter();
        let mut headings = anchors.filter(|it| it.level.is_some());
        let heading = heading.and_then(|at| headings.nth(at));
        let shell = self.shell.clone();
        self.in_page(
            move |page, _, cx| {
                let name = heading.as_ref().map(|it| it.name.as_str());
                let Some(url) = page.link(name).filter(|_| !is_new(page.id)) else {
                    return page.say("This page gets a link when it is published", cx);
                };
                let said = match &heading {
                    Some(it) => format!("Copied a link to \"{}\"", it.words),
                    None => "Copied a link to this page, because no heading is above it".into(),
                };
                let _ = shell.update(cx, |shell, cx| shell.copy_text(url.into(), said, cx));
            },
            window,
            cx,
        );
    }

    /// The address that was just pasted gets the look that links to its site have. One step back
    /// makes it plain again.
    pub(super) fn name_pasted(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut how = self.way_of(url, cx);
        let editor = self.text.read(cx).editor();
        // Words of someone's own went over it, or it stands in code.
        let Some(over) = editor.pasted_link(url) else {
            return;
        };
        let is_alone = editor.is_alone(over);
        // In a sentence it stays in the line.
        if matches!(how, LinkAs::Card | LinkAs::Embed) && !(is_alone && editor.can_link_as(how)) {
            how = LinkAs::Title;
        }
        if how == LinkAs::Words {
            return;
        }
        self.text.update(cx, |text, cx| {
            // When it can't, the address stays as it is.
            let _ = text.change_page(window, cx, |it| it.put_link(over, url, how, ""));
        });
    }

    pub(super) fn open_link(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let site = self.page.read_with(cx, |page, _| page.site.clone()).ok();
        let Some(name) = site.and_then(|site| part_of(&url, self.id, &site)) else {
            let Ok(around) = self.page.read_with(cx, |page, _| page.around.clone()) else {
                return;
            };
            let open = Open::Link(url.into());
            return window.defer(cx, move |window, cx| (around.open)(&open, window, cx));
        };
        let doc = self.doc(cx);
        let all = adf::anchors(&adf::read(&doc));
        // An anchor goes before a heading with the same name, as when reading.
        let named = all.iter().filter(|it| it.name == name);
        match named.min_by_key(|it| it.level.is_some()) {
            Some(it) => {
                let block = block_in(&doc, it.block);
                self.text.update(cx, |text, cx| text.go_to_block(block, cx));
            }
            None => self.say(
                "The part that this link goes to isn't on the page any more",
                cx,
            ),
        }
    }

    pub(super) fn ask_link(
        &mut self,
        over: Selection,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let this = cx.entity();
        // The main window can be busy with this now.
        window.defer(cx, move |window, cx| {
            let (finder, index) = {
                let shell = shell.read(cx);
                (shell.wiki.finder.clone(), shell.board_area.clone())
            };
            finder.update(cx, |it, cx| it.start(cx));
            let form =
                cx.new(|cx| LinkForm::new(this, over, url, (finder, shell, index), window, cx));
            let about = form.clone().into_any().downgrade();
            let editor = form.read(cx).editor.clone();
            editor.update(cx, |it, _| it.asks = Some(about));
            let list = form.read(cx).list.clone();
            let title = match form.read(cx).url_was.is_some() {
                true => "Change link",
                false => "Link",
            };
            window.open_dialog(cx, move |dialog, _, cx| {
                dialog
                    .bg(cx.roles().menu)
                    .title(title)
                    .w(px(520.))
                    .entrance(DialogEntrance::None)
                    .overlay_closable(false)
                    .on_ok(|_, _, _| false)
                    .child(form.clone())
            });
            window.defer(cx, move |window, cx| {
                list.update(cx, |list, cx| list.focus(window, cx));
            });
        });
    }
}

/// What the list looks through.
struct Sources {
    page: u64,
    copy: WikiCopy,
    finder: Entity<Finder>,
    shell: Entity<crate::shell::Shell>,
    board: Entity<crate::board::BoardArea>,
    around: Option<std::rc::Rc<Around>>,
    /// Where a link that someone changes goes now.
    now: Option<String>,
    /// Places on the page itself.
    parts: Vec<Anchor>,
    files: Vec<FileOf>,
}

/// Which block of the document this one is, because a caption is read as one of its own.
fn block_in(doc: &Value, read: usize) -> usize {
    let mut before = 0;
    let blocks = doc["content"].as_array().into_iter().flatten();
    let ends = blocks.map(|it| {
        let parts = it["content"].as_array().into_iter().flatten();
        before += 1 + parts.filter(|it| it["type"] == "caption").count();
        before
    });
    ends.take_while(|end| *end <= read).count()
}

fn part_row(it: &Anchor, url: String, about: SharedString) -> Row<String> {
    let (icon, title) = match it.level {
        Some(_) => (IconName::Heading, it.words.clone()),
        None => (IconName::Bookmark, it.name.clone()),
    };
    Row {
        icon,
        title: title.into(),
        about,
        what: url,
    }
}

fn own_part(it: &Anchor) -> Row<String> {
    part_row(it, to_part(&it.name), "On this page".into())
}

fn has(it: &Anchor, words: &str) -> bool {
    let text = search::fold(if it.level.is_some() {
        &it.words
    } else {
        &it.name
    });
    words.split_whitespace().all(|word| text.contains(word))
}

impl Sources {
    /// The address that a link has can always stay, also when nothing is there any more.
    fn look(&self, typed: &str, cx: &App) -> Vec<Row<String>> {
        let mut rows = self.find(typed, cx);
        if let Some(now) = self.now.as_ref().filter(|it| *it == typed)
            && !rows.iter().any(|it| it.what == *now)
        {
            let row = Row {
                icon: IconName::Link,
                title: now.clone().into(),
                about: "Where it goes now".into(),
                what: now.clone(),
            };
            rows.insert(0, row);
        }
        rows
    }

    /// Best first: an address, the headings of this page, and then what is in Confluence and Jira.
    fn find(&self, typed: &str, cx: &App) -> Vec<Row<String>> {
        let mut rows = Vec::new();
        if let Some(url) = web_address(typed) {
            let title = self.around.as_ref().and_then(|it| (it.title)(&url));
            rows.push(Row {
                icon: IconName::Globe,
                title: title.map_or(url.clone().into(), |it| it.text.into()),
                about: "Address".into(),
                what: url,
            });
            return rows;
        }
        let finder = self.finder.read(cx);
        let (site, known) = (&finder.site, finder.known());
        if let Some((title, words)) = typed.split_once('#') {
            let words = search::fold(words);
            let title = title.trim();
            if title.is_empty() {
                // As it is in an address.
                let name = part_of(typed, self.page, site);
                let (exact, others): (Vec<_>, Vec<_>) = self
                    .parts
                    .iter()
                    .filter(|it| Some(&it.name) == name.as_ref() || has(it, &words))
                    .partition(|it| Some(&it.name) == name.as_ref());
                let all = exact.into_iter().chain(others);
                rows.extend(all.map(own_part));
                return rows;
            }
            // The title of a page can have a `#` too, so that goes on below.
            let read = self.copy.read(|store| {
                let mut all = Vec::new();
                let Some(known) = known else { return Ok(all) };
                for (id, _) in quick(store, known, title, PAGES)?.content {
                    let text = store.text(id)?;
                    let blocks = text.map_or(Vec::new(), |it| adf::read(&it.doc));
                    all.push((id, adf::anchors(&blocks)));
                }
                Ok(all)
            });
            for (id, parts) in read.ok().flatten().unwrap_or_default() {
                let page = known.and_then(|known| {
                    let it = known.get(id)?;
                    Some((it, &known.space(it.space)?.key))
                });
                let Some((page, key)) = page else {
                    continue;
                };
                for part in parts.iter().filter(|it| has(it, &words)) {
                    let url = link_to(site, key, page, Some(&part.name), None);
                    let about = format!("On {}", page.title);
                    rows.extend(url.map(|url| part_row(part, url.into(), about.into())));
                }
            }
        }
        let words = search::fold(typed);
        if !typed.is_empty() {
            rows.extend(self.own_parts(&words, MOST));
        }
        if let Some(known) = known {
            let found = self.copy.read(|store| quick(store, known, typed, MOST));
            let found = found.ok().flatten().unwrap_or_default();
            rows.extend(found.content.iter().filter_map(|(id, _)| {
                let it = known.get(*id)?;
                let space = known.space(it.space)?;
                let (icon, kind) = look_of(it.kind, it.live);
                Some(Row {
                    icon,
                    title: title_of(it),
                    about: format!("{kind} in {}", space.name).into(),
                    what: link_to(site, &space.key, it, None, None)?.into(),
                })
            }));
            if !typed.is_empty() {
                rows.extend(self.items(typed, cx));
            }
            let own = self.files.iter().filter(|it| {
                let name = search::fold(&it.name);
                !typed.is_empty() && words.split_whitespace().all(|word| name.contains(word))
            });
            let others = found
                .files
                .iter()
                .filter_map(|(at, _)| known.files.get(*at));
            let others = others.filter(|it| it.page != self.page);
            rows.extend(own.chain(others).take(MOST).filter_map(|it| {
                let on = known.get(it.page).map(|it| it.title.as_str());
                Some(Row {
                    icon: IconName::Paperclip,
                    title: it.name.clone().into(),
                    about: on.map_or("File".into(), |on| format!("File on {on}").into()),
                    what: address_of_file(site, it)?,
                })
            }));
            rows.extend(found.people.iter().filter_map(|(id, _)| {
                Some(Row {
                    icon: IconName::User,
                    title: known.person(id)?.to_string().into(),
                    about: "Person".into(),
                    what: format!("{site}/wiki/people/{id}"),
                })
            }));
        } else if !typed.is_empty() {
            rows.extend(self.items(typed, cx));
        }
        if typed.is_empty() {
            rows.extend(self.own_parts("", MOST));
        }
        rows
    }

    fn own_parts(&self, words: &str, most: usize) -> impl Iterator<Item = Row<String>> {
        let parts = self
            .parts
            .iter()
            .filter(move |it| has(it, words))
            .take(most);
        parts.map(own_part)
    }

    /// Work items.
    fn items(&self, typed: &str, cx: &App) -> Vec<Row<String>> {
        let store = self.shell.read(cx).copy.store.borrow();
        let (Some(store), Some(index)) = (store.as_ref(), self.board.read(cx).index()) else {
            return Vec::new();
        };
        let site = &self.finder.read(cx).site;
        let hits = search::find(typed, index, store, MOST).unwrap_or_default();
        // Without a key there is no address yet.
        let hits = hits.into_iter().filter(|it| !is_new(it.id));
        let rows = hits.filter_map(|it| {
            let item = index.item(it.id)?;
            Some(Row {
                icon: IconName::SquareCheck,
                title: summary(item).into(),
                about: format!("Work item {}", item.key).into(),
                what: format!("{site}/browse/{}", item.key),
            })
        });
        rows.collect()
    }
}

fn summary(item: &Facts) -> String {
    match item.get("summary") {
        Some(Fact::Text(it)) => it.to_string(),
        _ => item.key.to_string(),
    }
}

fn title_of(it: &Content) -> SharedString {
    super::drafts::untitled(&it.title)
}

/// Confluence opens a file on the page that has it.
fn address_of_file(site: &jirst_core::site::SiteUrl, file: &FileOf) -> Option<String> {
    let mut url = Url::parse(&site.to_string()).ok()?;
    url.set_path("/wiki/pages/viewpageattachments.action");
    let id = file.id.trim_start_matches("att");
    url.query_pairs_mut()
        .append_pair("pageId", &file.page.to_string())
        .append_pair("preview", &format!("/{}/{id}/{}", file.page, file.name));
    Some(url.into())
}

struct LinkForm {
    editor: Entity<EditPage>,
    over: Selection,
    url_was: Option<String>,
    list: Entity<ListState<Choices<String>>>,
    words: Entity<InputState>,
    /// How it shows, once that is clear. Until then, as links to that site do.
    how: Option<LinkAs>,
    /// More than words is selected, and it stays when nobody writes something else.
    keeps: bool,
    /// Someone pressed one, so it is kept for this site.
    is_chosen: bool,
    /// What can be there.
    offers: Vec<LinkAs>,
    problem: Option<SharedString>,
    _hears: [Subscription; 3],
}

impl LinkForm {
    fn new(
        editor: Entity<EditPage>,
        over: Selection,
        url: Option<String>,
        (finder, shell, board): (
            Entity<Finder>,
            Entity<crate::shell::Shell>,
            Entity<crate::board::BoardArea>,
        ),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LinkForm {
        let (sources, words, how, keeps, offers) = {
            let it = editor.read(cx);
            let text = it.text.read(cx).editor();
            let is_wide = over.anchor.text != over.head.text;
            let words = text.words_in(over);
            let card = text.card_at(over.anchor.text);
            // A title is one letter to the text, and so is a card.
            let is_title = url.is_some() && words.is_none();
            let keeps = words.is_none() && url.is_none() && over.anchor != over.head;
            let how = match (&card, is_title) {
                (Some((_, how)), _) => Some(*how),
                (None, true) => Some(LinkAs::Title),
                // What someone selected stays.
                (None, false) => (keeps || words.is_some()).then_some(LinkAs::Words),
            };
            let offers = WAYS.iter().map(|it| it.0);
            let offers = offers.filter(|it| match is_wide {
                true => *it == LinkAs::Words,
                false => text.can_link_as(*it) || Some(*it) == how,
            });
            let id = it.id;
            let files = it.copy.read(|store| store.file_rows(FilesOf::Page(id)));
            let files = files.ok().flatten().unwrap_or_default().into_iter();
            let sources = Sources {
                page: id,
                copy: it.copy.clone(),
                finder: finder.clone(),
                shell,
                board,
                around: it.page.read_with(cx, |page, _| page.around.clone()).ok(),
                now: url.clone(),
                parts: adf::anchors(&adf::read(&it.doc(cx))),
                files: files.filter(|it| !it.is_new()).map(|it| it.file).collect(),
            };
            (
                sources,
                words.unwrap_or_default(),
                how,
                keeps,
                offers.collect(),
            )
        };
        let news = finder.clone();
        let empty = move |cx: &App| -> SharedString {
            let finder = news.read(cx);
            match finder.known() {
                None if finder.has_failed => super::first_publish::CANT_READ.into(),
                None => "Looking…".into(),
                Some(known) if !known.is_whole => {
                    "Nothing found yet. Jirst is still copying Confluence".into()
                }
                _ => "Nothing found. You can paste an address here too".into(),
            }
        };
        let this = cx.weak_entity();
        let choose = move |row: Row<String>, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.finish(row, window, cx));
        };
        let look = move |typed: &str, cx: &App| sources.look(typed, cx);
        let choices = Choices::new(Box::new(look), Box::new(empty), choose, cx);
        let list = cx.new(|cx| ListState::new(choices, window, cx).searchable(true));
        if let Some(url) = &url {
            list.update(cx, |list, cx| list.set_query(url, window, cx));
        }
        // The address itself says nothing about what someone wants to call it.
        let words = match url.as_deref() == Some(words.as_str()) {
            true => String::new(),
            false => words,
        };
        let words = cx.new(|cx| {
            let hint = match keeps {
                true => "What is selected, when this is empty",
                false => "The title, when this is empty",
            };
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(words)
        });
        let hears = [
            cx.observe(&list, |_, _, cx| cx.notify()),
            cx.observe_in(&finder, window, |this: &mut Self, _, window, cx| {
                this.list
                    .update(cx, |list, cx| Choices::look_again(list, window, cx));
            }),
            cx.subscribe_in(&words, window, |this: &mut Self, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.finish_chosen(window, cx);
                }
            }),
        ];
        LinkForm {
            editor,
            over,
            url_was: url,
            list,
            words,
            how,
            keeps,
            is_chosen: false,
            offers,
            problem: None,
            _hears: hears,
        }
    }

    /// How it shows when it goes here.
    fn how_for(&self, url: Option<&str>, cx: &App) -> LinkAs {
        // A part of the page itself has no title, and an email address neither.
        if url.is_some_and(|it| host(it).is_none()) {
            return LinkAs::Words;
        }
        let way = || url.map_or(LinkAs::Title, |url| self.editor.read(cx).way_of(url, cx));
        let how = self.how.unwrap_or_else(way);
        match self.offers.contains(&how) {
            true => how,
            false if self.offers.contains(&LinkAs::Title) => LinkAs::Title,
            false => LinkAs::Words,
        }
    }

    fn finish_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.list.read(cx).delegate().chosen().cloned();
        match row {
            Some(row) => self.finish(row, window, cx),
            None => {
                self.problem = Some("Choose what it goes to first".into());
                self.list.update(cx, |list, cx| list.focus(window, cx));
                cx.notify();
            }
        }
    }

    fn finish(&mut self, row: Row<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (over, url) = (self.over, row.what);
        let how = self.how_for(Some(&url), cx);
        let words = self.words.read(cx).value().trim().to_string();
        let words = match words.is_empty() && !self.keeps {
            true => row.title.to_string(),
            false => words,
        };
        let is_chosen = self.is_chosen;
        let done = self.editor.update(cx, |it, cx| {
            let done = it.text.update(cx, |text, cx| {
                text.change_page(window, cx, |it| it.put_link(over, &url, how, &words))
            });
            if done.is_ok() && is_chosen {
                it.remember_way(&url, how, cx);
            }
            done
        });
        match done {
            Ok(()) => window.close_dialog(cx),
            Err(_) => self.problem = Some("A link can't show like this in this place".into()),
        }
        cx.notify();
    }
}

impl Render for LinkForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &'static str| {
            let line = div().text_sm().font_weight(FontWeight::SEMIBOLD);
            line.child(text)
        };
        let url = self
            .list
            .read(cx)
            .delegate()
            .chosen()
            .map(|it| it.what.clone());
        let how = self.how_for(url.as_deref(), cx);
        let has_no_title = url.as_ref().is_some_and(|it| host(it).is_none());
        let ways = WAYS.iter().filter(|it| self.offers.contains(&it.0));
        let ways = ways.map(|(way, id, words)| {
            let (way, is_on) = (*way, how == *way);
            chosen(
                Button::new(SharedString::from(format!("link-as-{id}"))),
                is_on,
                cx,
            )
            .toggled(is_on)
            .small()
            .label(*words)
            .accessibility_label(format!("Show as: {words}"))
            .when(has_no_title && way != LinkAs::Words, |it| {
                it.disabled(true)
                    .tooltip("This has no title to show, so it shows as words")
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                (this.how, this.is_chosen, this.problem) = (Some(way), true, None);
                cx.notify();
            }))
        });
        let ways: Vec<_> = ways.collect();
        let list = List::new(&self.list).search_placeholder("Search, or paste an address");
        let list = div()
            .id("link-targets")
            .test_support()
            // It keeps its height, so nothing moves while someone types.
            .h(px(260.))
            .border_1()
            .border_color(cx.roles().line)
            .rounded(cx.theme().radius)
            .child(list.p_1());
        let is_words = how == LinkAs::Words;
        let words = Input::new(&self.words)
            .id("link-words")
            .aria_label("Words")
            .disabled(!is_words);
        let about = match how {
            LinkAs::Words => "The words that you choose.",
            LinkAs::Title => "The title of what it goes to, also after that changes.",
            LinkAs::Card => "A block with the title and more about it.",
            LinkAs::Embed => "A block with what it goes to in it.",
        };
        let small = div().text_xs().text_color(cx.roles().text_muted);
        let why = self.problem.clone().map(|it| problem(it, cx));
        v_flex()
            .gap_4()
            .child(v_flex().gap_1().child(label("Goes to")).child(list))
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Show as"))
                    .child(h_flex().flex_wrap().gap_2().children(ways))
                    .child(small.child(about)),
            )
            .child(v_flex().gap_1().child(label("Words")).child(words))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().min_h_10().children(why))
                    .child(cancel())
                    .child(
                        Button::new("put-link")
                            .primary()
                            .label(match self.url_was.is_some() {
                                true => "Save",
                                false => "Insert",
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.finish_chosen(window, cx)),
                            ),
                    ),
            )
    }
}
