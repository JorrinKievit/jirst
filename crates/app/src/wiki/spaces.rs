//! Every space of Confluence that this person can see, as cards or as a list.

use std::{cell::Cell, collections::BTreeMap, collections::HashSet, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, Role, ScrollStrategy,
    SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState, MoveDown},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    search::fold,
    site::SiteUrl,
    wiki::{Space, Store, WikiEvent},
};

use super::{
    copy::WikiCopy,
    links::{How, with_shell},
    page::Where,
    space::{self, COPYING, is_own, message, star_of},
};
use crate::{
    shell::{LocalCopy, Shell, thousands},
    shortcuts::LIST,
    theme::{ActiveRoles, ring},
    ui::{self, Hint, SpaceIcon, chosen, if_long, person, search_icon},
    window_tabs::opens::*,
};

/// With the room below it.
const CARD: Pixels = px(148.);
const ROW: Pixels = px(44.);
const GAP: Pixels = px(12.);
/// A card gets at least this, so a wide window has more of them beside each other.
const NARROWEST: Pixels = px(248.);
/// Beside the cards.
const EDGE: Pixels = px(16.);
/// So many categories fit on a card. The rest is behind a number.
const SHOWN: usize = 2;
/// Two lines of the narrowest card have room for at least this, and so does the list.
const CUT: usize = 30;
/// The setting that says someone chose the list.
const AS_LIST: &str = "app.confluence.spaces_as_list";

/// Which spaces show. Archived ones only when someone asks for those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    All,
    Starred,
    Team,
    Personal,
    Archived,
}

impl Show {
    pub const ALL: [Show; 5] = [
        Show::All,
        Show::Starred,
        Show::Team,
        Show::Personal,
        Show::Archived,
    ];

    fn name(self) -> &'static str {
        match self {
            Show::All => "All spaces",
            Show::Starred => "Starred",
            Show::Team => "Team spaces",
            Show::Personal => "Personal spaces",
            Show::Archived => "Archived",
        }
    }
}

struct Shown {
    space: Space,
    /// Its name as the filter compares it.
    words: String,
    is_own: bool,
}

pub struct SpacesView {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    /// Has the settings.
    local: LocalCopy,
    site: SiteUrl,
    me: String,
    search: Entity<InputState>,
    /// By name.
    all: Vec<Shown>,
    /// Those that show, by their place in `all`.
    found: Vec<usize>,
    show: Show,
    category: Option<String>,
    /// The categories of what would show without that filter, with how many spaces each has.
    categories: BTreeMap<String, usize>,
    /// Jirst still has to get the categories of some space.
    lacks_categories: bool,
    /// They had a star while someone looks at "Starred". Those that lose it, wherever that is done,
    /// stay until something else is chosen, so nothing moves under the pointer.
    stays: HashSet<u64>,
    is_list: bool,
    is_copied: bool,
    is_unread: bool,
    /// The space that the keyboard is on.
    cursor: Option<u64>,
    focus: FocusHandle,
    width: Rc<Cell<Pixels>>,
    scroll: VirtualListScrollHandle,
    _typing: Subscription,
    _focused: [Subscription; 2],
}

impl Focusable for SpacesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SpacesView {
    pub fn new(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> Entity<SpacesView> {
        let this = cx.weak_entity();
        let (copy, local) = (shell.wiki.copy.clone(), shell.copy.clone());
        let site = shell.session().credentials.site.clone();
        let me = shell.session().account.account_id.clone();
        // Close enough for the first frame, beside the sidebar.
        let width = window.viewport_size().width - shell.sidebar_width(cx);
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by title"));
            let typing = cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.filter_changed(cx);
                }
            });
            let is_list = {
                let store = local.store.borrow();
                let setting = store
                    .as_ref()
                    .and_then(|it| it.setting(AS_LIST).ok().flatten());
                setting.as_deref() == Some("true")
            };
            let focus = cx.focus_handle().tab_stop(true);
            let focused = space::show_cursor_on_focus(&focus, window, cx, |this: &mut Self, cx| {
                this.go_to(this.at_cursor(), cx);
            });
            let mut view = SpacesView {
                shell: this,
                copy,
                local,
                site,
                me,
                search,
                all: Vec::new(),
                found: Vec::new(),
                show: Show::All,
                category: None,
                categories: BTreeMap::new(),
                lacks_categories: false,
                stays: HashSet::new(),
                is_list,
                is_copied: false,
                is_unread: false,
                cursor: None,
                focus,
                width: Rc::new(Cell::new(width)),
                scroll: VirtualListScrollHandle::new(),
                _typing: typing,
                _focused: focused,
            };
            view.read(cx);
            view
        })
    }

    #[cfg(test)]
    pub fn names(&self) -> Vec<String> {
        let found = self.found.iter().map(|at| self.all[*at].space.name.clone());
        found.collect()
    }

    #[cfg(test)]
    pub fn cursor(&self) -> Option<u64> {
        self.cursor
    }

    #[cfg(test)]
    pub fn scroll_up(&mut self, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// It comes on the screen again.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.read(cx);
        self.stays.clear();
        self.arrange(cx);
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let is_news = match event {
            // An edit can be a star that Confluence refused.
            WikiEvent::Spaces | WikiEvent::Edits | WikiEvent::Unreadable { .. } => true,
            WikiEvent::Progress { .. } | WikiEvent::Tree(_) => !self.is_copied,
            _ => false,
        };
        if is_news {
            self.read(cx);
        }
    }

    /// Without them nothing can have the keyboard.
    pub fn has_rows(&self) -> bool {
        !self.found.is_empty()
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let read = |store: &Store| Ok((store.spaces()?, store.is_copied()?));
        match self.copy.read(read) {
            Ok(Some((spaces, is_copied))) => {
                (self.is_copied, self.is_unread) = (is_copied, false);
                if self.show == Show::Starred {
                    let starred = self.all.iter().map(|it| &it.space);
                    let starred = starred.filter(|it| it.starred == Some(true));
                    self.stays.extend(starred.map(|it| it.id));
                }
                let all = spaces.into_iter().map(|space| Shown {
                    words: fold(&space.name),
                    is_own: is_own(&space, &self.me),
                    space,
                });
                self.all = all.collect();
                self.all
                    .sort_by(|a, b| (&a.words, a.space.id).cmp(&(&b.words, b.space.id)));
            }
            // What was there stays.
            Ok(None) => self.is_unread = self.copy.is_shut(),
            Err(_) => self.is_unread = true,
        }
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let typed = fold(self.search.read(cx).value().trim());
        let words: Vec<&str> = typed.split_whitespace().collect();
        let was = self.at_cursor();
        let (show, stays) = (self.show, &self.stays);
        let fits = |it: &Shown| {
            let space = &it.space;
            let is_shown = match show {
                Show::Archived => space.archived,
                _ if space.archived => false,
                Show::All => true,
                Show::Starred => space.starred == Some(true) || stays.contains(&space.id),
                Show::Team => !space.personal,
                Show::Personal => space.personal,
            };
            is_shown && words.iter().all(|word| it.words.contains(word))
        };
        let all = self.all.iter().enumerate();
        let fitting: Vec<usize> = all.filter(|(_, it)| fits(it)).map(|(at, _)| at).collect();
        self.categories.clear();
        self.lacks_categories = false;
        for at in &fitting {
            match &self.all[*at].space.categories {
                Some(all) => {
                    for name in all {
                        *self.categories.entry(name.clone()).or_default() += 1;
                    }
                }
                None => self.lacks_categories = true,
            }
        }
        let has = |at: &usize| {
            let categories = self.all[*at].space.categories.as_ref();
            let wanted = self.category.as_ref();
            wanted.is_none_or(|it| categories.is_some_and(|all| all.contains(it)))
        };
        self.found = fitting.into_iter().filter(has).collect();
        // The keyboard goes to what took the place of its space.
        let is_there = |id: u64| self.found.iter().any(|at| self.all[*at].space.id == id);
        if self.cursor.is_some_and(|id| !is_there(id)) {
            let at = was.min(self.found.len().saturating_sub(1));
            self.cursor = self.found.get(at).map(|at| self.all[*at].space.id);
        }
        cx.notify();
    }

    fn filter_changed(&mut self, cx: &mut Context<Self>) {
        self.stays.clear();
        self.cursor = None;
        self.arrange(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub fn choose(&mut self, show: Show, cx: &mut Context<Self>) {
        self.show = show;
        self.filter_changed(cx);
    }

    pub fn choose_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        self.category = category;
        self.filter_changed(cx);
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |it, cx| it.set_value("", window, cx));
        (self.show, self.category) = (Show::All, None);
        self.filter_changed(cx);
        // The button that had the keyboard is gone.
        self.search.update(cx, |it, cx| it.focus(window, cx));
    }

    fn set_list(&mut self, is_list: bool, cx: &mut Context<Self>) {
        if self.is_list == is_list {
            return;
        }
        self.is_list = is_list;
        // Without it, only the next start is different.
        if let Some(store) = self.local.store.borrow_mut().as_mut() {
            let _ = store.set_setting(AS_LIST, &is_list.to_string());
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        if self.cursor.is_some() {
            self.go_to(self.at_cursor(), cx);
        }
        cx.notify();
    }

    // What someone does.

    fn columns(&self) -> usize {
        if self.is_list {
            return 1;
        }
        let room = self.width.get() - EDGE * 2. + GAP;
        ((room / (NARROWEST + GAP)) as usize).max(1)
    }

    fn height(&self) -> Pixels {
        if self.is_list { ROW } else { CARD }
    }

    fn at_cursor(&self) -> usize {
        let at = |id| {
            self.found
                .iter()
                .position(|at| self.all[*at].space.id == id)
        };
        self.cursor.and_then(at).unwrap_or(0)
    }

    fn id_at(&self, at: usize) -> u64 {
        self.all[self.found[at]].space.id
    }

    fn go_to(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(place) = self.found.get(at) else {
            return;
        };
        self.cursor = Some(self.all[*place].space.id);
        let line = at / self.columns();
        self.scroll.scroll_to_item(line, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let is_plain = !(held.control || held.alt || held.platform);
        if self.found.is_empty() || !(is_plain || key == "enter") {
            return;
        }
        let (at, last, columns) = (self.at_cursor(), self.found.len() - 1, self.columns());
        let lines = (self.scroll.bounds().size.height / self.height())
            .floor()
            .max(1.);
        let page = columns * lines as usize;
        match key {
            "f10" if held.shift => self.open_menu_with_key(at, window, cx),
            "menu" => self.open_menu_with_key(at, window, cx),
            "left" if columns > 1 => self.go_to(at.saturating_sub(1), cx),
            "right" if columns > 1 => self.go_to((at + 1).min(last), cx),
            "up" => self.go_to(at.checked_sub(columns).unwrap_or(at), cx),
            // The last line can have fewer.
            "down" if at / columns < last / columns => self.go_to((at + columns).min(last), cx),
            "down" => {}
            "pageup" => self.go_to(at.checked_sub(page).unwrap_or(at % columns), cx),
            "pagedown" => self.go_to((at + page).min(last), cx),
            "home" => self.go_to(0, cx),
            "end" => self.go_to(last, cx),
            "enter" => self.open(self.id_at(at), How::of(held, cx), window, cx),
            "space" => self.open(self.id_at(at), How::Here, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn space_of(&self, id: u64) -> Option<&Space> {
        self.all.iter().map(|it| &it.space).find(|it| it.id == id)
    }

    /// Beside the open screen goes only a page, which is what the overview is.
    /// By its id, because sync can change the list between the last frame and a click.
    pub fn open(&mut self, id: u64, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let Some(home) = self.space_of(id).map(|it| it.home) else {
            return;
        };
        self.cursor = Some(id);
        cx.notify();
        let beside = home.filter(|_| how != How::Here);
        let open =
            move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| match beside {
                Some(home) => shell.open_content(home, None, how, Where::Main, window, cx),
                None => shell.go(space::overview(id), window, cx),
            };
        with_shell(&self.shell, open, window, cx);
    }

    fn open_menu_with_key(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (columns, height) = (self.columns(), self.height());
        let list = self.scroll.bounds();
        // The menu needs the place of the space now, and not after the next frame.
        let top = height * (at / columns) as f32;
        let lowest = (list.size.height - top - height).min(px(0.));
        let y = self.scroll.offset().y.max(-top).min(lowest.max(-top));
        self.scroll.set_offset(point(px(0.), y));
        let wide = (list.size.width - EDGE * 2. + GAP) / columns as f32;
        let left = list.left() + EDGE + wide * (at % columns) as f32;
        let below = if self.is_list { ROW } else { px(44.) };
        let place = point(left + px(12.), list.top() + y + top + below);
        self.open_menu(self.id_at(at), place, window, cx);
    }

    pub fn open_menu(
        &mut self,
        id: u64,
        place: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.space_of(id) else {
            return;
        };
        let label = format!("Actions for the space {}", space.name);
        let about = space::About {
            id,
            open: None,
            is_starred: star_of(space, &self.shell, cx),
            url: space::address(&self.site, &space.key),
        };
        self.cursor = Some(id);
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        cx.notify();
        let shell = self.shell.clone();
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            space::menu(
                menu.accessibility_label(label).min_w(px(180.)),
                &about,
                &shell,
            )
        });
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_menu_at(place, menu, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    // Drawing.

    fn icon(&self, it: &Shown, cx: &App) -> AnyElement {
        let name = SharedString::from(it.space.name.clone());
        match it.space.personal {
            true => {
                // Jirst only knows for sure whose this person's own is.
                let account = it.is_own.then(|| self.me.clone());
                let person = person(Some(name), cx).of(account).tiny();
                // As wide as the icon of a team space.
                let place = h_flex().size_5().flex_shrink_0().justify_center();
                place.child(person).into_any_element()
            }
            false => SpaceIcon {
                name,
                address: None,
            }
            .into_any_element(),
        }
    }

    /// What kind of space it is, when that isn't a team space.
    fn kind(it: &Shown) -> Option<&'static str> {
        match () {
            () if it.space.archived => Some("Archived"),
            () if it.is_own => Some("Your personal space"),
            () if it.space.personal => Some("Personal space"),
            () => None,
        }
    }

    fn star(&self, space: &Space, cx: &mut Context<Self>) -> Button {
        let id = space.id;
        let is_starred = star_of(space, &self.shell, cx);
        let star = ui::star(
            format!("star-space-{id}").into(),
            "space",
            &space.name,
            is_starred == Some(true),
            cx,
        );
        // Until Jirst knows it, a click could do the opposite. The keyboard has it in the menu.
        star.tab_stop(false)
            .disabled(is_starred.is_none())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let on = is_starred != Some(true);
                let star = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                    shell.star_wiki_space(id, on, cx);
                };
                with_shell(&this.shell, star, window, cx);
            }))
    }

    fn categories(&self, space: &Space, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = space.categories.as_ref().filter(|it| !it.is_empty())?;
        let id = space.id;
        let chips = all.iter().take(SHOWN).enumerate().map(|(at, name)| {
            let wanted = name.clone();
            let chip = Button::new(SharedString::from(format!("category-{id}-{at}")))
                .xsmall()
                .max_w_full()
                .label(name.clone())
                .tab_stop(false)
                .accessibility_label(format!("Only spaces in the category {name}"))
                .tooltip(if_long(name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.choose_category(Some(wanted.clone()), cx);
                }));
            div().min_w_0().overflow_hidden().child(chip)
        });
        let chips: Vec<_> = chips.collect();
        let more = (all.len() > SHOWN).then(|| {
            let names = SharedString::from(all[SHOWN..].join(", "));
            div()
                .id("more-categories")
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(format!("+{}", all.len() - SHOWN))
                .tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
        });
        let row = h_flex().min_w_0().gap_1().children(chips).children(more);
        Some(row.into_any_element())
    }

    fn space(&self, place: usize, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let it = &self.all[self.found[place]];
        let (space, id) = (&it.space, it.space.id);
        let has_ring = has_keyboard && place == self.at_cursor();
        let kind = Self::kind(it);
        let about = match (space.description.trim(), kind) {
            ("", None) => SharedString::default(),
            ("", Some(kind)) => kind.into(),
            (text, None) => text.split_whitespace().collect::<Vec<_>>().join(" ").into(),
            (text, Some(kind)) => {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                format!("{kind}. {text}").into()
            }
        };
        let starred = match star_of(space, &self.shell, cx) {
            Some(true) => Some("starred".to_string()),
            _ => None,
        };
        let categories = space.categories.as_ref().filter(|it| !it.is_empty());
        let categories = categories.map(|it| format!("categories {}", it.join(", ")));
        let label = [Some(space.name.clone()), starred, categories];
        let label = label.into_iter().flatten().collect::<Vec<_>>().join(", ");
        let title = div()
            .flex_1()
            .min_w_0()
            .font_weight(FontWeight::SEMIBOLD)
            .child(ui::name("space-title", space.name.clone()));
        let (icon, star) = (self.icon(it, cx), self.star(space, cx));
        let chips = self.categories(space, cx);
        let muted = |text: SharedString| {
            let whole = text.clone();
            div()
                .id("space-about")
                .when(whole.len() >= CUT, |it| {
                    it.tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                })
                .text_sm()
                .text_color(roles.text_muted)
                .text_ellipsis()
                .child(text)
        };
        let shape = div()
            .id(SharedString::from(format!("wiki-space-{id}")))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .when(!about.is_empty(), |it| it.aria_description(about.clone()))
            .aria_position_in_set(place)
            .when(has_ring, |it| it.aria_active_descendant())
            .test_support()
            .text_sm()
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
            .rounded(cx.theme().radius)
            .hover(|it| it.bg(roles.hover));
        let shape = match has_ring {
            true => shape.shadow(vec![ring(roles.accent_text, 2.)]),
            false => shape,
        };
        if self.is_list {
            let width = self.width.get();
            let row = shape
                .flex()
                .items_center()
                .size_full()
                .px_2()
                .gap_2()
                .when(has_ring, |it| it.bg(roles.page))
                .child(star)
                .child(icon)
                .child(title)
                .when(width >= px(560.), |row| {
                    row.child(div().flex_1().min_w_0().child(muted(about).truncate()))
                })
                .when(width >= px(760.), |row| {
                    row.child(div().w(px(200.)).flex_shrink_0().children(chips))
                });
            let line = div().size_full().px_2().py(px(2.)).child(row);
            return line.into_any_element();
        }
        shape
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h(CARD - GAP)
            .p_3()
            .gap_2()
            .bg(roles.raised)
            .border_1()
            .border_color(roles.line)
            .child(h_flex().gap_2().child(icon).child(title).child(star))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(muted(about).line_height(px(20.)).line_clamp(2)),
            )
            .children(chips)
            .into_any_element()
    }

    fn line(&self, line: usize, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let columns = self.columns();
        let first = line * columns;
        let last = (first + columns).min(self.found.len());
        if self.is_list {
            let row = (first < last).then(|| self.space(first, has_keyboard, cx));
            return div().w_full().h(ROW).children(row).into_any_element();
        }
        let cards: Vec<_> = (first..last)
            .map(|at| self.space(at, has_keyboard, cx))
            .collect();
        // A last line with fewer keeps the width of the others.
        let missing = (cards.len()..columns).map(|_| div().flex_1().min_w_0());
        h_flex()
            .w_full()
            .h(CARD)
            .items_start()
            .px(EDGE)
            // Room for the ring of the first line.
            .pt(px(2.))
            .gap(GAP)
            .children(cards)
            .children(missing)
            .into_any_element()
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let search = Input::new(&self.search)
            .id("filter-spaces")
            .aria_label("Filter by title")
            .cleanable(true)
            .prefix(search_icon(cx));
        let search = div()
            // Narrower in a small window, so all of it stays on one line.
            .flex_1()
            .min_w(px(120.))
            .max_w(px(200.))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                cx.stop_propagation();
                if !this.found.is_empty() {
                    this.focus.focus(window, cx);
                    this.go_to(0, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.search
                    .update(cx, |it, cx| it.set_value("", window, cx));
                // That sends no news of its own.
                this.filter_changed(cx);
            }))
            .child(search);
        let (show, this) = (self.show, cx.weak_entity());
        let kinds = Button::new("show-spaces").ghost().label(show.name());
        let kinds = chosen(kinds, show != Show::All, cx)
            .dropdown_caret(true)
            .accessibility_label(format!("Show: {}", show.name()))
            .hint("Which spaces to show")
            .dropdown_menu(move |menu, _, _| {
                Show::ALL.into_iter().fold(menu, |menu, it| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(it.name()).checked(it == show);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.choose(it, cx));
                    }))
                })
            });
        let label = match &self.category {
            Some(name) => format!("Category: {name}"),
            None => "Category".into(),
        };
        let this = cx.weak_entity();
        let chosen_one = self.category.clone();
        let mut all: Vec<(String, usize)> = self.categories.clone().into_iter().collect();
        if let Some(name) = &self.category
            && !self.categories.contains_key(name)
        {
            all.insert(0, (name.clone(), 0));
        }
        let lacks = self.lacks_categories;
        let hint = match self.category.is_some() {
            true => label.clone(),
            false => "Only spaces in a category".into(),
        };
        let categories = Button::new("space-category")
            .ghost()
            .max_w_full()
            // Only the name, because a small window has little room for it.
            .label(self.category.clone().unwrap_or(label.clone()));
        let categories = chosen(categories, self.category.is_some(), cx)
            .dropdown_caret(true)
            .accessibility_label(label)
            .hint(hint)
            .dropdown_menu(move |menu, _, _| {
                let line = |name: SharedString, wanted: Option<String>| {
                    let (this, is_on) = (this.clone(), wanted == chosen_one);
                    let item = PopupMenuItem::new(name).checked(is_on);
                    item.on_click(move |_, _, cx| {
                        let wanted = wanted.clone();
                        let _ = this.update(cx, |this, cx| this.choose_category(wanted, cx));
                    })
                };
                let menu = menu.scrollable(true).max_h(px(360.)).max_w(px(320.));
                let menu = menu.item(line("All categories".into(), None));
                let menu = all.iter().fold(menu, |menu, (name, count)| {
                    let text = format!("{name} ({count})");
                    menu.item(line(text.into(), Some(name.clone())))
                });
                let note = match (lacks, all.is_empty()) {
                    (true, _) => Some("Jirst is still getting categories"),
                    (false, true) => Some("These spaces have no categories"),
                    _ => None,
                };
                let note = note.map(|it| PopupMenuItem::new(it).disabled(true));
                note.into_iter().fold(menu, PopupMenu::item)
            });
        let view = |id: &'static str, icon, name: &'static str, is_list: bool| {
            let button = Button::new(id).ghost().icon(icon).tooltip(name);
            chosen(button, self.is_list == is_list, cx)
                .accessibility_label(name)
                .toggled(self.is_list == is_list)
                .on_click(cx.listener(move |this, _, _, cx| this.set_list(is_list, cx)))
        };
        let views = h_flex()
            .ml_auto()
            .flex_shrink_0()
            .gap_1()
            .child(view(
                "spaces-as-cards",
                IconName::LayoutGrid,
                "Show as cards",
                false,
            ))
            .child(view("spaces-as-list", IconName::List, "Show as list", true));
        let create = Button::new("create-space")
            .icon(IconName::Plus)
            .label("Create space")
            .on_click(cx.listener(|this, _, window, cx| {
                with_shell(&this.shell, Shell::create_space, window, cx);
            }));
        h_flex()
            .flex_shrink_0()
            .px_4()
            .pb_3()
            .gap_2()
            .child(search)
            .child(kinds)
            // Gives way in a small window, so the spaces stay in their place.
            .child(div().min_w_0().max_w(px(240.)).child(categories))
            .child(views)
            .child(div().flex_shrink_0().child(create))
    }

    /// What a screen reader says after a filter.
    fn heard(&self, cx: &App) -> SharedString {
        let is_filtered = !self.search.read(cx).value().trim().is_empty()
            || self.show != Show::All
            || self.category.is_some();
        match self.found.len() {
            _ if !is_filtered => SharedString::default(),
            0 => "No spaces match".into(),
            1 => "1 space".into(),
            count => format!("{} spaces", thousands(count as u64)).into(),
        }
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, label: &'static str| Button::new(id).label(label);
        let (title, text, act) = match () {
            () if self.is_unread && self.all.is_empty() => (
                "Jirst can't read the spaces",
                "They are still in Confluence.",
                Some(
                    button("read-spaces-again", "Try again").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.read(cx);
                            // This button is gone now.
                            if this.has_rows() {
                                this.focus.focus(window, cx);
                            }
                        },
                    )),
                ),
            ),
            () if self.all.is_empty() && !self.is_copied => ("No spaces so far", COPYING, None),
            () if self.all.is_empty() => (
                "No spaces",
                "There is no space in Confluence that you can see.",
                None,
            ),
            () => {
                let text = match self.category.is_some() && self.lacks_categories {
                    true => "Jirst is still getting the categories of some spaces.",
                    false if self.show == Show::All => {
                        "Archived spaces only show when you choose \"Archived\"."
                    }
                    false => "Choose something else, or show all spaces.",
                };
                let clear = button("clear-space-filters", "Clear filters");
                let clear = clear.on_click(cx.listener(|this, _, window, cx| {
                    this.clear_filters(window, cx);
                }));
                ("No spaces match", text, Some(clear))
            }
        };
        let act = act.map(IntoElement::into_any_element);
        message("no-spaces", title, text, act.into_iter().collect())
    }
}

impl Render for SpacesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heard = LiveRegion::new("spaces-heard", self.heard(cx));
        let heard = div().absolute().size_0().overflow_hidden().child(heard);
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let all = v_flex()
            .size_full()
            .relative()
            .on_prepaint(move |bounds, window, _| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    // How many cards are beside each other depends on it.
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .child(heard)
            .child(self.bar(cx));
        if self.found.is_empty() {
            return all.child(div().flex_1().min_h_0().child(self.nothing(cx)));
        }
        let lines = self.found.len().div_ceil(self.columns());
        let sizes = Rc::new(vec![size(px(0.), self.height()); lines]);
        let list = v_virtual_list(
            cx.entity(),
            "space-lines",
            sizes,
            |this, range: Range<usize>, window, cx| {
                let has_keyboard =
                    this.focus.is_focused(window) && window.last_input_was_keyboard();
                range
                    .map(|line| this.line(line, has_keyboard, cx))
                    .collect::<Vec<_>>()
            },
        );
        let list = div()
            .id("spaces")
            .role(Role::ListBox)
            .aria_label(self.show.name())
            .aria_size_of_set(self.found.len())
            .key_context(LIST)
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex_1()
            .min_h_0()
            .child(list.size_full().track_scroll(&self.scroll))
            .vertical_scrollbar(&self.scroll);
        let note = match () {
            () if self.is_unread => Some("Not updated: Jirst can't read its copy."),
            () if !self.is_copied => Some("Still copying. More can come."),
            () => None,
        };
        let note = note.map(|text| {
            div()
                .id("spaces-note")
                .role(Role::Status)
                .aria_label(text)
                .test_support()
                .flex_shrink_0()
                .px_4()
                .py_1()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(text)
        });
        all.child(list).children(note)
    }
}
