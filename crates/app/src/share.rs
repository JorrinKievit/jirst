//! Who can see or change a filter or dashboard: the list in its dialog, and what to call each of
//! them.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Role, SharedString, Subscription, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    ask::{FieldKind, FormField, Questions},
    edits::Person,
    facts::Named,
    forms::May,
    model::RefKind,
    site::SiteUrl,
    site_changes::{FilterForm, Share},
};
use serde_json::{Value, json};

use crate::{
    edit::{ask, why},
    fields::{FieldEditor, FieldEvent, FieldPlace, Help},
    releases::dialog::{Kind, Row, Values},
    shell::Shell,
    theme::ActiveRoles,
    ui::{name, problem},
};

/// A share, and what to call it.
pub type Called = (Share, SharedString);

/// The shares whose names came by.
#[derive(Default)]
pub struct Known(RefCell<Vec<Called>>);

impl Known {
    pub fn new(all: Vec<Called>) -> Rc<Known> {
        Rc::new(Known(RefCell::new(all)))
    }

    fn add(&self, share: Share, name: SharedString) {
        self.0.borrow_mut().push((share, name));
    }

    /// Jira gives only ids of what someone else just added.
    pub fn name(this: &Rc<Known>, share: &Share) -> SharedString {
        let known = this.0.borrow();
        let found = known.iter().rfind(|(it, _)| it == share);
        found.map_or_else(
            || {
                let what = match share {
                    Share::Everyone => "Everyone on this site",
                    Share::Space { .. } => "A space",
                    Share::Role { .. } => "A role in a space",
                    Share::Group { .. } => "A group",
                    Share::Person { .. } => "A person",
                    Share::Public => PUBLIC,
                    Share::Hidden => HIDDEN,
                };
                what.into()
            },
            |(_, name)| name.clone(),
        )
    }
}

const HIDDEN: &str = "A space you can't see";

const PUBLIC: &str = "Anyone on the internet";

/// `example.atlassian.net`.
pub fn host(site: &SiteUrl) -> String {
    let site = site.to_string();
    let host = site.split_once("://").map_or(&*site, |(_, host)| host);
    host.trim_end_matches('/').into()
}

/// One of the shares that Jira gives with a filter or dashboard.
pub fn called(json: &Value, host: &str) -> Called {
    let text = |value: &Value| value.as_str().unwrap_or("Without a name").to_string();
    let share = Share::of(json);
    let name = match &share {
        Share::Everyone => format!("Everyone on {host}"),
        Share::Space { .. } => text(&json["project"]["name"]),
        Share::Role { .. } => {
            let (role, space) = (text(&json["role"]["name"]), text(&json["project"]["name"]));
            format!("{role} in {space}")
        }
        Share::Group { .. } => text(&json["group"]["name"]),
        Share::Person { .. } => text(&json["user"]["displayName"]),
        Share::Public => PUBLIC.into(),
        Share::Hidden => HIDDEN.into(),
    };
    (share, name.into())
}

/// Who can see or change it, as Jira gives it.
pub fn all_called(list: &Value, host: &str) -> Vec<Called> {
    let all = list.as_array().into_iter().flatten();
    all.map(|it| called(it, host)).collect()
}

fn icon(share: &Share) -> IconName {
    match share {
        Share::Everyone | Share::Public => IconName::Globe,
        Share::Space { .. } => IconName::Folder,
        Share::Role { .. } | Share::Group { .. } => IconName::Users,
        Share::Person { .. } => IconName::User,
        Share::Hidden => IconName::Lock,
    }
}

/// What a list of shares starts with.
pub struct Sharing {
    /// Whether it is about who can change it, and not only see it.
    pub is_for_editors: bool,
    pub all: Vec<Called>,
    /// What the list is about, such as "filter".
    pub what: &'static str,
    pub host: String,
    pub spaces: Vec<Named>,
    pub known: Rc<Known>,
    /// Why Jirst can't change it, and where that works.
    pub fixed: Option<(SharedString, String)>,
    /// Why nobody can be added.
    pub no_adding: Option<SharedString>,
    /// It is new, so it starts as this person chose in Jira.
    pub follows_default: bool,
    /// What someone should know about these shares before they save them.
    pub warns: Option<Rc<Warns>>,
}

pub type Warns = dyn Fn(&[Share]) -> Option<String>;

/// What the two lists of shares are about.
pub struct Shared<'a> {
    /// Such as "filter".
    pub what: &'static str,
    /// As Jira has it. `None` for a new one.
    pub json: Option<&'a Value>,
    /// Where sharing works that Jirst can't do.
    pub url: String,
    /// See [`Sharing::warns`]. It is about who can see it.
    pub warns: Option<Rc<Warns>>,
}

/// What someone chose in one of the lists.
pub fn shares_in(values: &Values, name: &str) -> Vec<Share> {
    let value = values.get(name).cloned().unwrap_or_default();
    serde_json::from_value(value).unwrap_or_default()
}

impl Shell {
    /// What this person may do on the whole site. Every space tells the same.
    pub(crate) fn may_on_site(&self) -> Option<May> {
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let mut spaces = self.copied_spaces();
        spaces.find_map(|space| store.may(&space.id).ok()?)
    }

    pub(crate) fn site_host(&self) -> String {
        host(&self.session().credentials.site)
    }

    /// The rows for who can see something and who can change it.
    pub(crate) fn sharing_rows(&self, shared: Shared) -> Vec<Row> {
        let Shared {
            what,
            json,
            url,
            warns,
        } = shared;
        let host = self.site_host();
        // Jira only takes roles for a filter, and only filters follow what someone chose for
        // everything new.
        let is_filter = what == "filter";
        let mut known = vec![(Share::Everyone, format!("Everyone on {host}").into())];
        let store = self.copy.store.borrow();
        let dashboards = store
            .as_ref()
            .and_then(|it| it.references(RefKind::Dashboard).ok())
            .unwrap_or_default();
        drop(store);
        for it in self.filters.iter().chain(&dashboards) {
            for list in ["sharePermissions", "editPermissions"] {
                known.extend(all_called(&it.json[list], &host));
            }
        }
        known.extend(self.spaces().iter().map(|space| {
            let id = space.id.clone();
            (Share::Space { id }, space.name.clone().into())
        }));
        let known = Known::new(known);
        let raw = |list: &str| json.map_or(Vec::new(), |it| all_called(&it[list], &host));
        let (viewers, editors) = (raw("sharePermissions"), raw("editPermissions"));
        let is_role = |(it, _): &Called| matches!(it, Share::Role { .. });
        let is_hidden = |(it, _): &Called| *it == Share::Hidden;
        let is_theirs = json.is_some_and(|it| it["owner"]["accountId"] != *self.me().id);
        let why = match () {
            () if viewers.iter().chain(&editors).any(is_hidden) => {
                Some("Shared with a space you can't see".to_string())
            }
            () if editors.iter().any(is_role) => Some(format!(
                "A role can change this {what}, and only Jira itself can edit that"
            )),
            () if !is_filter && viewers.iter().any(is_role) => Some(format!(
                "A role can see this {what}, and only Jira itself can edit that"
            )),
            () if is_theirs && viewers.iter().any(is_role) => {
                Some("Only the owner can change sharing with a role".into())
            }
            () => None,
        };
        let fixed = why.map(|why| (SharedString::from(why), url));
        let may_share = self.may_on_site().is_none_or(|may| may.share);
        let no_adding = (!may_share)
            .then(|| format!("Jira doesn't let you share {what}s. Ask an administrator.").into());
        // What Jirst can't send stays that way in the form too.
        let form = FilterForm::of(json.unwrap_or(&Value::Null));
        let as_sent = |shares: Vec<Share>, called: Vec<Called>| {
            let names = called.into_iter().map(|(_, name)| name);
            shares.into_iter().zip(names).collect::<Vec<_>>()
        };
        let row = |name: &'static str, label: &'static str, all: Vec<Called>| {
            let is_for_editors = name == "editors";
            let spaces = self.spaces().iter().map(|space| Named {
                id: space.id.as_str().into(),
                name: space.name.as_str().into(),
            });
            let sharing = Sharing {
                is_for_editors,
                what,
                host: host.clone(),
                spaces: spaces.collect(),
                known: known.clone(),
                fixed: fixed.clone(),
                no_adding: no_adding.clone(),
                follows_default: is_filter && json.is_none() && !is_for_editors && may_share,
                warns: warns.clone().filter(|_| !is_for_editors),
                all,
            };
            Row {
                required: false,
                kind: Kind::Shares(Rc::new(sharing)),
                ..Row::line(name, label, "")
            }
        };
        vec![
            row("viewers", "Who can see it", as_sent(form.viewers, viewers)),
            row(
                "editors",
                "Who can change it",
                as_sent(form.editors, editors),
            ),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Add {
    Everyone,
    Space,
    /// First its space.
    RoleIn,
    Group,
    Person,
}

/// Someone is choosing who else.
struct Adding {
    kind: Add,
    /// The space of a role, once that is chosen.
    space: Option<Named>,
    editor: Entity<FieldEditor>,
    _listening: Subscription,
}

pub struct Shares {
    sharing: Rc<Sharing>,
    questions: Option<Arc<dyn Questions>>,
    all: Vec<Called>,
    /// What it had before someone changed it.
    start: Vec<Share>,
    adding: Option<Adding>,
    /// Jira is telling which roles a space has.
    is_asking: bool,
    trouble: Option<SharedString>,
    /// Jira is telling who sees what is new.
    is_asking_default: bool,
    /// Someone chose in Jira that everyone sees what is new.
    is_default: bool,
    /// Jira is answering, or someone has to settle a difference first.
    is_locked: bool,
    focus: FocusHandle,
    _asking: Task<()>,
}

pub struct SharesChanged;

impl EventEmitter<SharesChanged> for Shares {}

impl Focusable for Shares {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.adding {
            Some(adding) => adding.editor.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

fn is_same(a: &[Share], b: &[Share]) -> bool {
    a.len() == b.len() && a.iter().all(|it| b.contains(it))
}

impl Shares {
    pub fn new(
        sharing: Rc<Sharing>,
        questions: Option<Arc<dyn Questions>>,
        cx: &mut App,
    ) -> Entity<Shares> {
        cx.new(|cx| {
            let asking = match sharing.follows_default {
                true => {
                    let asking = ask(questions.clone(), |jira| jira.shares_new_ones(), cx);
                    cx.spawn(async move |this, cx| {
                        // Without an answer it stays private, which can be changed later.
                        let is_shared = asking.await.unwrap_or(false);
                        let _ = this.update(cx, |this: &mut Shares, cx| {
                            this.share_as_usual(is_shared, cx);
                        });
                    })
                }
                false => Task::ready(()),
            };
            let all = sharing.all.clone();
            Shares {
                start: all.iter().map(|(it, _)| it.clone()).collect(),
                all,
                is_asking_default: sharing.follows_default,
                is_locked: false,
                sharing,
                questions,
                adding: None,
                is_asking: false,
                trouble: None,
                is_default: false,
                focus: cx.focus_handle(),
                _asking: asking,
            }
        })
    }

    fn share_as_usual(&mut self, is_shared: bool, cx: &mut Context<Self>) {
        // Someone who chose something meanwhile knows better.
        let is_first = std::mem::take(&mut self.is_asking_default);
        cx.notify();
        if is_shared && is_first {
            self.all = vec![self.everyone()];
            self.start = vec![Share::Everyone];
            self.is_default = true;
        }
    }

    fn everyone(&self) -> Called {
        let name = format!("Everyone on {}", self.sharing.host);
        (Share::Everyone, name.into())
    }

    fn shares(&self) -> Vec<Share> {
        self.all.iter().map(|(it, _)| it.clone()).collect()
    }

    pub fn is_changed(&self) -> bool {
        !is_same(&self.shares(), &self.start)
    }

    /// As in the form in `SiteChange`.
    pub fn value(&self) -> Value {
        json!(self.shares())
    }

    /// Puts what someone else chose in it.
    pub fn set(&mut self, value: &Value, cx: &mut Context<Self>) {
        if let Ok(all) = serde_json::from_value::<Vec<Share>>(value.clone()) {
            let named = all.into_iter().map(|it| {
                let name = Known::name(&self.sharing.known, &it);
                (it, name)
            });
            self.all = named.collect();
            self.start = self.shares();
            cx.notify();
        }
    }

    /// Nothing changes while this is on, also not with the keyboard.
    pub fn lock(&mut self, is_locked: bool) {
        self.is_locked = is_locked;
        if is_locked {
            self.adding = None;
            self.is_asking_default = false;
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.is_default = false;
        self.is_asking_default = false;
        self.trouble = None;
        cx.emit(SharesChanged);
        cx.notify();
    }

    fn add(&mut self, share: Share, name: SharedString, cx: &mut Context<Self>) {
        self.sharing.known.add(share.clone(), name.clone());
        if share == Share::Everyone {
            // That includes the others.
            self.all.clear();
        }
        if !self.all.iter().any(|(it, _)| *it == share) {
            self.all.push((share, name));
        }
        self.changed(cx);
    }

    fn remove(&mut self, share: &Share, window: &mut Window, cx: &mut Context<Self>) {
        self.all.retain(|(it, _)| it != share);
        // Its button went.
        self.focus.focus(window, cx);
        self.changed(cx);
    }

    fn start_adding(&mut self, kind: Add, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_locked {
            return;
        }
        self.trouble = None;
        self.is_asking_default = false;
        let (label, field) = match kind {
            Add::Everyone => {
                let (share, name) = self.everyone();
                self.add(share, name, cx);
                return self.focus.focus(window, cx);
            }
            Add::Space | Add::RoleIn => ("Space", FieldKind::Choice(self.sharing.spaces.clone())),
            Add::Group => ("Group", FieldKind::Group),
            Add::Person => ("Person", FieldKind::Person),
        };
        self.choose(kind, None, label, field, window, cx);
    }

    /// Opens a list to choose from.
    fn choose(
        &mut self,
        kind: Add,
        space: Option<Named>,
        label: &str,
        field: FieldKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = FormField {
            id: "share".into(),
            name: label.into(),
            required: true,
            kind: field,
            default: None,
            operations: Vec::new(),
        };
        let help = Help {
            questions: self.questions.clone(),
            ..Help::default()
        };
        // Everyone on the site can be chosen, so it isn't in a space.
        let place = FieldPlace {
            space: String::new(),
            space_key: String::new(),
            item: None,
            is_subtask: false,
            in_panel: true,
            estimate_of: None,
            help: Rc::new(help),
        };
        let editor = cx.new(|cx| FieldEditor::new(&field, &Value::Null, place, window, cx));
        let listening = cx.subscribe_in(&editor, window, |this, editor, event, window, cx| {
            let value = match event {
                FieldEvent::Changed => return,
                FieldEvent::Save(_) => editor.read(cx).value(cx).unwrap_or_default(),
                FieldEvent::Cancel => Value::Null,
            };
            this.chose(&value, window, cx);
        });
        self.adding = Some(Adding {
            kind,
            space,
            editor,
            _listening: listening,
        });
        cx.notify();
    }

    fn chose(&mut self, value: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Adding { kind, space, .. }) = self.adding.take() else {
            return;
        };
        cx.notify();
        self.focus.focus(window, cx);
        if value.is_null() {
            return;
        }
        let named = |id: &str| {
            let text = |name: &str| value[name].as_str().unwrap_or_default().to_string();
            (text(id), text("name"))
        };
        let (share, name) = match (kind, space) {
            (Add::Person, _) => {
                let Some(person) = Person::of(value) else {
                    return;
                };
                (Share::Person { id: person.id }, person.name)
            }
            (Add::Group, _) => {
                let (id, name) = named("groupId");
                (Share::Group { id }, name)
            }
            (Add::RoleIn, None) => {
                let (id, name) = named("id");
                let space = Named {
                    id: id.into(),
                    name: name.into(),
                };
                return self.ask_roles(space, window, cx);
            }
            (Add::RoleIn, Some(space)) => {
                let (role, name) = named("id");
                let name = format!("{name} in {}", space.name);
                let space = space.id.to_string();
                (Share::Role { space, role }, name)
            }
            _ => {
                let (id, name) = named("id");
                (Share::Space { id }, name)
            }
        };
        self.add(share, name.into(), cx);
    }

    fn ask_roles(&mut self, space: Named, window: &mut Window, cx: &mut Context<Self>) {
        let id = space.id.to_string();
        let asking = ask(self.questions.clone(), move |jira| jira.roles(&id), cx);
        self.is_asking = true;
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_asking = false;
                cx.notify();
                if this.is_locked {
                    return;
                }
                match answer {
                    Ok(roles) if roles.is_empty() => {
                        this.trouble = Some(format!("{} has no roles", space.name).into());
                    }
                    Ok(roles) => {
                        let kind = FieldKind::Choice(roles);
                        this.choose(Add::RoleIn, Some(space), "Role", kind, window, cx);
                    }
                    Err(error) => this.trouble = Some(why(&error).into()),
                }
            });
        });
    }

    /// Who gets to see or change it when this is saved.
    fn consequence(&self) -> Option<String> {
        // Nobody could see a new one before, also when Jira shares it by itself.
        let is_new = |it: &Share| {
            *it != Share::Public && (self.sharing.follows_default || !self.start.contains(it))
        };
        let new = self.all.iter().filter(|(it, _)| is_new(it));
        let who = |(share, name): &Called| match share {
            Share::Space { .. } => format!("Everyone in {name}"),
            Share::Role { .. } => format!("Everyone with the role {name}"),
            Share::Group { .. } => format!("Everyone in the group {name}"),
            _ => name.to_string(),
        };
        let new: Vec<_> = new.map(who).collect();
        let (last, others) = new.split_last()?;
        let who = match others.is_empty() {
            true => last.clone(),
            false => {
                // Only the first one starts a sentence.
                let small = |it: &String| it.replacen("Everyone", "everyone", 1);
                let others: Vec<_> = others.iter().skip(1).map(small).collect();
                let first = std::iter::once(new[0].clone()).chain(others);
                let first: Vec<_> = first.collect();
                format!("{} and {}", first.join(", "), small(last))
            }
        };
        let can = match self.sharing.is_for_editors {
            true => "will be able to see and change",
            false => "will see",
        };
        Some(format!("{who} {can} this {}", self.sharing.what))
    }

    fn about(&self) -> Option<SharedString> {
        if self.is_asking_default {
            return Some("Asking Jira who sees what you make…".into());
        }
        if self.is_default {
            return Some("As you chose in Jira for everything new".into());
        }
        if !self.all.is_empty() {
            return None;
        }
        Some(match self.sharing.is_for_editors {
            true => "Only the owner".into(),
            false => "Private. Only the owner and people who can change it can see it".into(),
        })
    }

    fn add_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_for_editors = self.sharing.is_for_editors;
        let is_filter = self.sharing.what == "filter";
        let label = match is_for_editors {
            true => "Add who can change it",
            false => "Add who can see it",
        };
        let id = match is_for_editors {
            true => "add-editor",
            false => "add-viewer",
        };
        let this = cx.weak_entity();
        let everyone = self.everyone().1;
        let has_everyone = self.all.iter().any(|(it, _)| *it == Share::Everyone);
        let why = has_everyone.then(|| SharedString::from("Everyone is there already"));
        Button::new(id)
            .small()
            .icon(IconName::Plus)
            .label("Add")
            .accessibility_label(label)
            .track_focus(&self.focus)
            .disabled(why.is_some() || self.is_asking || self.is_locked)
            .loading(self.is_asking)
            .when_some(why, |button, why| button.tooltip(why))
            .dropdown_menu(move |menu, _, _| {
                // Jira can't give a role the right to change it. A dashboard can't have one at all,
                // and drops everyone as its editors without a word.
                let choices = [
                    (everyone.clone(), Add::Everyone),
                    ("A space…".into(), Add::Space),
                    ("A role in a space…".into(), Add::RoleIn),
                    ("A group…".into(), Add::Group),
                    ("A person…".into(), Add::Person),
                ];
                let choices = choices.into_iter();
                let choices = choices.filter(|(_, it)| match it {
                    Add::RoleIn => is_filter && !is_for_editors,
                    Add::Everyone => is_filter || !is_for_editors,
                    _ => true,
                });
                choices.fold(menu, |menu, (label, kind)| {
                    let this = this.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let this = this.clone();
                        // The menu gives the keyboard back when it closes.
                        window.defer(cx, move |window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.start_adding(kind, window, cx);
                            });
                        });
                    }))
                })
            })
    }

    fn row(&self, (share, called): &Called, cx: &mut Context<Self>) -> AnyElement {
        let gone = share.clone();
        let whose = match self.sharing.is_for_editors {
            true => "editor",
            false => "viewer",
        };
        let remove = self.sharing.fixed.is_none().then(|| {
            Button::new(SharedString::from(format!("remove-{whose}-{called}")))
                .ghost()
                .small()
                .icon(IconName::X)
                .accessibility_label(format!("Remove {called}"))
                .tooltip("Remove")
                .disabled(self.is_locked)
                .on_click(cx.listener(move |this, _, window, cx| this.remove(&gone, window, cx)))
        });
        let muted = cx.roles().text_muted;
        h_flex()
            .id(SharedString::from(format!("{whose}-{called}")))
            .role(Role::ListItem)
            .aria_label(called.clone())
            .test_support()
            .min_h_8()
            .gap_2()
            .child(Icon::new(icon(share)).small().text_color(muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name("share", called.clone())),
            )
            .children(remove)
            .into_any_element()
    }
}

impl Render for Shares {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let rows: Vec<_> = self.all.iter().map(|it| self.row(it, cx)).collect();
        let note = |id: &'static str, text: SharedString| {
            div()
                .id(id)
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .child(text)
        };
        let about = self
            .about()
            .map(|it| note("about-shares", it).text_color(muted));
        let consequence = self.consequence().map(|text| {
            h_flex()
                .items_start()
                .gap_1p5()
                .child(Icon::new(IconName::Info).size_3().mt_1().flex_shrink_0())
                .child(note("consequence", text.into()).flex_1().min_w_0())
        });
        let warning = |id: &'static str, text: SharedString| {
            let icon = Icon::new(IconName::TriangleAlert).size_3().mt_1();
            h_flex()
                .items_start()
                .gap_1p5()
                .child(icon.flex_shrink_0().text_color(cx.roles().warning))
                .child(note(id, text).flex_1().min_w_0())
        };
        let shares = self.shares();
        let public = shares.contains(&Share::Public) && !self.sharing.is_for_editors;
        let public = public.then(|| {
            let text = "Anyone on the internet can see this. Once you take that away, only Jira \
                can turn it on again.";
            warning("is-public", text.into())
        });
        let warns = self.sharing.warns.as_ref().and_then(|it| it(&shares));
        let warns = warns.map(|text| warning("share-warning", text.into()));
        let bottom = match (&self.sharing.fixed, &self.adding) {
            // The list above it says so already.
            (Some(_), _) if self.sharing.is_for_editors => div(),
            (Some((why, url)), _) => {
                let url = url.clone();
                let browse = Button::new("share-in-browser")
                    .link()
                    .small()
                    .icon(IconName::ExternalLink)
                    .label("Change sharing in browser")
                    .on_click(move |_, _, cx| cx.open_url(&url));
                let why = note("why-fixed", why.clone()).text_color(muted);
                v_flex().items_start().child(why).child(browse)
            }
            (None, Some(adding)) => div().child(adding.editor.clone()),
            (None, None) => match self.sharing.no_adding.clone() {
                Some(_) if self.sharing.is_for_editors => div(),
                Some(why) => div().child(note("why-not-shared", why).text_color(muted)),
                None => h_flex().child(self.add_button(cx)),
            },
        };
        let trouble = self.trouble.clone();
        v_flex()
            .text_sm()
            .gap_1()
            .child(v_flex().id("shares").role(Role::List).children(rows))
            .children(about)
            .child(bottom)
            .children(consequence)
            .children(public)
            .children(warns)
            .children(trouble.map(|text| problem(text, cx)))
    }
}
