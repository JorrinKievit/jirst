//! "Import files…": pages from Word, HTML and Markdown. First a list of what is in the files, what
//! will be lost and which titles change. Then drafts, or pages that are published at once.

#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, Render, Role, ScrollHandle,
    SharedString, Task, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::Escape,
        list::{List, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::{
    Kind, WikiEvent,
    edits::{ImportDone, ImportTo, MakeAs, Spot, titles_of},
    import::{Imported, MOST_AT_ONCE, read_many},
};

use super::{
    copy::WikiCopy,
    create::Below,
    details::scroll_with,
    edit::NOT_NOW,
    finder::Finder,
    first_publish::{Chose, Places, Spotted},
    links::How,
    move_dialog::place_line,
    page::Where,
    pick,
    tree_menu::part,
};
use crate::{
    message::Notification,
    new_files::{self, has_ending},
    panel::date_text,
    releases::done,
    shell::{Shell, thousands},
    theme::{ActiveRoles, ring},
    ui::{chosen, name, problem},
};

/// More pages than this aren't in the list, but they do come along.
const MOST_LINES: usize = 300;

/// Whether this is a file that is nearly always meant as a page.
pub(super) fn is_text(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    has_ending(&name, &["docx", "html", "htm", "md", "markdown"])
}

/// A page at the top of a file, with what is below it.
struct Top {
    page: Imported,
    is_on: bool,
}

/// A file that isn't a page.
struct Wrong {
    file: SharedString,
    why: SharedString,
}

struct Line {
    title: SharedString,
    level: usize,
    /// Its place in the tops, for the first one of each.
    top: Option<usize>,
    /// The title that it gets, when that is another one.
    becomes: Option<SharedString>,
    left_out: Option<SharedString>,
}

enum Stage {
    Reading,
    Choosing,
    Storing,
}

pub struct ImportForm {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    finder: Entity<Finder>,
    me: String,
    to: Spotted,
    /// The list, when someone chooses another place.
    places: Option<Entity<ListState<Places>>>,
    change: FocusHandle,
    yes: FocusHandle,
    stage: Stage,
    tops: Vec<Top>,
    wrong: Vec<Wrong>,
    /// What the list shows. Worked out when something is chosen.
    lines: Vec<Line>,
    /// How many pages come along.
    count: usize,
    /// The title of the page above all of them.
    group: Option<String>,
    publishes: bool,
    /// `None` until someone chooses it: several are, and one isn't, as in Confluence.
    only_me: Option<bool>,
    problem: Option<SharedString>,
    working: Task<()>,
    scroll: ScrollHandle,
    /// Of the list when there is nothing to choose in it.
    reasons: FocusHandle,
}

impl Shell {
    /// Has someone choose files, and shows what is in them.
    pub(super) fn choose_import(
        &mut self,
        below: Option<Below>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choosing = new_files::choose(cx);
        cx.spawn_in(window, async move |shell, cx| {
            let paths = choosing.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                if !paths.is_empty() {
                    shell.import_files(paths, below, window, cx);
                }
            });
        })
        .detach();
    }

    /// The same with these files or folders, such as those that someone dropped.
    pub(super) fn import_files(
        &mut self,
        paths: Vec<PathBuf>,
        below: Option<Below>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(below) = below.or_else(|| self.below_here(cx)) else {
            let why = "Open a space first. Jirst may still be copying Confluence.";
            return self.say(why.into(), cx);
        };
        if !below.space.may_make(Kind::Page) {
            return self.say(format!("You can't make a page in {}", below.space.name), cx);
        }
        if paths.len() > MOST_AT_ONCE {
            return self.say(format!("Choose at most {MOST_AT_ONCE} files at once."), cx);
        }
        let parent = below.parent.as_ref().map(|it| it.0);
        let parent = parent.map(|id| self.wiki.copy.read(|store| store.content(id)));
        let parent = match parent {
            Some(Ok(Some(Some(it)))) => Some(it),
            Some(_) => return self.say(NOT_NOW.into(), cx),
            None => None,
        };
        let finder = self.wiki.finder.clone();
        finder.update(cx, |finder, cx| finder.start(cx));
        let shell = cx.weak_entity();
        let form = cx.new(|cx| {
            let mut form = ImportForm {
                shell,
                copy: self.wiki.copy.clone(),
                finder,
                me: self.session().account.account_id.clone(),
                to: Spotted::new(below.space, parent.as_ref()),
                places: None,
                change: cx.focus_handle(),
                yes: cx.focus_handle(),
                stage: Stage::Reading,
                tops: Vec::new(),
                wrong: Vec::new(),
                lines: Vec::new(),
                count: 0,
                group: None,
                publishes: false,
                only_me: None,
                problem: None,
                working: Task::ready(()),
                scroll: ScrollHandle::new(),
                reasons: cx.focus_handle().tab_stop(true),
            };
            form.read(paths, window, cx);
            form
        });
        pick::dialog("Import files".into(), 560., form.clone(), window, cx);
        window.defer(cx, move |window, cx| {
            form.update(cx, |form, cx| form.yes.focus(window, cx));
        });
    }

    /// They are in the copy now, so every screen shows them.
    fn are_imported(
        &mut self,
        done_: &ImportDone,
        to: &ImportTo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_wiki(WikiEvent::Tree(to.space), cx);
        self.send_wiki_edits(cx);
        let count = match done_.count {
            1 => "1 page".to_string(),
            count => format!("{} pages", thousands(count as u64)),
        };
        let said = match (to.publish, &done_.drafts) {
            (_, Some(why)) => {
                let text = format!("{why}. What isn't published is a draft in the tree.");
                Notification::error(text)
                    .title(format!("Imported {count}, but not all are published"))
                    .stays()
            }
            (true, None) => {
                done(format!("Imported {count}")).message("Jirst is sending them to Confluence")
            }
            (false, None) => done(format!("Imported {count}")).message(match done_.count {
                1 => "It is a draft that only you can see",
                _ => "They are drafts that only you can see",
            }),
        };
        self.notify(said, cx);
        match to.publish {
            true => self.open_content(done_.first, None, How::Here, Where::Main, window, cx),
            // To look at it, and to publish it from there.
            false => self.edit_content(done_.first, window, cx),
        }
    }
}

/// How many pages this is, with what is below it.
fn count_of(page: &Imported) -> usize {
    1 + page.children.iter().map(count_of).sum::<usize>()
}

fn file_name(path: &Path) -> SharedString {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned().into()
}

impl ImportForm {
    fn read(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<_> = paths.iter().map(|it| file_name(it)).collect();
        let reading = cx.background_spawn(async move { read_many(&paths) });
        self.working = cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.stage = Stage::Choosing;
                match read {
                    Ok(all) => {
                        for (file, read) in names.into_iter().zip(all) {
                            match read {
                                Ok(pages) => this.tops.extend(
                                    pages.into_iter().map(|page| Top { page, is_on: true }),
                                ),
                                Err(why) => this.wrong.push(Wrong {
                                    file,
                                    why: why.to_string().into(),
                                }),
                            }
                        }
                    }
                    Err(why) => this.problem = Some(why.to_string().into()),
                }
                this.look(cx);
            });
        });
    }

    fn only_me(&self) -> bool {
        self.only_me.unwrap_or(self.group.is_some())
    }

    /// Works out the titles, and whether they can go there.
    fn look(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let on = self.tops.iter().filter(|it| it.is_on);
        self.count = on.clone().map(|it| count_of(&it.page)).sum();
        let is_group = on.clone().count() > 1;
        self.group = is_group.then(|| format!("Imported {}", date_text(Utc::now())));
        let mut titles: Vec<String> = self.group.iter().cloned().collect();
        on.for_each(|it| titles_of(std::slice::from_ref(&it.page), &mut titles));
        let spot = Spot {
            make: MakeAs::Page,
            space: self.to.space.id,
            parent: self.to.parent.as_ref().map(|it| it.0),
        };
        let publishes = self.publishes;
        let read = self.copy.read(|store| {
            let free = store.free_titles(spot.space, &titles)?;
            let first = free.first().filter(|_| publishes);
            let why = first.map(|title| store.why_not_there(0, title, &spot));
            Ok((free, why.transpose()?.flatten()))
        });
        let (free, why) = match read {
            Ok(Some((free, why))) => (free, why.map(SharedString::from)),
            _ => (titles.clone(), Some(NOT_NOW.into())),
        };
        self.problem = why;
        let mut free = free.into_iter();
        if self.group.is_some() {
            self.group = free.next();
        }
        self.lines.clear();
        for (at, top) in self.tops.iter().enumerate() {
            let free = top.is_on.then_some(&mut free);
            add_lines(&top.page, (0, Some(at)), free, &mut self.lines);
        }
    }

    fn choose_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.weak_entity();
        let chose: Chose = Rc::new(move |to, window: &mut Window, cx: &mut App| {
            let _ = form.update(cx, |form, cx| form.chose(to, window, cx));
        });
        let finder = self.finder.read(cx);
        let mut places = Places::new(Kind::Page, self.to.space.id, Vec::new(), finder, chose);
        let tree = self.copy.read(|store| store.tree(self.to.space.id));
        places.tree = tree.ok().flatten().map(|it| it.rows).unwrap_or_default();
        places.look();
        let list = cx.new(|cx| ListState::new(places, window, cx).searchable(true));
        list.update(cx, |list, cx| list.focus(window, cx));
        self.places = Some(list);
        cx.notify();
    }

    fn chose(&mut self, to: Option<Spotted>, window: &mut Window, cx: &mut Context<Self>) {
        self.places = None;
        match to {
            Some(to) => {
                self.to = to;
                self.look(cx);
                self.yes.focus(window, cx);
            }
            None => self.change.focus(window, cx),
        }
        cx.notify();
    }

    fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Choosing)
            && self.places.is_none()
            && self.problem.is_none()
            && self.count > 0
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Something can have changed since the last look.
        self.look(cx);
        if !self.is_ready() {
            return;
        }
        let to = ImportTo {
            space: self.to.space.id,
            parent: self.to.parent.as_ref().map(|it| it.0),
            group: self
                .group
                .is_some()
                .then(|| format!("Imported {}", date_text(Utc::now()))),
            publish: self.publishes,
            only: (self.publishes && self.only_me()).then(|| self.me.clone()),
        };
        let pages = self.tops.iter().filter(|it| it.is_on);
        let pages: Vec<_> = pages.map(|it| it.page.clone()).collect();
        self.stage = Stage::Storing;
        cx.notify();
        let into = to.clone();
        // A picture that can't be stored isn't about the copy.
        let writing = self
            .copy
            .write(move |store| Ok(store.import(pages, &into, Utc::now())), cx);
        let shell = self.shell.clone();
        // Closing the dialog doesn't stop this, because it is stored a moment later.
        cx.spawn_in(window, async move |this, cx| {
            let written = writing.await;
            let why = match written {
                Some(Ok(Ok(Ok(done)))) => {
                    let _ = this.update_in(cx, |_, window, cx| window.close_dialog(cx));
                    let _ = shell.update_in(cx, |shell, window, cx| {
                        shell.are_imported(&done, &to, window, cx);
                    });
                    return;
                }
                Some(Ok(Ok(Err(why)))) => format!("{why}."),
                Some(Ok(Err(why))) => format!("{why}."),
                _ => NOT_NOW.to_string(),
            };
            let said = this.update_in(cx, |this, _, cx| {
                this.stage = Stage::Choosing;
                this.problem = Some(why.clone().into());
                cx.notify();
            });
            if said.is_err() {
                let _ = shell.update(cx, |shell, cx| {
                    let note = Notification::error(why).title("Nothing is imported");
                    shell.notify(note.stays(), cx);
                });
            }
        })
        .detach();
    }

    fn line(&self, at: usize, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let is_on = line.top.is_none_or(|top| self.tops[top].is_on);
        let mut label = line.title.to_string();
        let becomes = line
            .becomes
            .as_ref()
            .map(|title| format!("This title is there already, so it becomes {title}"));
        let lost = line
            .left_out
            .as_ref()
            .map(|it| format!("Not taken along: {it}"));
        let notes: Vec<SharedString> = becomes.into_iter().chain(lost).map(Into::into).collect();
        for note in &notes {
            label += &format!(". {note}");
        }
        let check = line.top.map(|top| {
            let turn = move |this: &mut Self, on: &bool, _: &mut Window, cx: &mut Context<Self>| {
                this.tops[top].is_on = *on;
                this.look(cx);
            };
            Checkbox::new(("import-top", top))
                .accessibility_label(format!("Import {}", line.title))
                .checked(is_on)
                .on_click(cx.listener(turn))
        });
        h_flex()
            .id(("import-line", at))
            .role(Role::ListItem)
            .aria_label(label)
            .test_support()
            .items_start()
            .gap_2()
            .pl(px(16. * line.level.min(8) as f32))
            .child(h_flex().w_5().h_5().flex_shrink_0().children(check))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(name("import-title", line.title.clone()))
                    .children(notes.into_iter().map(|note| {
                        let note = div().text_xs().text_color(muted).child(note);
                        note.whitespace_normal()
                    })),
            )
            .into_any_element()
    }

    /// What is in the files.
    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let (muted, accent) = (cx.roles().text_muted, cx.roles().accent_text);
        let more = self.lines.len().saturating_sub(MOST_LINES);
        let shown = self.lines.iter().take(MOST_LINES).enumerate();
        let lines: Vec<_> = shown.map(|(at, line)| self.line(at, line, cx)).collect();
        let more = (more > 0).then(|| {
            let text = format!("And {} more pages", thousands(more as u64));
            div().text_xs().text_color(muted).child(text)
        });
        let wrong = self.wrong.iter();
        let wrong: Vec<_> = wrong
            .map(|it| problem(format!("{}: {}", it.file, it.why), cx))
            .collect();
        let group = self.group.as_ref().map(|title| {
            let text = format!("They go below a new page, {title}");
            div().text_xs().text_color(muted).child(text)
        });
        v_flex()
            .gap_2()
            .children(group)
            .child(
                v_flex()
                    .id("import-list")
                    .role(Role::List)
                    .aria_label("Pages in these files")
                    .test_support()
                    .track_scroll(&self.scroll)
                    // Otherwise the checkboxes in it have the keyboard.
                    .when(self.tops.is_empty(), |it| it.track_focus(&self.reasons))
                    .focus_visible(|it| it.shadow(vec![ring(accent, 2.)]))
                    .on_key_down(cx.listener(|this, event, _, cx| {
                        if scroll_with(&this.scroll, event) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .gap_2()
                    .text_sm()
                    .children(wrong)
                    .children(lines)
                    .children(more),
            )
            .into_any_element()
    }

    fn becomes(&self, cx: &mut Context<Self>) -> AnyElement {
        let kinds = [
            ("import-drafts", "Drafts", false),
            ("import-publish", "Published pages", true),
        ];
        let kinds = kinds.map(|(id, label, publishes)| {
            let is_on = self.publishes == publishes;
            let button = Button::new(id).small().label(label);
            let button = chosen(button, is_on, cx).toggled(is_on);
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.publishes = publishes;
                this.look(cx);
            }))
        });
        let only = self.publishes.then(|| {
            let turn = |this: &mut Self, on: &bool, _: &mut Window, cx: &mut Context<Self>| {
                this.only_me = Some(*on);
                cx.notify();
            };
            let check = Checkbox::new("import-only-me").label("Only I can see them");
            check.checked(self.only_me()).on_click(cx.listener(turn))
        });
        let about = match (self.publishes, self.only_me()) {
            (false, _) => "Only you can see a draft. You can publish it later.",
            (true, true) => {
                "This needs a paid plan of Confluence. If it says no, nothing is published, and \
                 they stay in Jirst."
            }
            (true, false) => "Everyone who can see the page above them can see them.",
        };
        let about = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(about);
        v_flex()
            .gap_2()
            .child(h_flex().gap_1().children(kinds))
            .children(only)
            .child(about)
            .into_any_element()
    }
}

/// `free` has the titles that they get, when they come along.
fn add_lines(
    page: &Imported,
    (level, top): (usize, Option<usize>),
    mut free: Option<&mut std::vec::IntoIter<String>>,
    out: &mut Vec<Line>,
) {
    let title = free.as_mut().and_then(|it| it.next());
    let becomes = title.filter(|it| it != page.title.trim());
    out.push(Line {
        title: super::drafts::untitled(&page.title),
        level,
        top,
        becomes: becomes.map(Into::into),
        left_out: (!page.left_out.is_empty()).then(|| page.left_out.join(", ").into()),
    });
    for child in &page.children {
        add_lines(child, (level + 1, None), free.as_deref_mut(), out);
    }
}

impl Render for ImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let said = |text: &'static str| {
            div()
                .id("import-note")
                .role(Role::Status)
                .aria_label(text)
                .test_support()
                .text_sm()
                .text_color(muted)
                .child(text)
        };
        let places = self.places.as_ref().map(|list| {
            div()
                .id("places")
                .test_support()
                // The dialog would close too.
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.chose(None, window, cx);
                }))
                .h(px(280.))
                .border_1()
                .border_color(cx.roles().line)
                .rounded(cx.theme().radius)
                .child(
                    List::new(list)
                        .search_placeholder("Search pages and spaces")
                        .p_1(),
                )
        });
        let has_places = places.is_some();
        let change = Button::new("change-place")
            .small()
            .label("Change")
            .accessibility_label("Change where they go")
            .track_focus(&self.change)
            .on_click(
                cx.listener(|this, _, window, cx| match this.places.is_some() {
                    true => this.chose(None, window, cx),
                    false => this.choose_place(window, cx),
                }),
            );
        let place = place_line(&self.to, change, cx);
        let body = match self.stage {
            Stage::Reading => said("Reading the files…").into_any_element(),
            Stage::Storing => said("Importing…").into_any_element(),
            Stage::Choosing if self.tops.is_empty() => self.list(cx),
            // The list of places needs the room of the rest.
            Stage::Choosing => {
                let list = (!has_places).then(|| part("Pages", self.list(cx)));
                let becomes = (!has_places).then(|| part("Import as", self.becomes(cx)));
                v_flex()
                    .gap_4()
                    .children(list)
                    .child(part(
                        "Where",
                        v_flex().gap_2().child(place).children(places),
                    ))
                    .children(becomes)
                    .into_any_element()
            }
        };
        let label = match self.count {
            0 | 1 => "Import".to_string(),
            count => format!("Import {} pages", thousands(count as u64)),
        };
        let is_ready = self.is_ready();
        v_flex()
            .gap_4()
            .child(body)
            .children(self.problem.clone().map(|it| problem(it, cx)))
            .child(
                h_flex().justify_end().child(
                    Button::new("import-pages")
                        .primary()
                        .label(label)
                        .track_focus(&self.yes)
                        .disabled(!is_ready)
                        .on_click(cx.listener(|this, _, window, cx| this.go(window, cx))),
                ),
            )
    }
}
