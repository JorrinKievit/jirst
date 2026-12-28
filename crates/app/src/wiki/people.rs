//! The people and groups of a site, and who is in a group.

use std::{collections::HashSet, ops::Range, rc::Rc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    Role, ScrollStrategy, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    search::fold,
    wiki::{
        Asked, WikiEvent,
        calls::people::{FORMER, Found, Group, Profile},
    },
};

use super::{links::with_shell, profile::People, screens::WikiScreen};
use crate::{
    releases::row_after,
    screens::Screen,
    shell::Shell,
    shortcuts::LIST,
    theme::{ActiveRoles, inner_ring},
    ui::{self, chosen, name, person, search_icon},
};

const ROW: gpui_kit::Pixels = px(44.);
/// After the last letter, before Confluence is asked. The copy answers at once.
const REST: Duration = Duration::from_millis(300);

#[derive(Clone, PartialEq)]
enum What {
    People,
    Groups,
    /// Who is in this one.
    Members(String),
}

#[derive(Clone)]
enum Row {
    Person {
        id: String,
        name: SharedString,
        email: Option<SharedString>,
    },
    Group {
        id: String,
        name: SharedString,
    },
    /// Asks for the next ones.
    More,
}

impl Row {
    fn id(&self) -> &str {
        match self {
            Row::Person { id, .. } | Row::Group { id, .. } => id,
            Row::More => "more",
        }
    }

    fn person(it: Profile) -> Row {
        Row::Person {
            id: it.id,
            name: it.name.into(),
            email: it.email.map(Into::into),
        }
    }

    fn group(it: Group) -> Row {
        Row::Group {
            id: it.id,
            name: it.name.into(),
        }
    }
}

pub struct PeopleView {
    people: Entity<People>,
    shell: WeakEntity<Shell>,
    what: What,
    search: Entity<InputState>,
    /// Of the group.
    title: Option<SharedString>,
    /// First those that the copy knows, then those that only Confluence has.
    rows: Vec<Row>,
    /// Where the list goes on in Confluence.
    next: Option<String>,
    trouble: Option<Asked>,
    asking: Option<Task<()>>,
    cursor: usize,
    focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    _typing: Subscription,
}

impl Focusable for PeopleView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PeopleView {
    /// Everyone, or who is in the group with this id.
    pub fn new(
        group: Option<&str>,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<PeopleView> {
        let (weak, people) = (cx.weak_entity(), shell.wiki.people.clone());
        let what = group.map_or(What::People, |id| What::Members(id.into()));
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search by name"));
            let typing = cx.subscribe_in(
                &search,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::Change => this.start(REST, cx),
                    InputEvent::PressEnter { .. } if !this.rows.is_empty() => {
                        this.focus.focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                },
            );
            let mut view = PeopleView {
                people,
                shell: weak,
                what,
                search,
                title: None,
                rows: Vec::new(),
                next: None,
                trouble: None,
                asking: None,
                cursor: 0,
                focus: cx.focus_handle().tab_stop(true),
                scroll: VirtualListScrollHandle::new(),
                _typing: typing,
            };
            view.start(Duration::ZERO, cx);
            view
        })
    }

    /// Without them nothing can have the keyboard.
    pub fn has_rows(&self) -> bool {
        !self.rows.is_empty()
    }

    #[cfg(test)]
    pub fn names(&self) -> Vec<String> {
        let name = |it: &Row| match it {
            Row::Person { name, .. } | Row::Group { name, .. } => name.to_string(),
            Row::More => "More".into(),
        };
        self.rows.iter().map(name).collect()
    }

    #[cfg(test)]
    pub fn search_focus(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }

    fn typed(&self, cx: &App) -> String {
        match self.what {
            // Confluence can't search in a group.
            What::Members(_) => String::new(),
            _ => self.search.read(cx).value().trim().to_string(),
        }
    }

    /// Looks from the start.
    fn start(&mut self, after: Duration, cx: &mut Context<Self>) {
        (self.next, self.trouble, self.cursor) = (None, None, 0);
        self.rows = match self.what {
            What::People => self.known(cx),
            _ => Vec::new(),
        };
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.ask(None, after, cx);
    }

    /// Those whose name is in the copy.
    fn known(&self, cx: &App) -> Vec<Row> {
        let typed = fold(&self.typed(cx));
        let all = self.people.read(cx).copy.read(|store| store.people());
        // Confluence is asked anyway, and it says when that doesn't work.
        let mut all = all.ok().flatten().unwrap_or_default();
        // Better nobody than apps between the people.
        let Some(apps) = self.apps(cx) else {
            return Vec::new();
        };
        let fits = |name: &str| {
            let name = format!(" {}", fold(name));
            typed
                .split_whitespace()
                .all(|it| name.contains(&format!(" {it}")))
        };
        all.retain(|(id, name)| name != FORMER && !apps.contains(id) && fits(name));
        all.sort_by_cached_key(|it| fold(&it.1));
        let row = |(id, name): (String, String)| Row::Person {
            id,
            name: name.into(),
            email: None,
        };
        all.into_iter().map(row).collect()
    }

    /// `None` when the copy can't say it.
    fn apps(&self, cx: &App) -> Option<HashSet<String>> {
        let apps = self.people.read(cx).copy.read(|store| store.apps());
        apps.ok().flatten()
    }

    /// Sync knows more about people. In a copy from before, some of them turn out to be apps.
    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        if *event != WikiEvent::People || self.what != What::People {
            return;
        }
        let apps = self.apps(cx).unwrap_or_default();
        let count = self.rows.len();
        self.rows.retain(|it| !apps.contains(it.id()));
        if self.rows.len() < count {
            self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
            cx.notify();
        }
    }

    fn ask(&mut self, next: Option<String>, after: Duration, cx: &mut Context<Self>) {
        let (ask, what) = (self.people.read(cx).ask.clone(), self.what.clone());
        let typed = self.typed(cx);
        let wants_title = self.title.is_none();
        // A new question ends the one before it.
        self.asking = Some(cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            let asking = cx.background_spawn(async move {
                let Some(ask) = ask else {
                    return (Err(Asked::Offline), None);
                };
                let next = next.as_deref();
                match &what {
                    What::People => {
                        let found = ask.people(&typed, next);
                        (found.map(|it| rows(it, Row::person)), None)
                    }
                    What::Groups => {
                        let found = ask.groups(&typed, next);
                        (found.map(|it| rows(it, Row::group)), None)
                    }
                    What::Members(id) => {
                        // Someone may know the name and not who is in it, and the other way round.
                        let title = wants_title.then(|| ask.group_name(id).ok()).flatten();
                        let found = ask.members(id, next);
                        (found.map(|it| rows(it, Row::person)), title)
                    }
                }
            });
            let (answer, title) = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                this.title = title.map(Into::into).or(this.title.take());
                match answer {
                    Ok((new, next)) => {
                        this.next = next;
                        this.add(new);
                    }
                    Err(why) => this.trouble = Some(why),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Puts these at the end, so nothing that someone looks at moves.
    fn add(&mut self, new: Vec<Row>) {
        self.rows.retain(|it| !matches!(it, Row::More));
        for row in new {
            match self.rows.iter_mut().find(|it| it.id() == row.id()) {
                // This one has the e-mail address too.
                Some(old) => *old = row,
                None => self.rows.push(row),
            }
        }
        self.rows.extend(self.next.is_some().then_some(Row::More));
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    fn show(&mut self, what: What, cx: &mut Context<Self>) {
        if self.what != what {
            self.what = what;
            self.start(Duration::ZERO, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = row_after(self.cursor, self.rows.len(), event) {
            self.cursor = to;
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        } else if matches!(&*event.keystroke.key, "enter" | "space")
            && !event.keystroke.modifiers.modified()
        {
            self.open(self.cursor, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn open(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = at;
        let to = match self.rows.get(at) {
            Some(Row::Person { id, .. }) => WikiScreen::Person { id: id.clone() },
            Some(Row::Group { id, .. }) => WikiScreen::Group { id: id.clone() },
            Some(Row::More) => {
                if self.asking.is_none() {
                    self.trouble = None;
                    self.ask(self.next.clone(), Duration::ZERO, cx);
                }
                return;
            }
            None => return,
        };
        with_shell(
            &self.shell,
            move |shell, window, cx| shell.go(Screen::Wiki(to), window, cx),
            window,
            cx,
        );
    }

    // Drawing.

    fn row(&self, at: usize, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let row = &self.rows[at];
        let has_ring = has_keyboard && at == self.cursor;
        let icon = |icon: IconName| {
            let icon = Icon::new(icon).small().text_color(roles.text_muted);
            h_flex().size_6().justify_center().child(icon)
        };
        let (front, title, about, said) = match row {
            Row::Person { id, name, email } => {
                let front = person(Some(name.clone()), cx).of(Some(id.clone()));
                let said = match email {
                    Some(email) => format!("{name}, {email}"),
                    None => name.to_string(),
                };
                (front.into_any_element(), name.clone(), email.clone(), said)
            }
            Row::Group { name, .. } => {
                let front = icon(IconName::Users).into_any_element();
                (front, name.clone(), None, format!("{name}, group"))
            }
            Row::More => {
                let title = match self.asking.is_some() {
                    true => "Asking Confluence…",
                    false => "Show more",
                };
                let front = icon(IconName::ChevronDown).into_any_element();
                (front, title.into(), None, title.to_string())
            }
        };
        let about = about.map(|it| {
            let line = div().text_xs().text_color(roles.text_muted);
            line.child(name("email", it))
        });
        let line = h_flex()
            .id(SharedString::from(format!("person-row-{}", row.id())))
            .role(Role::ListBoxOption)
            .aria_label(said)
            .aria_position_in_set(at)
            .when(has_ring, |it| it.aria_active_descendant())
            .test_support()
            .size_full()
            .px_2()
            .gap_3()
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .hover(|it| it.bg(roles.hover))
            .when(has_ring, |it| {
                it.shadow(vec![inner_ring(roles.accent_text, 2.)])
            })
            .child(div().flex_shrink_0().child(front))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(name("person-name", title))
                    .children(about),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.open(at, window, cx);
            }));
        div().h(ROW).px_2().child(line).into_any_element()
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        if let What::Members(_) = self.what {
            let title = self.title.clone().unwrap_or_else(|| "Group".into());
            let heading = ui::title(div()).id("group-name").role(Role::Heading);
            let heading = heading
                .aria_label(title.clone())
                .test_support()
                .child(title);
            return h_flex()
                .px_4()
                .pt_3()
                .pb_2()
                .child(heading)
                .into_any_element();
        }
        let tab = |id: &'static str, label: &'static str, what: What, cx: &mut Context<Self>| {
            let is_on = self.what == what;
            let button = Button::new(id).ghost().small().label(label);
            chosen(button.toggled(is_on), is_on, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.show(what.clone(), cx)))
        };
        let label = match self.what {
            What::Groups => "Search groups",
            _ => "Search people",
        };
        let input = Input::new(&self.search)
            .cleanable(true)
            .prefix(search_icon(cx))
            .aria_label(label);
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pt_3()
            .pb_2()
            .gap_2()
            .child(div().w(px(240.)).child(input))
            .child(
                h_flex()
                    .id("people-or-groups")
                    .role(Role::Group)
                    .aria_label("What to show")
                    .gap_0p5()
                    .child(tab("show-people", "People", What::People, cx))
                    .child(tab("show-groups", "Groups", What::Groups, cx)),
            )
            .into_any_element()
    }

    /// What someone has to know about the list. It keeps its room, so nothing moves.
    fn said(&self, cx: &App) -> SharedString {
        let has_rows = !self.rows.is_empty();
        let is_group = matches!(self.what, What::Members(_));
        match &self.trouble {
            Some(Asked::Offline) if self.what == What::People => {
                "No connection, so these are only people that Jirst knows.".into()
            }
            Some(Asked::NotAllowed) if is_group => {
                "Confluence doesn't show you who is in this group.".into()
            }
            Some(Asked::NotAllowed) => "Confluence doesn't let you look for this.".into(),
            Some(why) => format!("{why}.").into(),
            None if self.asking.is_some() => "Asking Confluence…".into(),
            None if has_rows => SharedString::default(),
            None if is_group => "Nobody is in this group.".into(),
            None if !self.typed(cx).is_empty() => "Nothing has a name like that.".into(),
            None => "Nothing here that you can see.".into(),
        }
    }
}

type Rows = (Vec<Row>, Option<String>);

fn rows<T>(found: Found<T>, row: fn(T) -> Row) -> Rows {
    (found.all.into_iter().map(row).collect(), found.next)
}

impl Render for PeopleView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match self.what {
            What::People => "People",
            What::Groups => "Groups",
            What::Members(_) => "Who is in this group",
        };
        let said = self.said(cx);
        let again = self.trouble.is_some().then(|| {
            let button = Button::new("ask-people-again").link().xsmall();
            button
                .label("Try again")
                .on_click(cx.listener(|this, _, window, cx| {
                    // The button goes.
                    match this.what {
                        What::Members(_) => this.focus.focus(window, cx),
                        _ => this.search.focus_handle(cx).focus(window, cx),
                    }
                    this.trouble = None;
                    this.ask(this.next.clone(), Duration::ZERO, cx);
                }))
        });
        let note = h_flex()
            .id("people-said")
            .aria_label(said.clone())
            .test_support()
            .flex_shrink_0()
            .h_6()
            .px_4()
            .gap_2()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(LiveRegion::new("people-heard", said))
            .children(again);
        let sizes = Rc::new(vec![size(px(0.), ROW); self.rows.len()]);
        let list = v_virtual_list(
            cx.entity(),
            "people-rows",
            sizes,
            |this, range: Range<usize>, window, cx| {
                let has_keyboard =
                    this.focus.is_focused(window) && window.last_input_was_keyboard();
                range
                    .map(|at| this.row(at, has_keyboard, cx))
                    .collect::<Vec<_>>()
            },
        );
        let list = div()
            .id("people")
            .role(Role::ListBox)
            .aria_label(label)
            .aria_size_of_set(self.rows.len())
            .key_context(LIST)
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex_1()
            .min_h_0()
            .child(list.size_full().track_scroll(&self.scroll))
            .vertical_scrollbar(&self.scroll);
        v_flex()
            .size_full()
            .child(self.bar(cx))
            .child(note)
            .child(list)
    }
}
