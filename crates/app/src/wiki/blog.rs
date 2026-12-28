//! The blog of a space: its posts by month, the newest first.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use chrono::Local;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, Role, ScrollStrategy,
    SharedString, Size, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    site::SiteUrl,
    store::StoreError,
    wiki::{Kind, Post, Space, Store, WikiEvent, links::link_to},
};

use super::{
    copy::WikiCopy,
    create::{Below, What},
    links::{How, Link, with_shell},
    manage::ManageView,
    page::Where,
    people::PeopleView,
    profile::{Tab, named},
    space::{self, COPYING, GONE, Part, SpaceView, message, top_row},
    space_settings::SettingsView,
    spaces::SpacesView,
    tasks::TasksPage,
    template_edit::TemplateEdit,
    templates::Templates,
    trash::TrashView,
    tree::{letters, lock},
};
use crate::{
    panel::{date_text, rich_text::Beside, time_text},
    shell::Shell,
    shortcuts::LIST,
    space::docs,
    theme::{ActiveRoles, ring},
    ui::{Hint, LONG_NAME, READING, person, section},
    window_tabs::opens::*,
};

const MONTH: Pixels = px(44.);
/// The title, who and when, and two lines of the text, which can come later.
const POST: Pixels = px(120.);
/// As wide as the text of a page.
const WIDEST: Pixels = px(760.);

#[derive(Clone, Copy, PartialEq)]
enum Line {
    /// Its place in `BlogView::months`.
    Month(usize),
    /// Its place in `BlogView::posts`.
    Post(usize),
}

impl Line {
    fn height(self) -> Pixels {
        match self {
            Line::Month(_) => MONTH,
            Line::Post(_) => POST,
        }
    }
}

struct Month {
    name: SharedString,
    /// Where it is in `BlogView::lines`.
    line: usize,
}

/// The first words of a post.
#[derive(Clone)]
enum Start {
    Text(SharedString),
    /// The copy lacks the text.
    Missing,
    Failed,
}

impl Start {
    fn words(&self) -> SharedString {
        match self {
            Start::Text(text) => text.clone(),
            Start::Missing => "The text isn't on this computer yet.".into(),
            Start::Failed => "Jirst can't read this text. It is still in Confluence.".into(),
        }
    }
}

/// What the copy has.
struct Read {
    space: Option<Space>,
    posts: Vec<Post>,
    is_copied: bool,
}

impl Read {
    fn new(store: &Store, space: u64) -> Result<Read, StoreError> {
        Ok(Read {
            space: store.space(space)?,
            posts: store.posts(space)?,
            is_copied: store.is_copied()?,
        })
    }
}

pub struct BlogView {
    id: u64,
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    site: SiteUrl,
    space: Option<Space>,
    posts: Vec<Post>,
    months: Vec<Month>,
    lines: Vec<Line>,
    sizes: Rc<Vec<Size<Pixels>>>,
    is_copied: bool,
    /// The last read of the copy failed.
    is_unread: bool,
    /// The start of the text by post, once a row was in view.
    starts: HashMap<u64, Start>,
    /// The posts of `starts` that can't have changed since. The others keep what they show until
    /// they are read again.
    fresh: HashSet<u64>,
    starting: Option<Task<()>>,
    reading: Option<Task<()>>,
    /// Something changed again while reading.
    reads_again: bool,
    /// The post that the keyboard is on.
    cursor: Option<u64>,
    focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    _focused: [Subscription; 2],
}

impl Focusable for BlogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn month_of(post: &Post) -> SharedString {
    let made = post.made.map(|it| it.with_timezone(&Local));
    made.map_or("No date".into(), |it| it.format("%B %Y").to_string().into())
}

fn title(post: &Post) -> SharedString {
    match post.title.trim() {
        "" => "Untitled".into(),
        title => title.to_string().into(),
    }
}

impl BlogView {
    pub fn new(
        id: u64,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<BlogView> {
        let this = cx.weak_entity();
        let copy = shell.wiki.copy.clone();
        let site = shell.session().credentials.site.clone();
        cx.new(|cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let focused = space::show_cursor_on_focus(&focus, window, cx, |this: &mut Self, cx| {
                this.go_to(this.at_cursor(), cx);
            });
            let mut view = BlogView {
                id,
                shell: this,
                copy,
                site,
                space: None,
                posts: Vec::new(),
                months: Vec::new(),
                lines: Vec::new(),
                sizes: Rc::default(),
                is_copied: false,
                is_unread: false,
                starts: HashMap::new(),
                fresh: HashSet::new(),
                starting: None,
                reading: None,
                reads_again: false,
                cursor: None,
                focus,
                scroll: VirtualListScrollHandle::new(),
                _focused: focused,
            };
            view.read_now(cx);
            view
        })
    }

    /// It comes on the screen again. It didn't hear what changed in the meantime.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.read_starts_again();
        self.read_again(cx);
    }

    /// Also what is on its way, because that can still be the old text.
    fn read_starts_again(&mut self) {
        self.starting = None;
        self.fresh.clear();
    }

    #[cfg(test)]
    pub fn ids(&self) -> Vec<u64> {
        self.posts.iter().map(|it| it.id).collect()
    }

    /// Without them nothing can have the keyboard.
    pub fn has_rows(&self) -> bool {
        !self.posts.is_empty()
    }

    fn read_now(&mut self, cx: &mut Context<Self>) {
        let read = self.copy.read(|store| Read::new(store, self.id));
        self.take(read, cx);
    }

    /// On another thread, because sync can ask for it often.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.reads_again = true;
            return;
        }
        let id = self.id;
        let read = self.copy.read_soon(move |store| Read::new(store, id), cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.take(read, cx);
                if std::mem::take(&mut this.reads_again) {
                    this.read_again(cx);
                }
            });
        }));
    }

    fn take(&mut self, read: Result<Option<Read>, StoreError>, cx: &mut Context<Self>) {
        cx.notify();
        match read {
            Ok(Some(read)) => {
                self.is_unread = false;
                // The copy can be read, so perhaps these can too.
                let starts = &self.starts;
                self.fresh
                    .retain(|id| !matches!(starts.get(id), Some(Start::Failed)));
                (self.space, self.is_copied) = (read.space, read.is_copied);
                self.arrange(read.posts);
            }
            // What was there stays.
            Ok(None) => self.is_unread = self.copy.is_shut(),
            Err(_) => self.is_unread = true,
        }
    }

    /// Works out the lines. What someone reads stays in its place, but at the top a new post shows.
    fn arrange(&mut self, posts: Vec<Post>) {
        let old_first = self.first_in_view().filter(|(line, _)| *line > 0);
        // From there on, the first one that is still there holds its place.
        let held: Vec<(u64, Pixels)> = match old_first {
            Some((line, top)) => {
                let mut top = top;
                let lines = self.lines[line..].iter().map(|it| {
                    let at = top;
                    top += it.height();
                    (*it, at)
                });
                let posts = lines.filter_map(|(line, at)| match line {
                    Line::Post(post) => Some((self.posts[post].id, at)),
                    Line::Month(_) => None,
                });
                posts.collect()
            }
            None => Vec::new(),
        };
        let was = self.cursor.and_then(|id| self.line_of(id));
        self.posts = posts;
        (self.months, self.lines) = (Vec::new(), Vec::new());
        for (at, post) in self.posts.iter().enumerate() {
            let name = month_of(post);
            if self.months.last().is_none_or(|it| it.name != name) {
                self.lines.push(Line::Month(self.months.len()));
                let line = self.lines.len() - 1;
                self.months.push(Month { name, line });
            }
            self.lines.push(Line::Post(at));
        }
        let sizes = self.lines.iter().map(|it| size(px(0.), it.height()));
        self.sizes = Rc::new(sizes.collect());
        let places: HashMap<u64, usize> = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(at, it)| match it {
                Line::Post(post) => Some((self.posts[*post].id, at)),
                Line::Month(_) => None,
            })
            .collect();
        // One that comes back can have another text by then.
        self.starts.retain(|id, _| places.contains_key(id));
        self.fresh.retain(|id| places.contains_key(id));
        let held = held
            .iter()
            .find_map(|(id, top)| Some((*places.get(id)?, *top)));
        if let Some((line, top)) = held {
            let y = (top - self.top_of(line)).min(px(0.));
            self.scroll.set_offset(point(px(0.), y));
        } else if old_first.is_some() {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        // The keyboard goes to what took the place of its post.
        if self.cursor.is_some_and(|id| !places.contains_key(&id)) {
            let below = was.and_then(|was| self.post_near(was));
            self.cursor = below.map(|at| self.posts[at].id);
        }
    }

    /// The post on this line, or else the next one, or the last.
    fn post_near(&self, line: usize) -> Option<usize> {
        let from = line.min(self.lines.len());
        let post = |it: &Line| match it {
            Line::Post(at) => Some(*at),
            Line::Month(_) => None,
        };
        let next = self.lines[from..].iter().find_map(post);
        next.or_else(|| self.posts.len().checked_sub(1))
    }

    fn top_of(&self, line: usize) -> Pixels {
        let above = self.lines[..line].iter().map(|it| it.height());
        above.fold(px(0.), |sum, it| sum + it)
    }

    /// The first line in view and how far its top is below that of the list, which is nothing or less.
    fn first_in_view(&self) -> Option<(usize, Pixels)> {
        let mut top = self.scroll.offset().y;
        for (at, line) in self.lines.iter().enumerate() {
            if top + line.height() > px(0.) {
                return Some((at, top));
            }
            top += line.height();
        }
        None
    }

    fn line_of(&self, id: u64) -> Option<usize> {
        let post = self.posts.iter().position(|it| it.id == id)?;
        self.lines.iter().position(|it| *it == Line::Post(post))
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let has = |ids: &[u64]| self.posts.iter().any(|it| ids.contains(&it.id));
        match event {
            WikiEvent::Changed(ids) => {
                // What is on its way can have a post that isn't in the list yet.
                if !has(ids) && self.reading.is_none() {
                    return;
                }
                self.starting = None;
                self.fresh.retain(|id| !ids.contains(id));
            }
            WikiEvent::Gone(ids) => {
                // What is on its way can have a post that isn't in the list yet.
                if !has(ids) && self.reading.is_none() {
                    return;
                }
                // Nothing of what someone may not see stays, also not for a moment.
                (self.reading, self.reads_again, self.starting) = (None, false, None);
                for id in ids {
                    self.starts.remove(id);
                    self.fresh.remove(id);
                }
                let left = self.posts.iter().filter(|it| !ids.contains(&it.id));
                self.arrange(left.cloned().collect());
                cx.notify();
            }
            // Such as a new text that waits to be sent, or a star that Confluence refused.
            WikiEvent::Edits => self.read_starts_again(),
            WikiEvent::Tree(space) if *space == self.id => {}
            WikiEvent::Progress { .. } if !self.is_copied => {}
            WikiEvent::Spaces | WikiEvent::People => {}
            WikiEvent::Unreadable { .. } => {}
            _ => return,
        }
        self.read_again(cx);
    }

    /// Reads the start of the texts of these lines.
    fn want(&mut self, range: &Range<usize>, cx: &mut Context<Self>) {
        if self.starting.is_some() {
            return;
        }
        let lines = self.lines[range.clone()].iter();
        let posts = lines.filter_map(|it| match it {
            Line::Post(at) => Some(self.posts[*at].id),
            Line::Month(_) => None,
        });
        let ids: Vec<u64> = posts.filter(|id| !self.fresh.contains(id)).collect();
        if ids.is_empty() {
            return;
        }
        let wanted = ids.clone();
        let read = move |store: &Store| {
            // One that can't be read doesn't take the others along.
            let start = |id: &u64| match store.start_of(*id) {
                Ok(Some(text)) => Start::Text(text.into()),
                Ok(None) => Start::Missing,
                Err(_) => Start::Failed,
            };
            Ok(ids.iter().map(start).collect::<Vec<_>>())
        };
        let read = self.copy.read_soon(read, cx);
        self.starting = Some(cx.spawn(async move |this, cx| {
            let read = read.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                this.starting = None;
                let read = read.unwrap_or_else(|| vec![Start::Failed; wanted.len()]);
                // One that failed is tried again after the next read of the list, and not on every
                // frame.
                this.fresh.extend(&wanted);
                this.starts.extend(wanted.into_iter().zip(read));
                cx.notify();
            });
        }));
    }

    // What someone does.

    fn open(&mut self, id: u64, how: How, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(id);
        cx.notify();
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_content(id, None, how, Where::Main, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    fn open_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = Some(id);
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        cx.notify();
        let content = self.copy.read(|store| store.content(id)).ok().flatten();
        let content = content.flatten().zip(self.space.as_ref());
        let url = content.and_then(|(it, space)| link_to(&self.site, &space.key, &it, None, None));
        let Some(url) = url else { return };
        let link = Link::new(url.to_string().into(), false);
        let menu = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.link_beside(link, Beside::Menu(at), window, cx);
        };
        with_shell(&self.shell, menu, window, cx);
    }

    fn at_cursor(&self) -> usize {
        let at = self
            .cursor
            .and_then(|id| self.posts.iter().position(|it| it.id == id));
        at.unwrap_or(0)
    }

    fn go_to(&mut self, post: usize, cx: &mut Context<Self>) {
        let Some(id) = self.posts.get(post).map(|it| it.id) else {
            return;
        };
        self.cursor = Some(id);
        if let Some(line) = self.line_of(id) {
            // The month of the first one comes along.
            let line = if post == 0 { 0 } else { line };
            self.scroll.scroll_to_item(line, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn go_to_month(&mut self, month: usize, cx: &mut Context<Self>) {
        let Some(line) = self.months.get(month).map(|it| it.line) else {
            return;
        };
        self.cursor = self.post_near(line).map(|at| self.posts[at].id);
        self.scroll.set_offset(point(px(0.), -self.top_of(line)));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let is_plain = !(held.control || held.alt || held.platform);
        if self.posts.is_empty() || !(is_plain || key == "enter") {
            return;
        }
        let (at, last) = (self.at_cursor(), self.posts.len() - 1);
        let page = (self.scroll.bounds().size.height / POST).floor().max(1.) as usize;
        match key {
            "f10" if held.shift => self.open_menu_with_key(at, window, cx),
            "menu" => self.open_menu_with_key(at, window, cx),
            "up" => self.go_to(at.saturating_sub(1), cx),
            "down" => self.go_to((at + 1).min(last), cx),
            "pageup" => self.go_to(at.saturating_sub(page), cx),
            "pagedown" => self.go_to((at + page).min(last), cx),
            "home" => self.go_to(0, cx),
            "end" => self.go_to(last, cx),
            "enter" => self.open(self.posts[at].id, How::of(held, cx), window, cx),
            "space" => self.open(self.posts[at].id, How::Here, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_menu_with_key(&mut self, post: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.posts[post].id;
        let Some(line) = self.line_of(id) else { return };
        let list = self.scroll.bounds();
        // The menu needs the place of the row now, and not after the next frame.
        let top = self.top_of(line);
        let lowest = (list.size.height - top - POST).min(px(0.));
        let y = self.scroll.offset().y.max(-top).min(lowest.max(-top));
        self.scroll.set_offset(point(px(0.), y));
        // The posts are in the middle of a wide window.
        let beside = ((list.size.width - WIDEST - px(32.)) / 2.).max(px(0.));
        let at = point(
            list.left() + beside + px(28.),
            list.top() + y + top + px(40.),
        );
        self.open_menu(id, at, window, cx);
    }

    // Drawing.

    fn line(&self, line: usize, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let row = div().w_full().max_w(WIDEST + px(32.)).px_4();
        // In the middle, as the text of a page.
        let whole_line = h_flex().w_full().justify_center();
        let at = match self.lines[line] {
            Line::Month(at) => {
                let name = self.months[at].name.clone();
                let heading = section(name.clone(), cx)
                    .id(("month", at))
                    .role(Role::Heading)
                    .aria_label(name)
                    .test_support();
                let row = row.h(MONTH).flex().items_end().px_7().pb_2();
                return whole_line.child(row.child(heading)).into_any_element();
            }
            Line::Post(at) => at,
        };
        let post = &self.posts[at];
        let (id, title) = (post.id, title(post));
        let has_ring = has_keyboard && at == self.at_cursor();
        let who = match (&post.name, &post.by) {
            (Some(name), _) => name.clone(),
            (None, Some(_)) => "Someone".into(),
            (None, None) => String::new(),
        };
        let date = post.made.map(date_text);
        let about = [Some(who).filter(|it| !it.is_empty()), date];
        let about = about.into_iter().flatten().collect::<Vec<_>>().join(", ");
        let exact = post.made.map(|it| SharedString::from(time_text(it)));
        let start = self.starts.get(&id).map(Start::words).unwrap_or_default();
        let locked = lock(post.lock);
        let mut label = format!("{title}, {about}");
        if let Some(why) = locked {
            label += &format!(", {}", why.to_lowercase());
        }
        let emoji = post.emoji.as_deref().and_then(letters);
        let author = person(post.name.clone().map(Into::into), cx);
        let whole = title.clone();
        let card = v_flex()
            .size_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded(cx.theme().radius)
            .hover(|it| it.bg(roles.hover))
            .when(has_ring, |it| {
                it.shadow(vec![ring(roles.accent_text, 2.)]).bg(roles.page)
            })
            .child(
                h_flex()
                    .gap_2()
                    .children(emoji.map(|it| div().flex_shrink_0().child(it)))
                    .child(
                        div()
                            .id("title")
                            .min_w_0()
                            .truncate()
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title)
                            .when(whole.len() >= LONG_NAME, |it| {
                                it.tooltip(move |window, cx| {
                                    Tooltip::new(whole.clone()).build(window, cx)
                                })
                            }),
                    )
                    .children(locked.map(|why| {
                        let icon = Icon::new(IconName::Lock)
                            .xsmall()
                            .text_color(roles.text_muted);
                        div()
                            .id("lock")
                            .flex_shrink_0()
                            .child(icon)
                            .tooltip(move |window, cx| Tooltip::new(why).build(window, cx))
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(named(
                        "author",
                        post.by.as_deref(),
                        post.name.as_deref().unwrap_or("Someone"),
                        Tab::Not,
                        author.of(post.by.clone()).tiny(),
                        cx,
                    ))
                    .child(
                        div()
                            .id("about")
                            .min_w_0()
                            .truncate()
                            .child(about)
                            .when_some(exact, |it, exact| {
                                it.tooltip(move |window, cx| {
                                    Tooltip::new(exact.clone()).build(window, cx)
                                })
                            }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(roles.text_muted)
                    .line_height(gpui_kit::relative(READING))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(start.clone()),
            );
        let row = row.h(POST).py_1();
        let row = row
            .id(SharedString::from(format!("post-{id}")))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .when(!start.is_empty(), |it| it.aria_description(start))
            .aria_position_in_set(at)
            .when(has_ring, |it| it.aria_active_descendant())
            .test_support()
            .on_open(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                // The second click of a double-click belongs to the first.
                if click.click_count() == 1 {
                    this.open(id, How::of(click.modifiers(), cx), window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &MouseDownEvent, window, cx| {
                    this.open_menu(id, press.position, window, cx);
                }),
            )
            .child(card);
        whole_line.child(row).into_any_element()
    }

    /// The space, and the way to a month.
    fn top(&self, space: &Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let months: Vec<_> = self.months.iter().map(|it| it.name.clone()).collect();
        let this = cx.weak_entity();
        let month = (months.len() > 1).then(|| {
            Button::new("go-to-month")
                .ghost()
                .small()
                .icon(IconName::Calendar)
                .label("Go to month")
                .hint("Go to the posts of a month")
                .dropdown_menu(move |menu, _, _| {
                    let menu = menu.scrollable(true).max_h(px(360.));
                    months.iter().enumerate().fold(menu, |menu, (at, name)| {
                        let this = this.clone();
                        let item = PopupMenuItem::new(name.clone());
                        menu.item(item.on_click(move |_, window, cx| {
                            let this = this.clone();
                            // The menu gives the keyboard back to its button first.
                            window.defer(cx, move |window, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.focus.focus(window, cx);
                                    this.go_to_month(at, cx);
                                });
                            });
                        }))
                    })
                })
        });
        let partial = !self.is_copied && !self.posts.is_empty();
        let note = match () {
            () if self.is_unread => Some("Not updated: Jirst can't read its copy."),
            () if partial => Some("Still copying. More can come."),
            () => None,
        };
        let note = note.map(|it| {
            let text = div()
                .id("blog-note")
                .role(Role::Status)
                .aria_label(it)
                .test_support();
            let text = text.min_w_0().truncate().text_xs();
            text.text_color(cx.roles().text_muted).child(it)
        });
        let make = space
            .may_make(Kind::Blog)
            .then(|| self.new_post("new-blog-post", space, cx));
        top_row(cx)
            .child(space::named(space, Part::Blog, &self.site, &self.shell, cx))
            .child(div().flex_1())
            .children(note)
            .children(month)
            .children(make)
    }

    fn new_post(&self, id: &'static str, space: &Space, cx: &Context<Self>) -> Button {
        let below = Below {
            space: space.clone(),
            parent: None,
        };
        Button::new(id)
            .small()
            .icon(IconName::Plus)
            .label("New blog post")
            .on_click(cx.listener(move |this, _, window, cx| {
                let below = below.clone();
                let make = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.create_content(What::BlogPost, Some(below), window, cx);
                };
                with_shell(&this.shell, make, window, cx);
            }))
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, text) = match () {
            () if self.is_unread => ("Jirst can't read this blog", "It is still in Confluence."),
            () if !self.is_copied => ("No blog posts so far", COPYING),
            () if self.space.is_none() => GONE,
            () => (
                "No blog posts yet",
                "News and announcements of this space show up here.",
            ),
        };
        let again = self.is_unread.then(|| {
            let again = Button::new("read-blog-again").label("Try again");
            let again = again.on_click(cx.listener(|this, _, window, cx| {
                this.read_now(cx);
                // This button is gone now.
                if this.has_rows() {
                    this.focus.focus(window, cx);
                }
            }));
            again.into_any_element()
        });
        let space = self.space.as_ref();
        let space = space.filter(|it| it.may_make(Kind::Blog) && !self.is_unread);
        let make = space.map(|it| self.new_post("first-blog-post", it, cx).into_any_element());
        message(
            "no-posts",
            title,
            text,
            again.into_iter().chain(make).collect(),
        )
    }
}

impl Render for BlogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let top = self.space.clone().map(|space| self.top(&space, cx));
        let all = v_flex().size_full().children(top);
        if self.posts.is_empty() {
            return all.child(self.nothing(cx));
        }
        let list = v_virtual_list(
            cx.entity(),
            "blog-posts",
            self.sizes.clone(),
            |this, range: Range<usize>, window, cx| {
                let range = range.start..range.end.min(this.lines.len());
                this.want(&range, cx);
                let has_keyboard =
                    this.focus.is_focused(window) && window.last_input_was_keyboard();
                range
                    .map(|at| this.line(at, has_keyboard, cx))
                    .collect::<Vec<_>>()
            },
        );
        let name = self.space.as_ref().map_or("", |it| &it.name);
        let list = div()
            .id("blog")
            .role(Role::ListBox)
            .aria_label(format!("Blog posts of {name}"))
            .aria_size_of_set(self.posts.len())
            .key_context(LIST)
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex_1()
            .min_h_0()
            .child(list.size_full().track_scroll(&self.scroll))
            .vertical_scrollbar(&self.scroll);
        all.child(list)
    }
}

impl Shell {
    /// The lists of Confluence hear what sync says. Those that aren't open read the copy when they
    /// come back, but something that is gone goes at once.
    pub(super) fn tell_lists(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let shown = self.screens.view();
        let is_gone = matches!(event, WikiEvent::Gone(_));
        for blog in self.screens.all::<BlogView>() {
            if is_gone || shown == Some(blog.clone().into()) {
                blog.update(cx, |it, cx| it.hear(event, cx));
            }
        }
        let shown = shown.as_ref();
        if let Some(list) = shown.and_then(|it| it.clone().downcast::<SpacesView>().ok()) {
            list.update(cx, |it, cx| it.hear(event, cx));
        }
        // Also behind another screen, because it asks Confluence only when something changed.
        for trash in self.screens.all::<TrashView>() {
            trash.update(cx, |it, cx| it.hear(event, cx));
        }
        // Someone can go elsewhere while a long change goes on.
        for list in self.screens.all::<ManageView>() {
            list.update(cx, |it, cx| it.hear(event, cx));
        }
        for settings in self.screens.all::<SettingsView>() {
            settings.update(cx, |it, cx| it.hear(event, cx));
        }
        if matches!(event, WikiEvent::Spaces | WikiEvent::Tree(_)) {
            self.templates_changed(cx);
        }
        if let Some(space) = shown.and_then(|it| it.clone().downcast::<SpaceView>().ok()) {
            space.update(cx, |it, cx| it.hear(event, cx));
        }
    }

    /// The list or the page on the main screen, for the keyboard.
    pub(crate) fn wiki_focus(&self, cx: &App) -> Option<FocusHandle> {
        if let Some(page) = self.open_page() {
            return Some(page.read(cx).focus(cx));
        }
        let view = self.screens.view()?;
        if let Ok(blog) = view.clone().downcast::<BlogView>() {
            let blog = blog.read(cx);
            return blog.has_rows().then(|| blog.focus.clone());
        }
        if let Ok(start) = view.clone().downcast::<docs::Start>() {
            // With a space, only the tree has something to do.
            let is_open = self.open_docs().is_some();
            return (!is_open).then(|| start.focus_handle(cx));
        }
        if let Ok(tasks) = view.clone().downcast::<TasksPage>() {
            return Some(tasks.focus_handle(cx));
        }
        if let Ok(trash) = view.clone().downcast::<TrashView>() {
            return Some(trash.read(cx).focus());
        }
        if let Ok(list) = view.clone().downcast::<ManageView>() {
            return list.read(cx).focus();
        }
        if let Ok(settings) = view.clone().downcast::<SettingsView>() {
            return Some(settings.read(cx).focus());
        }
        if let Ok(templates) = view.clone().downcast::<Templates>() {
            return Some(templates.focus_handle(cx));
        }
        if let Ok(template) = view.clone().downcast::<TemplateEdit>() {
            return Some(template.focus_handle(cx));
        }
        if let Ok(people) = view.clone().downcast::<PeopleView>() {
            let people = people.read(cx);
            return people.has_rows().then(|| people.focus_handle(cx));
        }
        let list = view.downcast::<SpacesView>().ok()?;
        let list = list.read(cx);
        list.has_rows().then(|| list.focus_handle(cx))
    }
}
