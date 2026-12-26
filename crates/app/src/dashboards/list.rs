//! The list of dashboards: the starred ones, your own and those of others.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, Entity, FocusHandle, IntoElement, KeyDownEvent, Pixels,
    Render, Role, ScrollStrategy, SharedString, Subscription, WeakEntity, Window,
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
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{dashboards::Dashboard, model::RefKind, store::Store};

use super::share::dashboard_menu;
use crate::{
    releases::OFFLINE,
    screens::Screen,
    share::{all_called, host},
    shell::{LocalCopy, Shell},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{Hint, name, person, search_icon, section, stay_in_view},
};

const ROW: Pixels = px(40.);
const HEADING: Pixels = px(36.);

/// The button that stars a dashboard or takes the star away.
pub fn star(id: SharedString, name: &str, is_starred: bool, cx: &App) -> Button {
    let roles = cx.roles();
    let (icon, colour, label) = match is_starred {
        true => (IconName::StarFill, roles.star, "Remove star"),
        false => (IconName::Star, roles.line_input, "Star this dashboard"),
    };
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon).text_color(colour))
        .tooltip(label)
        .accessibility_label(format!("{label}: {name}"))
}

struct Shown {
    id: String,
    name: SharedString,
    /// The default dashboard has none.
    owner: Option<SharedString>,
    owner_id: Option<String>,
    viewers: SharedString,
    is_starred: bool,
    /// One of [`GROUPS`]. It stays there after a click on its star, until the list opens again,
    /// so nothing moves under the pointer.
    group: &'static str,
    /// Everything that the search looks in, in small letters.
    words: String,
    about: Dashboard,
}

const GROUPS: [&str; 3] = ["Starred", "Yours", "Shared with you"];

enum Row {
    Heading(&'static str),
    /// Its place in `Dashboards::all`.
    Dashboard(usize),
}

impl Row {
    fn height(&self) -> Pixels {
        match self {
            Row::Heading(_) => HEADING,
            Row::Dashboard(_) => ROW,
        }
    }
}

pub struct Dashboards {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    /// The id of this person.
    me: String,
    search: Entity<InputState>,
    all: Vec<Shown>,
    rows: Vec<Row>,
    host: String,
    /// The row that the keyboard is on. Tab goes only through the buttons of that one.
    cursor: usize,
    /// The name in that row.
    row_focus: FocusHandle,
    width: Rc<Cell<Pixels>>,
    scroll: VirtualListScrollHandle,
    _typing: Subscription,
}

impl Dashboards {
    pub fn new(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> Entity<Dashboards> {
        let (this, copy) = (cx.weak_entity(), shell.copy.clone());
        let me = shell.session().account.account_id.clone();
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search dashboards"));
            let typing = cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.cursor = 0;
                    this.arrange(cx);
                    this.scroll.set_offset(point(px(0.), px(0.)));
                }
            });
            let mut list = Dashboards {
                shell: this,
                copy,
                me,
                search,
                all: Vec::new(),
                rows: Vec::new(),
                host: host(&shell.session().credentials.site),
                cursor: 0,
                row_focus: cx.focus_handle(),
                // Close enough for the first frame, beside the sidebar.
                width: Rc::new(Cell::new(
                    window.viewport_size().width - shell.sidebar_width(cx),
                )),
                scroll: VirtualListScrollHandle::new(),
                _typing: typing,
            };
            list.read(cx);
            list
        })
    }

    /// Someone goes to this list, so each row can move to its own group.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.all.clear();
        self.read(cx);
    }

    /// Reads the dashboards again. Unreadable ones are only missing.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let read = |store: &Store| {
            let starred = store.starred_dashboards().ok()?;
            let raw = store.references(RefKind::Dashboard).ok()?;
            let all = store.dashboards().ok()?.into_iter().map(|it| {
                let json = raw.iter().find(|raw| raw.id == it.id).map(|raw| &raw.json);
                let viewers = json.map(|it| all_called(&it["sharePermissions"], &self.host));
                let viewers = viewers.unwrap_or_default().into_iter();
                let viewers: Vec<_> = viewers.map(|(_, name)| name.to_string()).collect();
                let viewers = match viewers.is_empty() {
                    true => "Private".to_string(),
                    false => viewers.join(", "),
                };
                let owner = it.owner.as_ref().map(|owner| owner.name.clone());
                let is_mine = it.owner.as_ref().is_some_and(|owner| owner.id == self.me);
                let is_starred = starred.contains(&it.id);
                let words = [&*it.name, owner.as_deref().unwrap_or_default(), &viewers];
                Shown {
                    words: words.join("\n").to_lowercase(),
                    is_starred,
                    group: match (is_starred, is_mine) {
                        (true, _) => GROUPS[0],
                        (_, true) => GROUPS[1],
                        _ => GROUPS[2],
                    },
                    owner: owner.map(SharedString::from),
                    owner_id: it.owner.as_ref().map(|owner| owner.id.clone()),
                    viewers: viewers.into(),
                    name: it.name.clone().into(),
                    id: it.id.clone(),
                    about: it,
                }
            });
            Some(all.collect::<Vec<_>>())
        };
        let all = self.copy.store.borrow().as_ref().and_then(read);
        let mut all = all.unwrap_or_default();
        for it in &mut all {
            if let Some(old) = self.all.iter().find(|old| old.id == it.id) {
                it.group = old.group;
            }
        }
        self.all = all;
        self.all.sort_by_cached_key(|it| it.name.to_lowercase());
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_lowercase();
        self.rows = Vec::new();
        for group in GROUPS {
            let all = self.all.iter().enumerate();
            let found = all.filter(|(_, it)| it.group == group && it.words.contains(&words));
            let found: Vec<_> = found.map(|(at, _)| Row::Dashboard(at)).collect();
            if !found.is_empty() {
                self.rows.push(Row::Heading(group));
                self.rows.extend(found);
            }
        }
        // Never on a heading.
        let last = self.rows.len().saturating_sub(1);
        self.cursor = self.cursor.clamp(1.min(last), last);
        if let Some(Row::Heading(_)) = self.rows.get(self.cursor) {
            self.cursor += 1;
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.modified() {
            return;
        }
        let rows = self.rows.iter().enumerate();
        let mut rows = rows.filter(|(_, row)| matches!(row, Row::Dashboard(_)));
        let to = match &*key.key {
            "up" => rows.rfind(|(at, _)| *at < self.cursor),
            "down" => rows.find(|(at, _)| *at > self.cursor),
            "home" => rows.next(),
            "end" => rows.next_back(),
            _ => return,
        };
        cx.stop_propagation();
        if let Some((at, _)) = to {
            self.cursor = at;
        }
        // The heading of the first one comes along.
        let shown = if self.cursor == 1 { 0 } else { self.cursor };
        self.scroll.scroll_to_item(shown, ScrollStrategy::Nearest);
        self.row_focus.focus(window, cx);
        cx.notify();
    }

    fn flip_star(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let mut store = self.copy.store.borrow_mut();
        let is_done = store
            .as_mut()
            .is_some_and(|it| it.star_dashboard(id, on).is_ok());
        drop(store);
        if let Some(it) = self.all.iter_mut().find(|it| is_done && it.id == id) {
            it.is_starred = on;
            cx.notify();
        }
    }

    fn row(&self, place: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let line = h_flex().w_full().h(row.height()).px_4();
        let it = match row {
            Row::Heading(name) => {
                let heading = section(*name, cx).id(*name).role(Role::Heading);
                let heading = heading.aria_label(*name).test_support();
                return line.items_end().pb_1().child(heading).into_any_element();
            }
            Row::Dashboard(at) => &self.all[*at],
        };
        let has_cursor = place == self.cursor;
        let (to_open, to_star, on) = (it.id.clone(), it.id.clone(), !it.is_starred);
        let star = star(
            format!("star-{}", it.id).into(),
            &it.name,
            it.is_starred,
            cx,
        );
        let star = star
            .tab_stop(has_cursor)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.cursor = place;
                this.flip_star(&to_star, on, cx);
            }));
        let open = Button::new(SharedString::from(format!("open-{}", it.id)))
            .link()
            .tab_stop(has_cursor)
            .when(has_cursor, |open| open.track_focus(&self.row_focus))
            .accessibility_label(format!("Open {}", it.name))
            .min_w_0()
            .max_w_full()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(name("name", it.name.clone())),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let (shell, to) = (this.shell.clone(), Screen::Dashboard(to_open.clone()));
                // It draws this list, which is busy now.
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
                });
            }));
        let (shell, about) = (self.shell.clone(), it.about.clone());
        let more = Button::new(SharedString::from(format!("more-{}", it.id)))
            .ghost()
            .small()
            .tab_stop(has_cursor)
            .icon(Icon::new(IconName::Ellipsis).text_color(roles.text_muted))
            .accessibility_label(format!("More actions for {}", it.name))
            .hint("More actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                dashboard_menu(menu, &shell, &about, cx)
            });
        let width = self.width.get();
        let cell = |width: f32, cell: Div| cell.w(px(width)).flex_shrink_0().min_w_0();
        let (owner, owner_id) = (it.owner.clone(), it.owner_id.clone());
        let owner_name = owner.clone().unwrap_or("Jira".into());
        let label = format!("{}, owner {owner_name}, for {}", it.name, it.viewers);
        line.id(SharedString::from(format!("dashboard-{}", it.id)))
            .role(Role::ListItem)
            .aria_label(label)
            .test_support()
            .gap_3()
            .border_b_1()
            .border_color(roles.line)
            .text_sm()
            // Its icon lines up with the heading.
            .child(div().ml(px(-6.)).child(star))
            .child(h_flex().flex_1().min_w(px(120.)).child(open))
            .when(width >= px(480.), |row| {
                let who = h_flex().gap_2();
                let who = who.children(owner.map(|it| person(Some(it), cx).of(owner_id)));
                row.child(cell(180., who.child(name("owner", owner_name))))
            })
            .when(width >= px(640.), |row| {
                let who = div().text_color(roles.text_muted);
                row.child(cell(200., who.child(name("viewers", it.viewers.clone()))))
            })
            .child(more)
            .into_any_element()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, text) = match self.all.is_empty() {
            true => (
                "No dashboards yet",
                "Yours and those that others share with you show up here.",
            ),
            false => (
                "No dashboards match",
                "Look for a name, an owner, a space or a group.",
            ),
        };
        let clear = (!self.all.is_empty()).then(|| {
            let clear = Button::new("clear-search").label("Clear search");
            clear.on_click(cx.listener(|this, _, window, cx| {
                let search = this.search.clone();
                search.update(cx, |search, cx| search.set_value("", window, cx));
                this.arrange(cx);
            }))
        });
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let empty = Empty::new().header(header);
        let empty = empty.when_some(clear, |empty, clear| {
            empty.content(EmptyContent::new().child(clear))
        });
        empty.into_any_element()
    }
}

impl Render for Dashboards {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = Input::new(&self.search)
            .id("search-dashboards")
            .aria_label("Search dashboards")
            .w(px(240.))
            .cleanable(true)
            .prefix(search_icon(cx));
        let slides = (!self.all.is_empty()).then(|| {
            Button::new("slide-show")
                .ghost()
                .small()
                .icon(Icon::new(IconName::Presentation).text_color(cx.roles().text_muted))
                .accessibility_label("Slide show…")
                .tooltip("Slide show…")
                .when(self.width.get() >= px(560.), |it| it.label("Slide show…"))
                .on_click(cx.listener(|this, _, window, cx| {
                    let shell = this.shell.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.ask_slide_show(window, cx));
                    });
                }))
        });
        let shell = self.shell.upgrade();
        let is_offline = shell.as_ref().is_some_and(|it| it.read(cx).is_offline());
        let deleted = shell.and_then(|it| it.read(cx).deleted_dashboards());
        let deleted = deleted.map(|url| {
            Button::new("deleted-dashboards")
                .link()
                .small()
                .icon(IconName::ExternalLink)
                .label("Restore a deleted one")
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let create = Button::new("create-dashboard")
            .icon(IconName::Plus)
            .label("Create dashboard")
            .disabled(is_offline)
            .when(is_offline, |it| it.tooltip(OFFLINE))
            .on_click(cx.listener(|this, _, window, cx| {
                let shell = this.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.create_dashboard(window, cx));
                });
            }));
        let content = match self.rows.is_empty() {
            true => self.nothing(cx),
            false => {
                let sizes = self.rows.iter().map(|row| size(px(0.), row.height()));
                let list = v_virtual_list(
                    cx.entity(),
                    "all-dashboards",
                    Rc::new(sizes.collect()),
                    |this, range: Range<usize>, _, cx| {
                        stay_in_view(&mut this.cursor, &range, this.rows.len());
                        if let Some(Row::Heading(_)) = this.rows.get(this.cursor) {
                            this.cursor += 1;
                        }
                        let rows = range.clone().zip(&this.rows[range]);
                        rows.map(|(at, row)| this.row(at, row, cx))
                            .collect::<Vec<_>>()
                    },
                );
                let list = div()
                    .id("dashboards")
                    .role(Role::List)
                    .aria_label("Dashboards")
                    .key_context(LIST)
                    .on_key_down(cx.listener(Self::on_key))
                    .test_support()
                    .size_full()
                    .child(list.size_full().track_scroll(&self.scroll));
                list.vertical_scrollbar(&self.scroll).into_any_element()
            }
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_4()
                    .pb_2()
                    .gap_2()
                    .child(search)
                    .child(div().flex_1())
                    .children(slides)
                    // It needs the room of the search field in a narrow window.
                    .children(deleted.filter(|_| self.width.get() >= px(640.)))
                    .child(create),
            )
            .child(div().flex_1().min_h_0().child(content))
    }
}
