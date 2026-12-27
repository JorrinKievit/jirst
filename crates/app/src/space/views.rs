//! Saved views: how someone wants to see a list, timeline or plan, under a name. Jira keeps its own
//! to itself, so these are only here.

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, IntoElement, Render, Role,
    SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    shell::LocalCopy,
    theme::ActiveRoles,
    ui::{chosen, name},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedView<T> {
    pub name: String,
    pub view: T,
    /// Tells it apart while the list is open, also after it moved.
    #[serde(skip)]
    key: usize,
}

/// Someone wants to see this.
pub struct Chosen<T>(pub T);

/// What the button and its list call them.
pub struct Called {
    pub button: &'static str,
    pub all: &'static str,
    pub name: &'static str,
    pub new: &'static str,
    pub mine: &'static str,
}

const VIEWS: Called = Called {
    button: "Views",
    all: "Saved views",
    name: "Name of this view",
    new: "Save as new view",
    mine: "Only you see these. Jira doesn't share its own views.",
};

/// A name that someone is typing.
struct Naming {
    /// The place of the view that gets it. `None` for a new one.
    of: Option<usize>,
    input: Entity<InputState>,
    _typing: Subscription,
}

/// The button with the saved views of one screen.
pub struct Views<T> {
    called: Called,
    copy: LocalCopy,
    /// Where they are kept.
    setting: String,
    all: Vec<SavedView<T>>,
    /// What is on screen.
    now: Option<T>,
    /// The place of the one that was opened last.
    open: Option<usize>,
    /// Views that Jirst has itself. Nobody can change those.
    built_in: Vec<(&'static str, T)>,
    /// The name of the one that was opened last, when it is one of those.
    open_built_in: Option<&'static str>,
    naming: Option<Naming>,
    /// What was deleted while the list is open, and its place.
    deleted: Option<(usize, SavedView<T>)>,
    is_shown: bool,
    /// Stored views that this Jirst can't read. They stay behind the others.
    unread: Vec<Value>,
    /// Not when what is stored can't be read at all, because saving would replace it.
    can_save: bool,
    /// Views that only open in the browser: why, and the name and address of each.
    elsewhere: (&'static str, Vec<(SharedString, SharedString)>),
}

/// Puts the real id of a work item in place of the temporary one, as the store does in settings.
/// Nothing else looks like that number.
pub(super) fn with_real_id<T: Serialize + DeserializeOwned>(it: &mut T, was: u64, id: u64) {
    let now = serde_json::to_string(it).map(|it| it.replace(&was.to_string(), &id.to_string()));
    if let Some(now) = now.ok().and_then(|now| serde_json::from_str(&now).ok()) {
        *it = now;
    }
}

impl<T: 'static> EventEmitter<Chosen<T>> for Views<T> {}

impl<T: Serialize + DeserializeOwned + PartialEq + Clone + 'static> Views<T> {
    /// `kind` is "list", "timeline" or "plan", and `id` that of the space, board or plan.
    pub fn new(kind: &'static str, id: &str, copy: LocalCopy) -> Views<T> {
        let setting = format!("app.views.{kind}.{id}");
        let mut views = Views {
            called: VIEWS,
            copy,
            setting,
            all: Vec::new(),
            now: None,
            open: None,
            built_in: Vec::new(),
            open_built_in: None,
            naming: None,
            deleted: None,
            is_shown: false,
            unread: Vec::new(),
            can_save: false,
            elsewhere: Default::default(),
        };
        views.read();
        views
    }

    pub fn called(self, called: Called) -> Views<T> {
        Views { called, ..self }
    }

    /// The one that someone put first.
    pub fn first(&self) -> Option<&T> {
        self.all.first().map(|it| &it.view)
    }

    /// Lists views that Jirst can't show, with the reason.
    pub fn set_elsewhere(
        &mut self,
        why: &'static str,
        all: Vec<(SharedString, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        if self.elsewhere != (why, all.clone()) {
            self.elsewhere = (why, all);
            cx.notify();
        }
    }

    /// Another screen of the same space can have changed them.
    fn read(&mut self) {
        let open = self.open.and_then(|at| self.all.get(at)).cloned();
        let all = self.stored();
        self.can_save = all.is_some();
        (self.all, self.unread) = (Vec::new(), Vec::new());
        for it in all.unwrap_or_default() {
            match serde_json::from_value(it.clone()) {
                Ok(view) => self.all.push(view),
                Err(_) => self.unread.push(it),
            }
        }
        self.number();
        self.open = open.and_then(|open| self.all.iter().position(|it| it.name == open.name));
    }

    /// `None` when they can't be read.
    fn stored(&self) -> Option<Vec<Value>> {
        let store = self.copy.store.borrow();
        match store.as_ref()?.setting(&self.setting).ok()? {
            Some(all) => serde_json::from_str(&all).ok(),
            None => Some(Vec::new()),
        }
    }

    /// Something else is on screen, and [`Views::set_now`] tells what.
    pub fn read_again(&mut self) {
        self.read();
        (self.now, self.open, self.open_built_in) = (None, None, None);
    }

    fn number(&mut self) {
        for (at, it) in self.all.iter_mut().enumerate() {
            it.key = at;
        }
    }

    /// Views to choose besides those that someone saved.
    pub fn set_built_in(&mut self, all: Vec<(&'static str, T)>) {
        self.built_in = all;
    }

    /// Says what is on screen now.
    pub fn set_now(&mut self, now: T, cx: &mut Context<Self>) {
        if self.now.is_none() {
            self.open = self.all.iter().position(|it| it.view == now);
            let built_in = self.built_in.iter().find(|it| it.1 == now);
            let built_in = built_in.filter(|_| self.open.is_none());
            self.open_built_in = built_in.map(|it| it.0);
        }
        if self.now.as_ref() != Some(&now) {
            self.now = Some(now);
            cx.notify();
        }
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        with_real_id(&mut self.all, was, id);
        with_real_id(&mut self.unread, was, id);
        if let Some((_, it)) = &mut self.deleted {
            with_real_id(&mut it.view, was, id);
        }
        self.number();
        with_real_id(&mut self.now, was, id);
        cx.notify();
    }

    fn save(&self, cx: &mut Context<Self>) {
        let all: Result<Vec<_>, _> = self.all.iter().map(serde_json::to_value).collect();
        let all = all.map(|all| Value::from([all, self.unread.clone()].concat()).to_string());
        if self.can_save
            && let Ok(all) = all
            && let Some(store) = self.copy.store.borrow_mut().as_mut()
        {
            // Without it, only the next start is different.
            let _ = store.set_setting(&self.setting, &all);
        }
        cx.notify();
    }

    fn show(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(it) = self.all.get(at) else { return };
        (self.open, self.open_built_in) = (Some(at), None);
        self.is_shown = false;
        cx.emit(Chosen(it.view.clone()));
        cx.notify();
    }

    fn show_built_in(&mut self, name: &'static str, cx: &mut Context<Self>) {
        let it = self.built_in.iter().find(|it| it.0 == name);
        let Some((_, view)) = it else { return };
        (self.open, self.open_built_in) = (None, Some(name));
        self.is_shown = false;
        cx.emit(Chosen(view.clone()));
        cx.notify();
    }

    /// The name of the open view, and how it was saved.
    fn open_view(&self) -> Option<(&str, &T)> {
        let own = self.open.and_then(|at| self.all.get(at));
        let own = own.map(|it| (&*it.name, &it.view));
        let mut built_in = self.built_in.iter();
        let built_in = built_in.find(|it| Some(it.0) == self.open_built_in);
        own.or(built_in.map(|(name, view)| (*name, view)))
    }

    /// Whether what is on screen isn't as the open view was saved.
    fn is_changed(&self) -> bool {
        let open = self.open_view();
        open.is_some_and(|(_, view)| self.now.as_ref() != Some(view))
    }

    fn save_changes(&mut self, cx: &mut Context<Self>) {
        if let Some((at, now)) = self.open.zip(self.now.clone())
            && let Some(open) = self.all.get_mut(at)
        {
            open.view = now;
            self.save(cx);
        }
    }

    fn start_name(&mut self, of: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let was = of.and_then(|at| Some(self.all.get(at)?.name.clone()));
        let hint = self.called.name;
        let input = cx.new(|cx| {
            let input = InputState::new(window, cx).placeholder(hint);
            input.default_value(was.unwrap_or_default())
        });
        let typing = cx.subscribe(&input, |this, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.take_name(cx);
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.naming = Some(Naming {
            of,
            input,
            _typing: typing,
        });
        cx.notify();
    }

    fn take_name(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = &self.naming else { return };
        let name = naming.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        match (naming.of, self.now.clone()) {
            (Some(at), _) => {
                if let Some(it) = self.all.get_mut(at) {
                    it.name = name;
                }
            }
            (None, Some(view)) => {
                // The deleted one can come back.
                let deleted = self.deleted.iter().map(|it| &it.1);
                let keys = self.all.iter().chain(deleted).map(|it| it.key + 1);
                let key = keys.max().unwrap_or(0);
                self.all.push(SavedView { name, view, key });
                (self.open, self.open_built_in) = (Some(self.all.len() - 1), None);
            }
            (None, None) => return,
        }
        self.naming = None;
        self.save(cx);
    }

    fn put(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from.max(to) >= self.all.len() {
            return;
        }
        self.naming = None;
        let it = self.all.remove(from);
        self.all.insert(to, it);
        self.open = self.open.map(|open| match open {
            open if open == from => to,
            open if from < open && open <= to => open - 1,
            open if to <= open && open < from => open + 1,
            open => open,
        });
        self.save(cx);
    }

    fn delete(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.all.len() {
            return;
        }
        self.deleted = Some((at, self.all.remove(at)));
        self.open = self.open.filter(|open| *open != at);
        self.open = self.open.map(|open| open - usize::from(open > at));
        self.naming = None;
        self.save(cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some((at, it)) = self.deleted.take() {
            let at = at.min(self.all.len());
            self.naming = None;
            self.open = self.open.map(|open| open + usize::from(open >= at));
            self.all.insert(at, it);
            self.save(cx);
        }
    }

    fn name_field(&self, naming: &Naming, cx: &mut Context<Self>) -> AnyElement {
        let input = Input::new(&naming.input)
            .id("view-name")
            .small()
            .aria_label(self.called.name);
        let save = Button::new("save-name").small().label("Save");
        h_flex()
            .gap_1()
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                cx.stop_propagation();
                this.naming = None;
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().child(input))
            .child(save.on_click(cx.listener(|this, _, _, cx| this.take_name(cx))))
            .into_any_element()
    }

    fn row(&self, at: usize, it: &SavedView<T>, cx: &mut Context<Self>) -> AnyElement {
        if let Some(naming) = self.naming.as_ref().filter(|naming| naming.of == Some(at)) {
            return self.name_field(naming, cx);
        }
        let is_open = self.open == Some(at);
        let title = SharedString::from(it.name.clone());
        let open = Button::new(("open-view", it.key))
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .justify_start()
            .aria_selected(is_open)
            .accessibility_label(title.clone())
            .child(div().w_full().min_w_0().child(name("view", title.clone())))
            .on_click(cx.listener(move |this, _, _, cx| this.show(at, cx)));
        let key = it.key;
        type Act<T> = fn(&mut Views<T>, usize, &mut Window, &mut Context<Views<T>>);
        let tool = |id: &'static str,
                    icon: IconName,
                    label: &'static str,
                    can: bool,
                    act: Act<T>,
                    cx: &mut Context<Self>| {
            Button::new((id, key))
                .ghost()
                .xsmall()
                .icon(icon)
                .disabled(!can)
                .tooltip(label)
                .accessibility_label(format!("{label}: {title}"))
                .on_click(cx.listener(move |this, _, window, cx| act(this, at, window, cx)))
        };
        let last = self.all.len() - 1;
        h_flex()
            .id(("view-row", key))
            .gap_0p5()
            .child(chosen(open, is_open, cx))
            .child(tool(
                "first-view",
                IconName::ArrowUpToLine,
                "Make it the first",
                at > 0,
                |this, at, _, cx| this.put(at, 0, cx),
                cx,
            ))
            .child(tool(
                "view-up",
                IconName::ArrowUp,
                "Move up",
                at > 0,
                |this, at, _, cx| this.put(at, at - 1, cx),
                cx,
            ))
            .child(tool(
                "view-down",
                IconName::ArrowDown,
                "Move down",
                at < last,
                |this, at, _, cx| this.put(at, at + 1, cx),
                cx,
            ))
            .child(tool(
                "rename-view",
                IconName::Pencil,
                "Rename",
                true,
                |this, at, window, cx| this.start_name(Some(at), window, cx),
                cx,
            ))
            .child(tool(
                "delete-view",
                IconName::Trash,
                "Delete",
                true,
                |this, at, _, cx| this.delete(at, cx),
                cx,
            ))
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.all.iter().enumerate();
        let rows: Vec<_> = rows.map(|(at, it)| self.row(at, it, cx)).collect();
        let is_new = |naming: &&Naming| naming.of.is_none();
        let new = match self.naming.as_ref().filter(is_new) {
            Some(naming) => self.name_field(naming, cx),
            None => {
                let new = Button::new("new-view")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label(self.called.new)
                    .on_click(cx.listener(|this, _, window, cx| this.start_name(None, window, cx)));
                let has_changes = self.open.is_some() && self.is_changed();
                let changes = has_changes.then(|| {
                    let changes = Button::new("save-changes").small().label("Save changes");
                    changes.on_click(cx.listener(|this, _, _, cx| this.save_changes(cx)))
                });
                h_flex()
                    .gap_1()
                    .child(new)
                    .children(changes)
                    .into_any_element()
            }
        };
        let undo = self.deleted.as_ref().map(|(_, it)| {
            let undo = Button::new("undo-delete").link().xsmall().label("Undo");
            h_flex()
                .gap_2()
                .px_2()
                .text_xs()
                .child(name("deleted", format!("Deleted {}", it.name)))
                .child(undo.on_click(cx.listener(|this, _, _, cx| this.undo(cx))))
        });
        let built_in = self.built_in.iter().map(|(title, _)| {
            let (title, is_open) = (*title, self.open_built_in == Some(*title));
            let open = Button::new(SharedString::from(format!("built-in-{title}")))
                .ghost()
                .small()
                .w_full()
                .justify_start()
                .aria_selected(is_open)
                .accessibility_label(title)
                // Not `label`: that one is in the middle.
                .child(div().flex_1().child(name("built-in", title)))
                .on_click(cx.listener(move |this, _, _, cx| this.show_built_in(title, cx)));
            chosen(open, is_open, cx)
        });
        let built_in: Vec<_> = built_in.collect();
        let built_in = (!built_in.is_empty()).then(|| {
            let line = div().my_1().h(px(1.)).bg(cx.roles().line);
            v_flex().gap_1().children(built_in).child(line)
        });
        let mine = match (self.can_save, self.unread.is_empty()) {
            (false, _) => "Your saved views can't be read, so what you save here won't be kept.",
            (_, false) => "This Jirst can't read some of your views. They are kept.",
            _ => self.called.mine,
        };
        let mine = div()
            .id("only-mine")
            .role(Role::Note)
            .aria_label(mine)
            .px_2()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(mine)
            .test_support();
        let (why, all) = &self.elsewhere;
        let elsewhere = all.iter().enumerate().map(|(at, (title, url))| {
            let url = url.clone();
            Button::new(("view-elsewhere", at))
                .ghost()
                .small()
                .w_full()
                .justify_start()
                .accessibility_label(format!("{title}. {why}"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(name("elsewhere", title.clone())),
                )
                .child(Icon::new(IconName::ExternalLink).xsmall())
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let elsewhere: Vec<_> = elsewhere.collect();
        let elsewhere = (!elsewhere.is_empty()).then(|| {
            let line = div().my_1().h(px(1.)).bg(cx.roles().line);
            let title = div().px_2().text_xs().text_color(cx.roles().text_muted);
            v_flex()
                .child(line)
                .child(title.child("In Confluence"))
                .child(
                    v_flex()
                        .id("views-elsewhere")
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .children(elsewhere),
                )
                .child(
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(*why),
                )
        });
        v_flex()
            .w(px(360.))
            .gap_1()
            .children(built_in)
            .child(
                v_flex()
                    .id("view-rows")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .gap_1()
                    .children(rows),
            )
            .children(undo)
            .child(new)
            .child(mine)
            .children(elsewhere)
            .into_any_element()
    }
}

impl<T: Serialize + DeserializeOwned + PartialEq + Clone + 'static> Render for Views<T> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self
            .open_view()
            .map_or(self.called.button.into(), |it| it.0.to_string());
        let changed = self.is_changed().then_some(", changed");
        let label = format!("{title}{}", changed.unwrap_or_default());
        let button = Button::new("views")
            .ghost()
            .small()
            .max_w(px(240.))
            .icon(IconName::Bookmark)
            .dropdown_caret(true)
            .accessibility_label(format!("{}: {label}", self.called.all))
            .child(
                h_flex()
                    .min_w_0()
                    .child(name("open-name", title))
                    .children(changed.map(|it| div().flex_shrink_0().child(it))),
            );
        let this = cx.weak_entity();
        Popover::new("saved-views")
            .p_2()
            .open(self.is_shown)
            .on_open_change(cx.listener(|this, is_open: &bool, _, cx| {
                this.is_shown = *is_open;
                this.read();
                (this.naming, this.deleted) = (None, None);
                cx.notify();
            }))
            .trigger(button)
            .content(move |_, _, cx: &mut Context<_>| {
                let app: &mut App = cx;
                let list = this.update(app, |this, cx| this.list(cx));
                list.unwrap_or_else(|_| div().into_any_element())
            })
    }
}
