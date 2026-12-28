//! The side panel: a page beside the open one. A work item is in the panel that Jira has. There is one
//! at a time, in the same place and with the same width.

use std::collections::VecDeque;

use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, Window,
    assets::IconName,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    prelude::*,
};
use jirst_core::search::Part;

use super::{
    links::How,
    page::{Goal, PageView, Where},
    side::Side,
};
use crate::shell::Shell;

#[derive(Default)]
pub struct SidePanel {
    front: Option<Entity<PageView>>,
    /// Where "Back" goes in it. The last one is the nearest.
    before: Vec<Entity<PageView>>,
    /// What comes when the front one closes. The first one is next.
    behind: VecDeque<Waits>,
    /// What had the keyboard when it opened, such as the link.
    back_to: Option<FocusHandle>,
}

fn let_go(page: &Entity<PageView>, cx: &mut gpui_kit::App) {
    if let Some(editor) = page.read(cx).editor.clone() {
        editor.update(cx, |it, cx| it.let_go(cx));
    }
}

enum Waits {
    /// Something else took its place.
    Page {
        page: Entity<PageView>,
        before: Vec<Entity<PageView>>,
    },
    Content(u64, Option<Goal>),
    Item(u64, Option<Part>),
}

impl SidePanel {
    /// Every page that has a view in here.
    pub fn pages(&self) -> Vec<Entity<PageView>> {
        let behind = self.behind.iter().flat_map(|it| match it {
            Waits::Page { page, before } => before.iter().chain([page]).collect(),
            _ => Vec::new(),
        });
        let front = self.before.iter().chain(&self.front);
        front.chain(behind).cloned().collect()
    }

    /// Closes what is in front, and stores what someone typed there.
    pub fn let_go(&mut self, cx: &mut gpui_kit::App) {
        let pages = std::mem::take(&mut self.before).into_iter();
        pages
            .chain(self.front.take())
            .for_each(|it| let_go(&it, cx));
    }

    /// The same for everything in it.
    pub fn close(&mut self, cx: &mut gpui_kit::App) {
        self.pages().iter().for_each(|it| let_go(it, cx));
        *self = SidePanel::default();
    }

    /// The content behind it that has no view yet.
    pub fn waiting(&self) -> impl Iterator<Item = u64> {
        self.behind.iter().filter_map(|it| match it {
            Waits::Content(id, _) => Some(*id),
            _ => None,
        })
    }

    /// Confluence made something that was only here.
    pub fn content_is_made(&mut self, was: u64, now: u64) {
        for it in &mut self.behind {
            if let Waits::Content(id, _) = it
                && *id == was
            {
                *id = now;
            }
        }
    }

    /// Nothing in here goes to this content any more. Whether it is in front, for
    /// [`Shell::close_side`].
    pub fn forget(&mut self, id: u64, cx: &gpui_kit::App) -> bool {
        let is_other = |page: &Entity<PageView>| page.read(cx).id != id;
        self.before.retain(is_other);
        self.behind.retain_mut(|it| match it {
            Waits::Page { page, before } => {
                before.retain(is_other);
                is_other(page)
            }
            Waits::Content(it, _) => *it != id,
            Waits::Item(..) => true,
        });
        self.front.as_ref().is_some_and(|it| !is_other(it))
    }
}

impl Shell {
    /// The page in the side panel, when that shows.
    pub(crate) fn side_page(&self) -> Option<Entity<PageView>> {
        // It is beside a screen of Confluence, and waits while someone is elsewhere.
        self.screens.wiki()?;
        self.wiki.side.front.clone()
    }

    /// Whether a page can open beside this screen. Not beside one of Jira, nor its docs: it would
    /// close the work item and show nowhere.
    pub(crate) fn has_side(&self) -> bool {
        self.screens.wiki().is_some() && self.open_docs().is_none()
    }

    pub(crate) fn shows_side(&self) -> bool {
        self.side_page().is_some()
    }

    /// Without room beside the screen, it is in its place.
    pub(crate) fn side_covers(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.shows_side() && self.widest_panel(window, cx).is_none()
    }

    pub(crate) fn side_has_keyboard(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        let page = self.side_page();
        page.is_some_and(|it| it.read(cx).has_keyboard(window, cx))
    }

    /// How many wait behind the open one, and whether there is a way back in it.
    pub(crate) fn side_counts(&self) -> (usize, bool) {
        if self.screens.wiki().is_none() {
            return (0, false);
        }
        (
            self.wiki.side.behind.len(),
            !self.wiki.side.before.is_empty(),
        )
    }

    pub(crate) fn open_at_side(
        &mut self,
        id: u64,
        goal: Option<Goal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let by_key = window.last_input_was_keyboard();
        if !self.shows_side() {
            self.wiki.side.back_to = match self.panel.read(cx).item() {
                // It comes back when this closes.
                Some(item) => {
                    self.panel.update(cx, |panel, cx| panel.close(cx));
                    self.wiki.side.behind.push_front(Waits::Item(item, None));
                    self.before_panel.take()
                }
                None => window.focused(cx),
            };
        }
        let had_keyboard = self.side_has_keyboard(window, cx);
        self.wiki.side.before.clear();
        self.show_at_side(id, goal, cx);
        self.focus_side(by_key || had_keyboard, window, cx);
    }

    /// Follows a link in the side panel itself.
    pub(super) fn go_in_side(
        &mut self,
        id: u64,
        goal: Option<Goal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.wiki.side.front.clone();
        if let Some(page) = here.filter(|it| it.read(cx).id == id) {
            return page.update(cx, |page, cx| page.start_at(goal, cx));
        }
        self.wiki.side.before.extend(self.wiki.side.front.take());
        self.show_at_side(id, goal, cx);
        self.focus_side(true, window, cx);
    }

    fn show_at_side(&mut self, id: u64, goal: Option<Goal>, cx: &mut Context<Self>) {
        let page = PageView::new(id, Where::Side, self, cx);
        page.update(cx, |page, cx| page.start_at(goal, cx));
        self.wiki.side.front = Some(page);
        self.screen_changed(cx);
        cx.notify();
    }

    fn focus_side(&self, wants_it: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.side_page()
            && (wants_it || self.side_covers(window, cx))
        {
            page.read(cx).focus(cx).focus(window, cx);
        }
    }

    /// Puts content behind what is in the side panel. With nothing in there, it opens.
    pub(super) fn put_behind(
        &mut self,
        id: u64,
        goal: Option<Goal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shows_side() && self.panel.read(cx).item().is_none() {
            return self.open_at_side(id, goal, window, cx);
        }
        self.wiki.side.behind.push_back(Waits::Content(id, goal));
        self.say_behind(cx);
    }

    /// Opens a work item in the panel of Jira, or puts it behind what is at the side.
    pub(super) fn item_beside(
        &mut self,
        item: u64,
        part: Option<Part>,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let How::Tab(how) = how {
            return self.open_item_tab(item, part, how, window, cx);
        }
        let is_free = !self.shows_side() && self.panel.read(cx).item().is_none();
        // Nothing waits behind it next to the docs of a space in Jira.
        if how == How::Behind && !is_free && self.open_docs().is_none() {
            self.wiki.side.behind.push_back(Waits::Item(item, part));
            return self.say_behind(cx);
        }
        let by_key = window.last_input_was_keyboard();
        self.show_in_panel(item, window, cx);
        self.show_part(part, cx);
        if by_key {
            self.panel.read(cx).focus.clone().focus(window, cx);
        }
    }

    fn show_part(&mut self, part: Option<Part>, cx: &mut Context<Self>) {
        if let Some(part) = part {
            self.panel
                .update(cx, |panel, cx| panel.go_to_part(part, cx));
        }
    }

    fn say_behind(&mut self, cx: &mut Context<Self>) {
        let text = match self.wiki.side.behind.len() {
            1 => "Opens when you close the side panel".into(),
            count => format!("{count} wait behind the side panel"),
        };
        self.say(text, cx);
        self.tell_waiting(cx);
    }

    /// A work item takes its place, and gives it back. Whether the keyboard was in it.
    pub(crate) fn put_side_away(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.shows_side() {
            return false;
        }
        let had_keyboard = self.side_has_keyboard(window, cx);
        let side = &mut self.wiki.side;
        let before = std::mem::take(&mut side.before);
        if let Some(page) = side.front.take() {
            side.behind.push_front(Waits::Page { page, before });
        }
        if had_keyboard {
            self.before_panel = side.back_to.take();
        }
        self.tell_waiting(cx);
        had_keyboard
    }

    /// Opens what waited behind the side panel. Whether there was something.
    pub(crate) fn next_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.screens.wiki().is_none() {
            return false;
        }
        let back_to = self.before_panel.take();
        self.tell_waiting(cx);
        while let Some(next) = self.wiki.side.behind.pop_front() {
            match next {
                Waits::Page { page, before } => {
                    page.update(cx, |page, cx| page.show(cx));
                    self.wiki.side.front = Some(page);
                    self.wiki.side.before = before;
                    self.screen_changed(cx);
                }
                Waits::Content(id, goal) => self.show_at_side(id, goal, cx),
                Waits::Item(item, part) => {
                    // It can be gone by now.
                    if self.item(item).is_none() {
                        continue;
                    }
                    self.show_in_panel(item, window, cx);
                    self.show_part(part, cx);
                    self.before_panel = back_to.or(self.wiki.side.back_to.take());
                    self.panel.read(cx).focus.clone().focus(window, cx);
                    return true;
                }
            }
            let side = &mut self.wiki.side;
            side.back_to = back_to.or(side.back_to.take());
            self.focus_side(true, window, cx);
            cx.notify();
            return true;
        }
        self.before_panel = back_to;
        false
    }

    /// What someone typed there is stored before anything is done with a draft that they left.
    fn let_go_of_side(&mut self, cx: &mut Context<Self>) {
        self.wiki.side.let_go(cx);
    }

    /// Closes what is in front, and gives the keyboard back to where it was.
    pub(crate) fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.let_go_of_side(cx);
        cx.notify();
        if self.next_beside(window, cx) {
            return;
        }
        self.screen_changed(cx);
        let back = self.wiki.side.back_to.take();
        // A link that scrolled away can't get it.
        let back = back.filter(|it| self.focus().contains(it, window) && it.is_rendered(window));
        let page = self.open_page().map(|it| it.read(cx).focus(cx));
        let to = back.or(page).unwrap_or_else(|| self.view_focus.clone());
        to.focus(window, cx);
    }

    /// Closes the side panel for the screen that it was in the place of. What waits behind it stays,
    /// and the page on that screen says so.
    pub(crate) fn drop_side(&mut self, cx: &mut Context<Self>) {
        self.let_go_of_side(cx);
        self.wiki.side.back_to = None;
        self.leave_drafts(cx);
        self.tell_waiting(cx);
    }

    /// In a window without room for both, what is in front of the screen makes place for what someone
    /// opens there.
    pub(crate) fn uncover_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screens.side() != Side::Confluence {
            return;
        }
        let panel = self.panel.read(cx).focus.clone();
        let had_keyboard = self.side_has_keyboard(window, cx) || panel.contains_focused(window, cx);
        let (side, item) = (self.side_covers(window, cx), self.panel_covers(window, cx));
        if side {
            self.drop_side(cx);
        }
        if item {
            self.panel.update(cx, |panel, cx| panel.close(cx));
            self.tell_waiting(cx);
        }
        if had_keyboard && (side || item) {
            let page = self.open_page().map(|it| it.read(cx).focus(cx));
            let to = page.unwrap_or_else(|| self.view_focus.clone());
            to.focus(window, cx);
        }
    }

    /// Shows what waits, when nothing is at the side.
    pub(crate) fn show_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.before_panel = window.focused(cx);
        self.next_beside(window, cx);
    }

    /// Everything that can show how many wait is drawn again.
    fn tell_waiting(&self, cx: &mut Context<Self>) {
        for page in self.shown_pages().into_iter().flatten() {
            page.update(cx, |_, cx| cx.notify());
        }
        self.panel.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn back_in_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.wiki.side.before.pop() else {
            return;
        };
        page.update(cx, |page, cx| page.show(cx));
        self.wiki.side.front = Some(page);
        self.screen_changed(cx);
        self.focus_side(true, window, cx);
        cx.notify();
    }

    /// Shows the page of the side panel on the main screen, as far as someone was in it.
    fn side_to_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.side_page() else {
            return;
        };
        let (id, place) = {
            let page = page.read(cx);
            (page.id, page.place(cx))
        };
        self.drop_side(cx);
        self.open_content(id, None, How::Here, Where::Main, window, cx);
        // Without room, the page says that something waits.
        if self.widest_panel(window, cx).is_some() {
            self.next_beside(window, cx);
        }
        if let Some(page) = self.open_page() {
            page.update(cx, |page, cx| page.go_to_place(place, cx));
            page.read(cx).focus(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// "Back" of the window goes back in the side panel first, when someone is in it.
    pub(crate) fn goes_back_in_side(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let goes = self.side_counts().1 && self.side_has_keyboard(window, cx);
        if goes {
            self.back_in_side(window, cx);
        }
        goes
    }
}

/// The buttons that only the side panel has, for the end of the row above a page.
pub fn buttons(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let waiting = page.shell()?.read(cx).side_counts().0;
    if page.place != Where::Side {
        let shell = page.shell()?;
        let shell = shell.read(cx);
        // The panel says it itself.
        let is_free = !shell.shows_side() && shell.panel.read(cx).item().is_none();
        return (is_free && waiting > 0).then(|| {
            let next = next(waiting, "Show what waits in the side panel");
            next.on_click(cx.listener(|page, _, window, cx| {
                page.with_shell(Shell::show_waiting, window, cx);
            }))
            .into_any_element()
        });
    }
    type Act = fn(&mut Shell, &mut Window, &mut Context<Shell>);
    let button = |id: &'static str, icon: IconName, label: &'static str, act: Act| {
        Button::new(id)
            .ghost()
            .small()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |page, _, window, cx| page.with_shell(act, window, cx)))
    };
    let main = button(
        "side-to-main",
        IconName::Maximize,
        "Open as main screen",
        Shell::side_to_main,
    );
    let close = button("close-side", IconName::X, "Close", Shell::close_side);
    let next = (waiting > 0).then(|| {
        next(waiting, "Close this one and show the next").on_click(cx.listener(
            |page, _, window, cx| {
                page.with_shell(Shell::close_side, window, cx);
            },
        ))
    });
    let all = h_flex().flex_shrink_0().children(next).child(main);
    Some(all.child(close).into_any_element())
}

/// How many wait behind what is at the side, as a button.
pub fn next(waiting: usize, tooltip: &'static str) -> Button {
    Button::new("next-in-side")
        .ghost()
        .small()
        .label(format!("Next ({waiting})"))
        .tooltip(tooltip)
}

/// The way back in the side panel.
pub fn back(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let has_way = page.place == Where::Side && page.shell()?.read(cx).side_counts().1;
    let button = has_way.then(|| {
        Button::new("back-in-side")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .tooltip("Back")
            .accessibility_label("Back")
            .on_click(cx.listener(|page, _, window, cx| {
                page.with_shell(Shell::back_in_side, window, cx);
            }))
    });
    button.map(IntoElement::into_any_element)
}
