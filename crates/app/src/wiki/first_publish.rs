//! The questions before a page is published for the first time: as what, where it goes, who can
//! see it and a comment for the version. Everything is filled in, so Enter is enough.

use std::{rc::Rc, sync::Arc};

use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render, Role,
    SharedString, Subscription, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, IndexPath, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        list::{List, ListDelegate, ListItem, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    search::fold,
    store::StoreError,
    wiki::{
        Content, Kind, Node, Space, Store,
        edits::{DraftPlace, MakeAs, NotNow, Spot},
        find::Known,
    },
};

use super::{
    actions::Target,
    copy::WikiCopy,
    drafts::{LOST, untitled},
    edit::{EditPage, How},
    edit_bar::MAKES,
    finder::Finder,
    links::look_of,
    restrict,
};
use crate::{
    theme::ActiveRoles,
    ui::{chosen, enter_bar, name, problem},
};

pub const CANT_READ: &str = "Jirst can't read its copy of Confluence";
/// More than this isn't listed. Typing finds the rest.
const MOST: usize = 50;

/// Something that a page can go below, or the top of a space.
#[derive(Clone)]
pub(super) struct Spotted {
    pub space: Space,
    pub parent: Option<(u64, SharedString)>,
    /// Next to the overview, where Confluence doesn't show it.
    pub is_hidden: bool,
    icon: IconName,
    /// The titles above it.
    about: SharedString,
    /// In a tree, how far it is to the right.
    level: usize,
}

/// What someone chose in the list, or nothing.
pub(super) type Chose = Rc<dyn Fn(Option<Spotted>, &mut Window, &mut App)>;

/// The list of places.
pub(super) struct Places {
    pub known: Option<Arc<Known>>,
    pub has_failed: bool,
    /// The page itself and what is below it.
    pub except: Vec<u64>,
    pub kind: Kind,
    pub space: u64,
    /// Without words it shows all of the space, in this order. Empty for a list of the first ones.
    pub tree: Vec<Node>,
    /// Whether "Other content" is a place too.
    pub can_hide: bool,
    query: String,
    found: Vec<Spotted>,
    selected: Option<IndexPath>,
    chose: Chose,
}

impl Places {
    pub fn new(kind: Kind, space: u64, except: Vec<u64>, finder: &Finder, chose: Chose) -> Places {
        Places {
            known: finder.known().cloned(),
            has_failed: finder.has_failed,
            except,
            kind,
            space,
            tree: Vec::new(),
            can_hide: false,
            query: String::new(),
            found: Vec::new(),
            selected: None,
            chose,
        }
    }

    fn is_tree(&self) -> bool {
        self.query.trim().is_empty() && !self.tree.is_empty() && self.kind != Kind::Blog
    }

    pub fn look(&mut self) {
        self.found.clear();
        let Some(known) = &self.known else { return };
        let words = fold(&self.query);
        let words: Vec<&str> = words.split_whitespace().collect();
        let mut spaces: Vec<&Space> = known.spaces.iter().collect();
        spaces.retain(|it| {
            let name = fold(&format!("{} {}", it.name, it.key));
            it.may_make(self.kind) && words.iter().all(|word| name.contains(word))
        });
        spaces.sort_by_cached_key(|it| (it.id != self.space, it.name.to_lowercase()));
        // Without words, only this one and what is in it.
        let most = if words.is_empty() && self.kind != Kind::Blog {
            1
        } else {
            5
        };
        let tops = spaces
            .into_iter()
            .take(if self.kind == Kind::Blog { MOST } else { most });
        self.found.extend(tops.map(|it| Spotted {
            space: it.clone(),
            parent: None,
            is_hidden: false,
            icon: IconName::BookOpen,
            about: match self.kind {
                Kind::Blog => "Blog of the space".into(),
                _ => "Below the overview".into(),
            },
            level: 0,
        }));
        if self.kind == Kind::Blog {
            return;
        }
        if self.is_tree() {
            return self.look_in_tree();
        }
        let fits = |it: &Content| {
            !self.except.contains(&it.id)
                && it.may_make_below()
                && known
                    .space(it.space)
                    .is_some_and(|space| space.home != Some(it.id) && space.may_make(Kind::Page))
        };
        for it in known.named(&words, self.space, MOST, fits) {
            let Some(space) = known.space(it.space) else {
                continue;
            };
            let above = known.above(it.id).join(" / ");
            self.found.push(Spotted {
                space: space.clone(),
                parent: Some((it.id, untitled(&it.title))),
                is_hidden: false,
                icon: look_of(it.kind, it.live).0,
                about: match above.is_empty() {
                    true => space.name.clone().into(),
                    false => format!("{} / {above}", space.name).into(),
                },
                level: 0,
            });
        }
        // "Hide" finds it too, not only its name.
        let hide = fold("Other content, hide hidden from the tree");
        if words.iter().all(|word| hide.contains(word))
            && let Some(space) = known.space(self.space).cloned()
        {
            self.look_at_hiding(space);
        }
    }

    /// All of the space below its name, and "Other content" at the end.
    fn look_in_tree(&mut self) {
        let Some(space) = self.found.first().map(|it| it.space.clone()) else {
            return;
        };
        let known = self.known.as_ref();
        for node in &self.tree {
            let row = known.and_then(|it| it.get(node.id));
            // What is only here can't have anything below it that Confluence has.
            let fits = !is_new(node.id) && row.is_none_or(Content::may_make_below);
            if self.except.contains(&node.id) || space.home == Some(node.id) || !fits {
                continue;
            }
            self.found.push(Spotted {
                space: space.clone(),
                parent: Some((node.id, untitled(&node.title))),
                is_hidden: false,
                icon: look_of(node.kind, node.live).0,
                about: "".into(),
                level: node.level,
            });
        }
        self.look_at_hiding(space);
    }

    fn look_at_hiding(&mut self, space: Space) {
        if self.can_hide {
            self.found.push(Spotted {
                space,
                parent: None,
                is_hidden: true,
                icon: IconName::EyeOff,
                about: "Hidden from the tree, but people can find and open it".into(),
                level: 0,
            });
        }
    }
}

/// These with everything below them.
pub(super) fn with_below(store: &Store, mut all: Vec<u64>) -> Result<Vec<u64>, StoreError> {
    let mut at = 0;
    while let Some(id) = all.get(at) {
        let more = store.children(*id)?.into_iter().map(|it| it.id);
        let more: Vec<_> = more.filter(|it| !all.contains(it)).collect();
        all.extend(more);
        at += 1;
    }
    Ok(all)
}

impl Places {
    /// The copy was read again. Gives the place of the same row, or of the best one.
    pub fn read_again(&mut self, finder: (Option<Arc<Known>>, bool)) -> Option<IndexPath> {
        let was = self.selected.and_then(|at| self.found.get(at.row));
        let was = was.map(Spotted::at);
        (self.known, self.has_failed) = finder;
        self.look();
        // The same one, wherever it is now. Else the best one, as after a letter.
        let same = self.found.iter().position(|it| Some(it.at()) == was);
        let is_asked = was.is_some() || !self.query.is_empty();
        let first = (is_asked && !self.found.is_empty()).then_some(0);
        same.or(first).map(|row| IndexPath::default().row(row))
    }
}

impl Spotted {
    fn at(&self) -> (u64, Option<u64>, bool) {
        let parent = self.parent.as_ref().map(|it| it.0);
        (self.space.id, parent, self.is_hidden)
    }

    pub fn new(space: Space, parent: Option<&Content>) -> Spotted {
        Spotted {
            space,
            parent: parent.map(|it| (it.id, untitled(&it.title))),
            is_hidden: false,
            icon: IconName::BookOpen,
            about: "".into(),
            level: 0,
        }
    }

    pub fn title(&self) -> SharedString {
        match (&self.parent, self.is_hidden) {
            (Some((_, title)), _) => title.clone(),
            (None, true) => "Other content".into(),
            (None, false) => self.space.name.clone().into(),
        }
    }
}

impl ListDelegate for Places {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.found.len()
    }

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        self.look();
        // So Enter takes the best one.
        cx.defer_in(window, |list, window, cx| {
            let first = (!list.delegate().found.is_empty()).then(IndexPath::default);
            list.set_selected_index(first, window, cx);
        });
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let it = self.found.get(at.row)?;
        let muted = cx.roles().text_muted;
        let about = (!it.about.is_empty()).then(|| {
            let about = div().min_w_0().text_xs().text_color(muted);
            about.child(name("place-about", it.about.clone()))
        });
        // Every row is as high as the first, and those of a tree have one line.
        let words = match self.is_tree() {
            true => h_flex().gap_2(),
            false => v_flex(),
        };
        let words = words
            .flex_1()
            .min_w_0()
            .child(name("place", it.title()))
            .children(about);
        let line = h_flex()
            .w_full()
            .relative()
            .min_w_0()
            // As in the tree itself, a deep one keeps room for its title.
            .pl(px(12. * it.level.min(8) as f32))
            .gap_2()
            .text_sm()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .child(Icon::new(it.icon).small().text_color(muted))
            .child(words);
        let item = ListItem::new(at).py_1().px_2().rounded(cx.theme().radius);
        Some(item.child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, _: &App) -> Option<SharedString> {
        let it = self.found.get(at.row)?;
        let title = it.title();
        Some(match it.about.is_empty() {
            true => format!("{title}, level {}", it.level + 1).into(),
            false => format!("{title}, {}", it.about).into(),
        })
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let text = match (&self.known, self.has_failed) {
            (None, true) => CANT_READ,
            (None, false) => "Looking…",
            _ => "Nothing found where you can put a page",
        };
        let line = div().py_3().px_2().text_sm();
        line.text_color(cx.roles().text_muted).child(text)
    }

    fn set_selected_index(
        &mut self,
        at: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = at;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let to = self.selected.and_then(|at| self.found.get(at.row));
        let Some(to) = to.cloned() else { return };
        let chose = self.chose.clone();
        window.defer(cx, move |window, cx| chose(Some(to), window, cx));
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let chose = self.chose.clone();
        window.defer(cx, move |window, cx| chose(None, window, cx));
    }
}

pub struct FirstPublish {
    editor: Entity<EditPage>,
    copy: WikiCopy,
    id: u64,
    title: String,
    make: MakeAs,
    /// `None` when the space that it was started in is gone.
    space: Option<Space>,
    parent: Option<(u64, SharedString)>,
    is_lost: bool,
    /// The list, when someone chooses another place.
    places: Option<Entity<ListState<Places>>>,
    finder: Entity<Finder>,
    change: FocusHandle,
    comment: Entity<InputState>,
    problem: Option<SharedString>,
    /// With who can see it where it goes. `None` when the copy can't be read.
    target: Option<Target>,
    me: String,
    stays: bool,
    _hears: [Subscription; 3],
}

/// Opens it for the draft in this editor, which has a title.
pub fn open(
    editor: Entity<EditPage>,
    place: DraftPlace,
    title: String,
    stays: bool,
    finder: Entity<Finder>,
    window: &mut Window,
    cx: &mut App,
) {
    let spot = place.spot;
    let read = editor.read(cx).copy.read(|store| {
        let space = store.space(spot.space)?;
        let home = space.as_ref().and_then(|it| it.home);
        let parent = spot.parent.filter(|it| Some(*it) != home);
        let parent = parent.map(|it| store.content(it)).transpose()?.flatten();
        Ok((space, parent.map(|it| (it.id, untitled(&it.title)))))
    });
    let Ok(Some((space, parent))) = read else {
        return editor.update(cx, |it, cx| it.say(CANT_READ, cx));
    };
    let form = cx.new(|cx| {
        let hint = "What is this about?";
        let comment = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let typing = cx.subscribe_in(
            &comment,
            window,
            |this: &mut FirstPublish, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.publish(window, cx);
                }
            },
        );
        let news = cx.observe_in(
            &finder,
            window,
            |this: &mut FirstPublish, finder, window, cx| {
                let (known, has_failed) = {
                    let finder = finder.read(cx);
                    (finder.known().cloned(), finder.has_failed)
                };
                if let Some(list) = &this.places {
                    list.update(cx, |list, cx| {
                        let now = list.delegate_mut().read_again((known, has_failed));
                        list.set_selected_index(now, window, cx);
                        cx.notify();
                    });
                }
            },
        );
        let (id, copy, page, shell) = {
            let editor = editor.read(cx);
            let (page, shell) = (editor.page.clone(), editor.shell.clone());
            (editor.id, editor.copy.clone(), page, shell)
        };
        // It reads again after each change, also of what is above it.
        let changed = match page.upgrade() {
            Some(page) => cx.observe(&page, |this: &mut FirstPublish, _, cx| this.look_who(cx)),
            None => Subscription::new(|| {}),
        };
        let me = shell.read_with(cx, |it, _| it.session().account.account_id.clone());
        let mut form = FirstPublish {
            editor,
            copy,
            id,
            title,
            make: spot.make,
            space,
            parent,
            is_lost: place.is_gone,
            places: None,
            finder,
            change: cx.focus_handle(),
            comment,
            problem: None,
            target: None,
            me: me.unwrap_or_default(),
            stays,
            _hears: [typing, news, changed],
        };
        form.look(cx);
        form
    });
    let comment = form.read(cx).comment.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .bg(cx.roles().menu)
            .title("Publish")
            .w(px(480.))
            .entrance(DialogEntrance::None)
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .child(form.clone())
    });
    window.defer(cx, move |window, cx| {
        comment.focus_handle(cx).focus(window, cx)
    });
}

impl FirstPublish {
    fn spot(&self) -> Option<Spot> {
        let space = self.space.as_ref()?;
        let parent = self.parent.as_ref().map(|it| it.0).or(space.home);
        Some(Spot {
            make: self.make,
            space: space.id,
            parent: parent.filter(|_| self.make != MakeAs::BlogPost),
        })
    }

    /// Whether it can go there.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.problem = match self.spot() {
            None => Some(NotNow::NoPlace.to_string().into()),
            Some(spot) => {
                let (id, title) = (self.id, &self.title);
                match self
                    .copy
                    .read(|store| store.why_not_there(id, title, &spot))
                {
                    Ok(Some(problem)) => problem.map(SharedString::from),
                    _ => Some(CANT_READ.into()),
                }
            }
        };
        self.look_who(cx);
    }

    /// Who can see it there.
    fn look_who(&mut self, cx: &mut Context<Self>) {
        let (id, parent) = (self.id, self.spot().and_then(|it| it.parent));
        let read = self
            .copy
            .read(|store| Target::read_below(store, id, parent));
        self.target = read.ok().flatten().flatten();
        if let Some(target) = &mut self.target {
            // The copy can be some letters behind.
            target.content.title = self.title.clone();
        }
        cx.notify();
    }

    fn restrict(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let shell = self.editor.read(cx).shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                restrict::open_for(shell, target, window, cx)
            });
        });
    }

    fn choose_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder.update(cx, |finder, cx| finder.start(cx));
        let below = self.copy.read(|store| with_below(store, vec![self.id]));
        let finder = self.finder.read(cx);
        let form = cx.weak_entity();
        let chose: Chose = Rc::new(move |to, window, cx| {
            let _ = form.update(cx, |form, cx| match to {
                Some(to) => form.goes_to(to, window, cx),
                None => form.keep_place(window, cx),
            });
        });
        let space = self.space.as_ref().map_or(0, |it| it.id);
        let except = below.ok().flatten().unwrap_or(vec![self.id]);
        let mut places = Places::new(self.make.kind().0, space, except, finder, chose);
        places.look();
        let list = cx.new(|cx| ListState::new(places, window, cx).searchable(true));
        list.update(cx, |list, cx| list.focus(window, cx));
        self.places = Some(list);
        cx.notify();
    }

    fn goes_to(&mut self, to: Spotted, window: &mut Window, cx: &mut Context<Self>) {
        (self.space, self.parent) = (Some(to.space), to.parent);
        self.is_lost = false;
        self.look(cx);
        self.keep_place(window, cx);
    }

    /// The list goes.
    fn keep_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.take().is_some() {
            self.change.focus(window, cx);
            cx.notify();
        }
    }

    fn publish_as(&mut self, make: MakeAs, window: &mut Window, cx: &mut Context<Self>) {
        self.make = make;
        // The list was about another kind.
        self.keep_place(window, cx);
        self.look(cx);
    }

    fn publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.look(cx);
        let Some(spot) = self.spot().filter(|_| self.problem.is_none()) else {
            return;
        };
        let how = How {
            comment: self.comment.read(cx).value().to_string(),
            stays: self.stays && self.make != MakeAs::LiveDoc,
        };
        window.close_dialog(cx);
        let editor = self.editor.clone();
        window.defer(cx, move |window, cx| {
            editor.update(cx, |it, cx| it.publish_first(spot, how, window, cx));
        });
    }

    /// Who sees it there, and whether only some people do. What something above it restricts counts
    /// too.
    fn audience(&self) -> (SharedString, bool) {
        let Some(target) = &self.target else {
            return ("Jirst can't read who can see it".into(), false);
        };
        let own = target.limits.first().and_then(|it| it.2.as_ref());
        let above = target.limited_by();
        if let Some(view) = own.map(|it| &it.view).filter(|it| !it.is_everyone()) {
            let is_on = view.people.contains(&self.me);
            let others = view.people.len() + view.groups.len() - usize::from(is_on);
            let who = match (is_on, others) {
                (true, 0) => "Only you can see it".into(),
                (true, 1) => "Only you and one other on its list can see it".into(),
                (true, _) => format!("Only you and {others} others on its list can see it"),
                (false, _) => "Only the people on its list can see it".to_string(),
            };
            let also = above.filter(|_| others > 0);
            let also = also.map(|(_, title, _)| format!(", if they can see “{title}”"));
            return (format!("{who}{}", also.unwrap_or_default()).into(), true);
        }
        let space = self.space.as_ref().map_or("this space", |it| &it.name);
        let who = match (above, &self.parent, self.make) {
            (Some((_, title, _)), ..) => format!("Only people who can see “{title}” can see it"),
            // Its name is right above this, and can be long.
            (_, Some(_), MakeAs::Page | MakeAs::LiveDoc) => {
                "Everyone who can see the page above it can see it".into()
            }
            _ => format!("Everyone who can see the space {space} can see it"),
        };
        let is_open = own.is_none_or(|it| it.edit.is_everyone());
        let edit = if is_open {
            ""
        } else {
            ", and only some people can edit it"
        };
        (format!("{who}{edit}").into(), above.is_some() || !is_open)
    }
}

impl Render for FirstPublish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, sunken) = (cx.roles().text_muted, cx.roles().sunken);
        let label = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let small = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let kinds = MAKES.map(|(make, words)| {
            let (kind, live) = make.kind();
            let is_on = self.make == make;
            let id = format!("as-{}", words.to_lowercase().replace(' ', "-"));
            chosen(Button::new(SharedString::from(id)), is_on, cx)
                .toggled(is_on)
                .small()
                .icon(look_of(kind, live).0)
                .label(words)
                .accessibility_label(format!("Publish as: {words}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.publish_as(make, window, cx);
                }))
        });
        let about_kind: SharedString = match self.make {
            MakeAs::Page => "In the content tree, and it changes when someone publishes.".into(),
            MakeAs::LiveDoc => "In the content tree, and everyone sees each change at once.".into(),
            MakeAs::BlogPost => "In the blog of the space, by its date.".into(),
        };
        let (space, below): (SharedString, SharedString) = match &self.space {
            Some(space) => (
                space.name.clone().into(),
                match (&self.parent, self.make) {
                    (_, MakeAs::BlogPost) => "In the blog".into(),
                    (Some((_, title)), _) => format!("Below {title}").into(),
                    (None, _) => "Below the overview".into(),
                },
            ),
            None => ("Choose a place".into(), "Its space is gone".into()),
        };
        let place = h_flex()
            .id("goes-to")
            .role(Role::Label)
            .aria_label(format!("Goes to {space}, {below}"))
            .test_support()
            .px_3()
            .py_2()
            .gap_2()
            .rounded(cx.theme().radius)
            .bg(sunken)
            .text_sm()
            .child(Icon::new(IconName::BookOpen).small().text_color(muted))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(name("goes-to-space", space))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(name("goes-to-below", below)),
                    ),
            )
            .child(
                Button::new("change-place")
                    .small()
                    .label("Change")
                    .accessibility_label("Change where it goes")
                    .track_focus(&self.change)
                    .on_click(
                        cx.listener(|this, _, window, cx| match this.places.is_some() {
                            true => this.keep_place(window, cx),
                            false => this.choose_place(window, cx),
                        }),
                    ),
            );
        let places = self.places.as_ref().map(|list| {
            div()
                .id("places")
                .test_support()
                // The dialog would close too.
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.keep_place(window, cx);
                }))
                .h(px(180.))
                .border_1()
                .border_color(cx.roles().line)
                .rounded(cx.theme().radius)
                .child(
                    List::new(list)
                        .search_placeholder("Search pages and spaces")
                        .p_1(),
                )
        });
        let (audience, is_limited) = self.audience();
        let audience = format!("{audience}.");
        let icon = match is_limited {
            true => IconName::Lock,
            false => IconName::LockOpen,
        };
        let who = h_flex()
            .id("seen-by")
            // The dialog keeps its height with a short sentence.
            .min_h(px(60.))
            .role(Role::Label)
            .aria_label(audience.clone())
            .test_support()
            .px_3()
            .py_2()
            .gap_2()
            .rounded(cx.theme().radius)
            .bg(sunken)
            .text_sm()
            .child(Icon::new(icon).small().flex_shrink_0().text_color(muted))
            .child(div().flex_1().min_w_0().child(audience))
            .child(
                Button::new("change-seen-by")
                    .small()
                    .label("Change")
                    .accessibility_label("Change who can see it")
                    .disabled(self.target.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.restrict(window, cx))),
            );
        let is_lost = self.is_lost && self.make != MakeAs::BlogPost;
        let lost = is_lost.then(|| {
            let line = div().id("lost-place").test_support();
            line.child(small(LOST.into()))
        });
        let comment = Input::new(&self.comment)
            .id("first-comment")
            .aria_label("Comment, optional");
        let publish = Button::new("publish-now")
            .primary()
            .label(match self.make {
                MakeAs::LiveDoc => "Create live doc",
                _ => "Publish",
            })
            .on_click(cx.listener(|this, _, window, cx| this.publish(window, cx)));
        let cancel = Button::new("cancel-publish")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Publish as"))
                    .child(h_flex().flex_wrap().gap_2().children(kinds))
                    .child(small(about_kind)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Where"))
                    .child(place)
                    .children(places)
                    .children(lost),
            )
            .child(v_flex().gap_1().child(label("Who can see it")).child(who))
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Comment"))
                    .child(comment)
                    .child(small(
                        "Optional. People see it in the version history.".into(),
                    )),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    // Next to the buttons, so nothing moves when it comes.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_10()
                            .children(self.problem.clone().map(|it| problem(it, cx))),
                    )
                    .child(cancel)
                    .child(publish),
            )
    }
}
