//! Filters: the page with all of them, and what someone can do with one.

mod save;
#[cfg(test)]
mod tests;

use std::{cell::Cell, cmp::Ordering, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent, Pixels,
    Render, Role, ScrollStrategy, SharedString, Size, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::DropdownMenu,
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::model::Reference;

pub use save::{can_change, filter_menu, star};

use crate::{
    all_work::Search,
    create_board::Start,
    releases::OFFLINE,
    screens::Screen,
    share::{all_called, host},
    shell::{LocalCopy, Shell, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{Hint, name, search_icon, stay_in_view},
};

const ROW: Pixels = px(40.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Star,
    Name,
    Owner,
    Viewers,
    Editors,
    Stars,
}

impl By {
    const ALL: [By; 6] = [
        By::Star,
        By::Name,
        By::Owner,
        By::Viewers,
        By::Editors,
        By::Stars,
    ];

    fn label(self) -> &'static str {
        match self {
            By::Star => "Starred",
            By::Name => "Name",
            By::Owner => "Owner",
            By::Viewers => "Viewers",
            By::Editors => "Editors",
            By::Stars => "Starred by",
        }
    }

    /// From which width of the page there is room for it.
    fn fits(self, width: Pixels) -> bool {
        width
            >= match self {
                By::Star | By::Name => px(0.),
                By::Owner => px(480.),
                By::Viewers => px(640.),
                By::Stars => px(760.),
                By::Editors => px(880.),
            }
    }

    fn cell(self, cell: Div) -> Div {
        match self {
            By::Star => cell.w_6().flex_shrink_0(),
            By::Name => cell.flex_1().min_w(px(120.)),
            By::Owner => cell.w(px(150.)).flex_shrink_0(),
            By::Viewers | By::Editors => cell.w(px(170.)).flex_shrink_0(),
            By::Stars => cell.w(px(80.)).flex_shrink_0(),
        }
    }
}

impl By {
    /// How it's sorted now, for a screen reader, and whether the arrow points down.
    fn way(self, is_reversed: bool) -> (&'static str, bool) {
        match (self, is_reversed) {
            (By::Star, false) => ("starred first", true),
            (By::Star, true) => ("starred last", false),
            (By::Stars, false) => ("most first", true),
            (By::Stars, true) => ("fewest first", false),
            (_, false) => ("A to Z", false),
            (_, true) => ("Z to A", true),
        }
    }
}

/// A filter as the page shows it.
struct Shown {
    filter: Reference,
    owner: SharedString,
    viewers: SharedString,
    editors: SharedString,
    stars: u64,
    /// Everything that the search looks in, in small letters.
    words: String,
}

impl Shown {
    fn new(filter: Reference, host: &str) -> Shown {
        let json = &filter.json;
        let names = |list: &str, nobody: &str| {
            let all = all_called(&json[list], host);
            let names: Vec<_> = all.into_iter().map(|(_, name)| name).collect();
            match names.is_empty() {
                true => nobody.to_string(),
                false => names.join(", "),
            }
        };
        let editors = names("editPermissions", "Only the owner");
        let has_editors = json["editPermissions"][0].is_object();
        let viewers = names(
            "sharePermissions",
            if has_editors { "Editors" } else { "Private" },
        );
        let owner = json["owner"]["displayName"].as_str().unwrap_or_default();
        let owner = SharedString::from(owner.to_string());
        let words = [&*filter.name, &owner, &viewers, &editors].join("\n");
        Shown {
            stars: json["favouritedCount"].as_u64().unwrap_or_default(),
            owner,
            viewers: viewers.into(),
            editors: editors.into(),
            words: words.to_lowercase(),
            filter,
        }
    }

    fn is_starred(&self) -> bool {
        self.filter.json["favourite"] == true
    }

    fn compare(&self, other: &Shown, by: By) -> Ordering {
        let text = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
        match by {
            // What has one comes first.
            By::Star => other.is_starred().cmp(&self.is_starred()),
            By::Name => Ordering::Equal,
            By::Owner => text(&self.owner, &other.owner),
            By::Viewers => text(&self.viewers, &other.viewers),
            By::Editors => text(&self.editors, &other.editors),
            By::Stars => other.stars.cmp(&self.stars),
        }
        .then_with(|| text(&self.filter.name, &other.filter.name))
    }
}

pub struct FiltersPage {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    search: Entity<InputState>,
    /// In the order on screen, without those that the search leaves out.
    shown: Vec<Rc<Shown>>,
    all: Vec<Rc<Shown>>,
    sort: (By, bool),
    host: String,
    /// The row that the keyboard is on. Tab goes only through the buttons of that one.
    cursor: usize,
    /// The name in that row.
    row_focus: FocusHandle,
    width: Rc<Cell<Pixels>>,
    scroll: VirtualListScrollHandle,
    _typing: Subscription,
}

impl FiltersPage {
    /// The shell makes it, and is busy until this is done.
    pub fn new(
        shell: WeakEntity<Shell>,
        copy: LocalCopy,
        site: &jirst_core::site::SiteUrl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FiltersPage {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search filters"));
        let typing = cx.subscribe(&search, |this, _, event, cx| {
            if let InputEvent::Change = event {
                this.cursor = 0;
                this.arrange(cx);
                this.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
            }
        });
        let mut this = FiltersPage {
            shell,
            copy,
            search,
            shown: Vec::new(),
            all: Vec::new(),
            sort: (By::Name, false),
            host: host(site),
            cursor: 0,
            row_focus: cx.focus_handle(),
            // Close enough for the first frame, beside the sidebar.
            width: Rc::new(Cell::new(window.viewport_size().width - px(260.))),
            scroll: VirtualListScrollHandle::new(),
            _typing: typing,
        };
        this.read(cx);
        this
    }

    /// Reads the filters again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let all = self.copy.filters().into_iter();
        let all = all.map(|it| Rc::new(Shown::new(it, &self.host)));
        self.all = all.collect();
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_lowercase();
        let (by, is_down) = self.sort;
        let fits = |it: &&Rc<Shown>| it.words.contains(&words);
        self.shown = self.all.iter().filter(fits).cloned().collect();
        self.shown.sort_by(|a, b| {
            let order = a.compare(b, by);
            if is_down { order.reverse() } else { order }
        });
        self.cursor = self.cursor.min(self.shown.len().saturating_sub(1));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.shown.len().saturating_sub(1);
        let key = &event.keystroke;
        if key.modifiers.modified() {
            return;
        }
        self.cursor = match &*key.key {
            "up" => self.cursor.saturating_sub(1),
            "down" => (self.cursor + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        cx.stop_propagation();
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        self.row_focus.focus(window, cx);
        cx.notify();
    }

    fn sort_by(&mut self, by: By, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            (now, is_down) if now == by => (by, !is_down),
            _ => (by, false),
        };
        self.arrange(cx);
    }

    fn with_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        // It draws this page, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    /// A filter starts as a search.
    fn create(&self, cx: &mut Context<Self>) -> Button {
        Button::new("create-filter")
            .icon(IconName::Plus)
            .label("Create filter")
            .on_click(cx.listener(|this, _, window, cx| {
                let start = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.go(Screen::AllWork, window, cx);
                    let Some(all_work) = shell.screens.all_work() else {
                        return;
                    };
                    window.defer(cx, move |window, cx| {
                        all_work.update(cx, |it, cx| it.search(Search::everything(), window, cx));
                    });
                };
                this.with_shell(start, window, cx);
            }))
    }

    fn create_board(&self, is_offline: bool, cx: &mut Context<Self>) -> Button {
        Button::new("create-board")
            .icon(IconName::Plus)
            .label("Create board")
            .disabled(is_offline)
            .when(is_offline, |button| button.tooltip(OFFLINE))
            .on_click(cx.listener(|this, _, window, cx| {
                let start = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.create_board(Start::Here, window, cx);
                };
                this.with_shell(start, window, cx);
            }))
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let width = self.width.get();
        let cells = By::ALL.into_iter().filter(|by| by.fits(width)).map(|by| {
            let is_on = self.sort.0 == by;
            let (way, points_down) = by.way(self.sort.1);
            let icon = match points_down {
                true => IconName::ArrowDown,
                false => IconName::ArrowUp,
            };
            let way = if is_on {
                format!(", sorted, {way}")
            } else {
                String::new()
            };
            let arrow = is_on.then(|| Icon::new(icon).size_3());
            let label = by.label();
            let button = Button::new(label)
                .ghost()
                .xsmall()
                .px_1()
                .accessibility_label(format!("Sort by {}{way}", label.to_lowercase()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.roles().text_muted)
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(by, cx)));
            let button = match by {
                By::Star => button.tooltip("Starred first").child(
                    h_flex()
                        .child(Icon::new(IconName::Star).size_3p5())
                        .children(arrow),
                ),
                _ => button.child(h_flex().gap_1().child(label).children(arrow)),
            };
            // The names line up with the text below them.
            let button = div().when(by != By::Star, |it| it.ml_neg_1()).child(button);
            by.cell(h_flex()).child(button)
        });
        h_flex()
            .flex_shrink_0()
            .h_8()
            .gap_3()
            .px_4()
            .border_b_1()
            .border_color(cx.roles().line)
            .children(cells)
            .child(div().w_6().flex_shrink_0())
    }

    fn row(&self, at: usize, it: &Shown, is_offline: bool, cx: &mut Context<Self>) -> AnyElement {
        let has_cursor = at == self.cursor;
        let (filter, roles) = (&it.filter, cx.roles());
        let (to_open, to_star) = (filter.id.clone(), filter.id.clone());
        let title = SharedString::from(filter.name.clone());
        let open = Button::new(SharedString::from(format!("open-filter-{}", filter.id)))
            .link()
            .tab_stop(has_cursor)
            .when(has_cursor, |open| open.track_focus(&self.row_focus))
            .accessibility_label(format!("Open {title}"))
            .min_w_0()
            .max_w_full()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(name("name", title.clone())),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let id = to_open.clone();
                this.with_shell(
                    move |shell, window, cx| shell.open_filter(&id, window, cx),
                    window,
                    cx,
                );
            }));
        let star = star("page-star", filter, is_offline, cx)
            .tab_stop(has_cursor)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.cursor = at;
                let id = to_star.clone();
                this.with_shell(move |shell, _, cx| shell.star_filter(&id, cx), window, cx);
            }));
        let menu = {
            let (shell, filter) = (self.shell.clone(), filter.clone());
            Button::new(SharedString::from(format!("more-filter-{}", filter.id)))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .tab_stop(has_cursor)
                .accessibility_label(format!("More actions for {title}"))
                .hint("More actions")
                .dropdown_menu(move |menu, _, cx| filter_menu(menu, &shell, &filter, cx))
        };
        let muted = |text: &SharedString, id: &'static str| {
            div()
                .min_w_0()
                .text_color(roles.text_muted)
                .child(name(id, text.clone()))
        };
        let width = self.width.get();
        let (mut star, mut open) = (Some(star), Some(open));
        let cells = By::ALL.into_iter().filter(|by| by.fits(width)).map(|by| {
            let cell = by.cell(h_flex());
            match by {
                By::Star => cell.children(star.take()),
                By::Name => cell.children(open.take()),
                By::Owner => cell.child(muted(&it.owner, "owner")),
                By::Viewers => cell.child(muted(&it.viewers, "viewers")),
                By::Editors => cell.child(muted(&it.editors, "editors")),
                By::Stars => cell.text_color(roles.text_muted).child(thousands(it.stars)),
            }
        });
        let cells: Vec<_> = cells.collect();
        let people = match it.stars {
            0 => "starred by nobody".to_string(),
            1 => "starred by 1 person".into(),
            count => format!("starred by {} people", thousands(count)),
        };
        let label = [
            title.to_string(),
            format!("owner {}", it.owner),
            format!("viewers: {}", it.viewers),
            format!("editors: {}", it.editors),
            people,
        ];
        h_flex()
            .id(SharedString::from(format!("filter-row-{}", filter.id)))
            .role(Role::Row)
            .aria_label(label.join(", "))
            .test_support()
            .w_full()
            .h(ROW)
            .px_4()
            .gap_3()
            .border_b_1()
            .border_color(roles.line)
            .text_sm()
            .children(cells)
            .child(menu)
            .into_any_element()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_some = !self.all.is_empty();
        let is_copying = self.shell.upgrade().is_some_and(|shell| {
            let area = shell.read(cx).board_area.clone();
            area.read(cx).is_copying()
        });
        let (title, text) = match has_some {
            true => (
                "No filters match",
                "Look for a name, an owner, a space or a group.",
            ),
            false if is_copying => (
                "No filters yet",
                "They come in while Jirst copies the site.",
            ),
            false => (
                "No filters yet",
                "A filter is a search that you keep. Everyone's shared ones show up here too.",
            ),
        };
        let button = match has_some {
            true => Button::new("clear-search")
                .label("Clear search")
                .on_click(cx.listener(|this, _, window, cx| {
                    let search = this.search.clone();
                    search.update(cx, |search, cx| search.set_value("", window, cx));
                    this.arrange(cx);
                })),
            false => self.create(cx),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let content = EmptyContent::new().child(h_flex().justify_center().child(button));
        let empty = Empty::new().header(header).content(content);
        empty.into_any_element()
    }
}

impl Render for FiltersPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = Input::new(&self.search)
            .id("search-filters")
            .aria_label("Search filters")
            .w(px(240.))
            .cleanable(true)
            .prefix(search_icon(cx));
        let all = match self.all.len() {
            1 => "1 filter".to_string(),
            count => format!("{} filters", thousands(count as u64)),
        };
        let count = match self.shown.len() {
            shown if shown == self.all.len() => all,
            shown => format!("{} of {all}", thousands(shown as u64)),
        };
        let shell = self.shell.upgrade();
        let is_offline = shell.is_some_and(|it| it.read(cx).is_offline());
        let bar = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pb_2()
            .gap_3()
            .child(search)
            .child(
                div()
                    .id("count")
                    .role(Role::Status)
                    .aria_label(count.clone())
                    .test_support()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .child(count),
            )
            .child(
                // They stay together at the right when there is no room next to the search field.
                h_flex()
                    .ml_auto()
                    .gap_3()
                    .child(self.create_board(is_offline, cx))
                    .child(self.create(cx)),
            );
        let body = match self.shown.is_empty() {
            true => self.nothing(cx),
            false => {
                let sizes: Vec<Size<Pixels>> = vec![size(px(0.), ROW); self.shown.len()];
                let rows = v_virtual_list(
                    cx.entity(),
                    "filter-rows",
                    Rc::new(sizes),
                    |this, range: Range<usize>, _, cx| {
                        let shell = this.shell.upgrade();
                        let is_offline = shell.is_some_and(|it| it.read(cx).is_offline());
                        stay_in_view(&mut this.cursor, &range, this.shown.len());
                        let rows = this.shown.get(range.clone()).unwrap_or_default().to_vec();
                        let rows = range.zip(&rows);
                        rows.map(|(at, it)| this.row(at, it, is_offline, cx))
                            .collect::<Vec<_>>()
                    },
                );
                let list = div()
                    .id("filters-table")
                    .role(Role::Table)
                    .aria_label("Filters")
                    .key_context(LIST)
                    .on_key_down(cx.listener(Self::on_key))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll);
                let all = v_flex().size_full().child(self.head(cx)).child(list);
                all.into_any_element()
            }
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .id("filters-page")
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .when(!self.all.is_empty(), |page| page.child(bar))
            .child(div().flex_1().min_h_0().child(body))
    }
}
