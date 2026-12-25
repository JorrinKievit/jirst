//! Components: the named parts of a space, with who leads them and how much work they have.

#[cfg(test)]
mod tests;

use std::{cell::Cell, cmp::Ordering, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    Pixels, Render, Role, ScrollStrategy, SharedString, Size, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    ask::FieldKind,
    edits::Person,
    facts::Named,
    jql::quote,
    model::RefKind,
    site_changes::{ComponentForm, DefaultAssignee, SiteChange},
};
use serde_json::{Value, json};

use crate::{
    all_work::Search,
    releases::{
        OFFLINE,
        dialog::{Form, Kind, Row, Values, chosen, text},
        done, first, work_items,
    },
    screens::{Screen, Tab},
    shell::{Shell, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{name, person},
    waiting_dialog::said,
};

const ROW: Pixels = px(40.);
const FIELD: &str = "components";

pub const COMPONENTS: Tab = Tab {
    name: "Components",
    shown: |_, on| on.on("jsw.classic.components"),
    screen: |board, space| Screen::Components {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
    },
};

/// A component as the screen shows it.
#[derive(Clone)]
struct Component {
    id: String,
    /// The id of its space.
    space: String,
    form: ComponentForm,
    /// It belongs to Compass, and Jira's API can't change it.
    is_compass: bool,
    /// How many work items here have it.
    items: usize,
}

impl Component {
    fn lead(&self) -> SharedString {
        let lead = self.form.lead.as_ref();
        lead.map_or("No lead".into(), |it| it.name.clone().into())
    }

    fn assignee(&self) -> SharedString {
        match (self.form.assignee, &self.form.lead) {
            // Then Jira does as the space says.
            (DefaultAssignee::Lead, None) => "Component lead (none)".into(),
            (assignee, _) => said(&json!(assignee)),
        }
    }

    /// What has no description or lead comes last, whichever way it is sorted.
    fn compare(&self, other: &Component, (by, is_reversed): (By, bool)) -> Ordering {
        let title = |it: &Component| it.form.name.to_lowercase();
        let about = |it: &Component| it.form.description.to_lowercase();
        let lead = |it: &Component| it.form.lead.as_ref().map(|it| it.name.to_lowercase());
        let is_empty = |it: &Component| match by {
            By::Description => it.form.description.is_empty(),
            By::Lead => it.form.lead.is_none(),
            _ => false,
        };
        let order = match by {
            By::Name => title(self).cmp(&title(other)),
            By::Description => about(self).cmp(&about(other)),
            By::Lead => lead(self).cmp(&lead(other)),
            By::Assignee => self.assignee().cmp(&other.assignee()),
            By::Items => other.items.cmp(&self.items),
        };
        let order = if is_reversed { order.reverse() } else { order };
        is_empty(self)
            .cmp(&is_empty(other))
            .then(order)
            .then_with(|| title(self).cmp(&title(other)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Name,
    Description,
    Lead,
    Assignee,
    Items,
}

impl By {
    const ALL: [By; 5] = [By::Name, By::Description, By::Lead, By::Assignee, By::Items];

    fn label(self) -> &'static str {
        match self {
            By::Name => "Name",
            By::Description => "Description",
            By::Lead => "Lead",
            By::Assignee => "Default assignee",
            By::Items => "Work items",
        }
    }

    /// From which width of the page there is room for it.
    fn fits(self, width: Pixels) -> bool {
        width
            >= match self {
                By::Name | By::Items => px(0.),
                By::Lead => px(480.),
                By::Assignee => px(660.),
                By::Description => px(860.),
            }
    }

    fn cell(self, cell: Div) -> Div {
        match self {
            By::Name | By::Description => cell.flex_1().min_w(px(120.)),
            By::Lead => cell.w(px(170.)).flex_shrink_0(),
            By::Assignee => cell.w(px(160.)).flex_shrink_0(),
            By::Items => cell.w(px(88.)).flex_shrink_0().justify_end(),
        }
    }

    /// How it's sorted now, for a screen reader, and whether the arrow points down.
    fn way(self, is_reversed: bool) -> (&'static str, bool) {
        match (self, is_reversed) {
            (By::Items, false) => ("most first", true),
            (By::Items, true) => ("fewest first", false),
            (_, false) => ("A to Z", false),
            (_, true) => ("Z to A", true),
        }
    }
}

/// The fields of a component, for a new one or to change one.
fn rows(form: &ComponentForm) -> Vec<Row> {
    let choice = |it: DefaultAssignee| {
        let id = json!(it);
        Named {
            id: id.as_str().unwrap_or_default().into(),
            name: said(&id).as_ref().into(),
        }
    };
    let all = [
        DefaultAssignee::Space,
        DefaultAssignee::Owner,
        DefaultAssignee::Lead,
        DefaultAssignee::Nobody,
    ];
    let now = choice(form.assignee);
    vec![
        Row::line("name", "Name", &form.name),
        Row {
            required: false,
            kind: Kind::Text,
            ..Row::line("description", "Description", &form.description)
        },
        Row {
            own: "lead",
            required: false,
            kind: Kind::Field(FieldKind::Person),
            value: form.lead.as_ref().map(Person::json).unwrap_or_default(),
            ..Row::line("leadAccountId", "Lead", "")
        },
        Row {
            own: "assignee",
            value: json!({"id": &*now.id, "name": &*now.name}),
            ..Row::choice("assigneeType", "Default assignee", all.map(choice).to_vec())
        },
    ]
}

fn form(values: &Values) -> ComponentForm {
    let assignee = chosen(values, "assigneeType");
    ComponentForm {
        name: text(values, "name"),
        description: text(values, "description"),
        lead: values.get("leadAccountId").and_then(Person::of),
        assignee: serde_json::from_value(json!(assignee)).unwrap_or(DefaultAssignee::Space),
    }
}

/// Jira takes a component lead that isn't there, and then does as the space says without a word.
/// One that is like that already can stay so, or nobody could change its name.
fn problem(change: &SiteChange) -> Option<(&'static [&'static str], SharedString)> {
    let is_wrong = |it: &ComponentForm| it.assignee == DefaultAssignee::Lead && it.lead.is_none();
    let is_wrong = match change {
        SiteChange::CreateComponent { component, .. } => is_wrong(component),
        SiteChange::EditComponent { from, to, .. } => is_wrong(to) && !is_wrong(from),
        _ => false,
    };
    is_wrong.then(|| {
        let text = "Choose a lead, or another default assignee than the component lead";
        (&["leadAccountId", "assigneeType"][..], text.into())
    })
}

impl Shell {
    /// The components of a space, in Jira's order.
    fn components(&self, space: &str, cx: &App) -> Vec<Component> {
        let store = self.copy.store.borrow();
        let all = store
            .as_ref()
            .and_then(|it| it.references_in_order(RefKind::Component).ok());
        let index = self.board_area.read(cx).index();
        let here = |json: &Value| json.to_string().trim_matches('"') == space;
        let all = all.unwrap_or_default().into_iter();
        let all = all.filter(|it| here(&it.json["projectId"]));
        let all = all.map(|it| Component {
            space: space.into(),
            form: ComponentForm::of(&it.json),
            is_compass: it.json["ari"].is_string(),
            items: index.map_or(0, |index| index.count_in(FIELD, &it.id)),
            id: it.id,
        });
        all.collect()
    }

    fn create_component(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        let empty = ComponentForm {
            name: String::new(),
            description: String::new(),
            lead: None,
            assignee: DefaultAssignee::Space,
        };
        let questions = Form {
            title: "Create component".into(),
            button: "Create",
            is_danger: false,
            about: None,
            rows: rows(&empty),
        };
        let space_id = space.to_string();
        let make = move |values: &Values| SiteChange::CreateComponent {
            space: space_id.clone(),
            component: form(values),
        };
        let said = |shell: &mut Shell, _, values: &Values, _: &mut Window, cx: &mut Context<_>| {
            shell.notify(done(format!("Created {}", text(values, "name"))), cx);
        };
        let dialog = self.ask(space, questions, make, said, window, cx);
        dialog.update(cx, |dialog, _| dialog.check_with(problem));
    }

    fn edit_component(&mut self, it: &Component, window: &mut Window, cx: &mut Context<Self>) {
        let questions = Form {
            title: format!("Edit {}", it.form.name),
            button: "Save",
            is_danger: false,
            about: None,
            rows: rows(&it.form),
        };
        let (id, from) = (it.id.clone(), it.form.clone());
        let make = move |values: &Values| {
            let mut to = form(values);
            // The rest of a person can be different in the list of people.
            if to.lead.as_ref().map(|it| &it.id) == from.lead.as_ref().map(|it| &it.id) {
                to.lead = from.lead.clone();
            }
            SiteChange::EditComponent {
                id: id.clone(),
                from: from.clone(),
                to,
            }
        };
        let done = |_: &mut Shell, _, _: &Values, _: &mut Window, _: &mut Context<_>| {};
        let dialog = self.ask(&it.space, questions, make, done, window, cx);
        dialog.update(cx, |dialog, _| dialog.check_with(problem));
    }

    fn delete_component(&mut self, it: &Component, window: &mut Window, cx: &mut Context<Self>) {
        let title = it.form.name.clone();
        let mut others = self.components(&it.space, cx);
        others.retain(|other| other.id != it.id);
        let has_others = !others.is_empty();
        let replace = others.into_iter().map(|other| Named {
            id: other.id.into(),
            name: format!("Replace with {}", other.form.name).into(),
        });
        let choices = std::iter::once(first(&format!("Remove {title}")));
        // Also without any here: sync can still be on its way with some.
        let row = (it.items > 0 || has_others).then(|| {
            let label = match it.items {
                0 => "Work items that Jirst doesn't know yet".into(),
                count => format!("Component of {}", work_items(count)),
            };
            Row::choice("move_to", label, choices.chain(replace).collect())
        });
        let questions = Form {
            title: format!("Delete {title}"),
            button: "Delete",
            is_danger: true,
            about: Some(match it.items {
                0 => "Jirst knows no work items with this component. This can't be undone.".into(),
                _ => "This can't be undone.".into(),
            }),
            rows: row.into_iter().collect(),
        };
        let id = it.id.clone();
        let make = move |values: &Values| SiteChange::DeleteComponent {
            id: id.clone(),
            move_to: chosen(values, "move_to"),
        };
        self.ask(
            &it.space,
            questions,
            make,
            move |shell, _, _, _, cx| shell.notify(done(format!("Deleted {title}")), cx),
            window,
            cx,
        );
    }

    /// Shows the work items of a component in "All work".
    fn open_component(&mut self, it: &Component, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.space(&it.space);
        let key = space.and_then(|it| it.json["key"].as_str());
        let title = &it.form.name;
        // Without quotes, Jira takes a number for an id.
        let title = match title.bytes().all(|byte| byte.is_ascii_digit()) {
            true => format!("\"{title}\""),
            false => quote(title),
        };
        let search = Search {
            jql: format!(
                "project = {} AND component = {title}",
                quote(key.unwrap_or_default())
            ),
            base: None,
        };
        self.go(Screen::AllWork, window, cx);
        let Some(all_work) = self.screens.all_work() else {
            return;
        };
        // It asks the shell things while it opens.
        window.defer(cx, move |window, cx| {
            all_work.update(cx, |it, cx| it.search(search, window, cx));
        });
    }

    fn components_url(&self, space: &str) -> String {
        let space = self.space(space);
        let key = space.and_then(|it| it.json["key"].as_str());
        let site = &self.session().credentials.site;
        let key = key.unwrap_or_default();
        format!("{site}/jira/software/c/projects/{key}/components")
    }
}

type Act = fn(&mut Shell, &Component, &mut Window, &mut Context<Shell>);

fn component_menu(
    menu: PopupMenu,
    shell: &WeakEntity<Shell>,
    component: &Component,
    cx: &App,
) -> PopupMenu {
    let Some(this) = shell.upgrade() else {
        return menu;
    };
    let is_offline = this.read(cx).is_offline();
    if component.is_compass {
        let url = this.read(cx).components_url(&component.space);
        let open = PopupMenuItem::new("Open in browser").icon(IconName::ExternalLink);
        return menu
            .label("Managed in Compass")
            .item(open.on_click(move |_, _, cx| cx.open_url(&url)));
    }
    let item = |label: &'static str, act: Act| {
        let (shell, component) = (shell.clone(), component.clone());
        let item = PopupMenuItem::new(label).disabled(is_offline);
        item.on_click(move |_, window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, &component, window, cx));
        })
    };
    menu.when(is_offline, |menu| menu.label(OFFLINE))
        .item(item("Edit…", Shell::edit_component))
        .separator()
        .item(item("Delete…", Shell::delete_component))
}

/// The list of components.
pub struct Components {
    shell: WeakEntity<Shell>,
    space: String,
    search: Entity<InputState>,
    all: Vec<Component>,
    /// In the order on screen, without those that the search leaves out.
    shown: Vec<Component>,
    sort: (By, bool),
    /// The row that the keyboard is on. Tab goes only through the buttons of that one.
    cursor: usize,
    /// The name in that row.
    row_focus: FocusHandle,
    width: Rc<Cell<Pixels>>,
    scroll: VirtualListScrollHandle,
    _listening: [Subscription; 2],
}

impl Components {
    pub fn new(
        shell: &Shell,
        space: String,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Components> {
        let (this, area) = (cx.weak_entity(), shell.board_area.clone());
        let all = shell.components(&space, cx);
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search components"));
            let typing = cx.subscribe(&search, |this: &mut Components, _, event, cx| {
                if let InputEvent::Change = event {
                    this.cursor = 0;
                    this.arrange(cx);
                    this.scroll.set_offset(point(px(0.), px(0.)));
                }
            });
            // It has the work items, and hears of every change.
            let changing = cx.observe(&area, |this: &mut Components, _, cx| {
                if let Some(shell) = this.shell.upgrade() {
                    this.all = shell.read(cx).components(&this.space, cx);
                    this.arrange(cx);
                }
            });
            let mut this = Components {
                shell: this,
                space,
                search,
                all,
                shown: Vec::new(),
                sort: (By::Name, false),
                cursor: 0,
                row_focus: cx.focus_handle(),
                // Close enough for the first frame, beside the sidebar.
                width: Rc::new(Cell::new(window.viewport_size().width - px(260.))),
                scroll: VirtualListScrollHandle::new(),
                _listening: [typing, changing],
            };
            this.arrange(cx);
            this
        })
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&words);
        let fits = |it: &&Component| has(&it.form.name) || has(&it.form.description);
        self.shown = self.all.iter().filter(fits).cloned().collect();
        let sort = self.sort;
        self.shown.sort_by(|a, b| a.compare(b, sort));
        self.cursor = self.cursor.min(self.shown.len().saturating_sub(1));
        cx.notify();
    }

    fn sort_by(&mut self, by: By, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            (now, is_reversed) if now == by => (by, !is_reversed),
            _ => (by, false),
        };
        self.arrange(cx);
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

    fn create(&self, is_small: bool, is_offline: bool, cx: &mut Context<Self>) -> Button {
        Button::new("create-component")
            .icon(IconName::Plus)
            .map(|it| match is_small {
                true => it
                    .accessibility_label("Create component")
                    .tooltip("Create component"),
                false => it.label("Create component"),
            })
            .disabled(is_offline)
            .when(is_offline, |it| it.tooltip(OFFLINE))
            .on_click(cx.listener(|this, _, window, cx| {
                let space = this.space.clone();
                let _ = this
                    .shell
                    .update(cx, |shell, cx| shell.create_component(&space, window, cx));
            }))
    }

    fn bar(&self, may: bool, is_offline: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let search = Input::new(&self.search)
            .id("search-components")
            .aria_label("Search components")
            .w(px(240.))
            .cleanable(true)
            .prefix(
                Icon::new(IconName::Search)
                    .small()
                    .text_color(cx.roles().text_muted),
            );
        let all = match self.all.len() {
            1 => "1 component".to_string(),
            count => format!("{} components", thousands(count as u64)),
        };
        let count = match self.shown.len() {
            shown if shown == self.all.len() => all,
            shown => format!("{} of {all}", thousands(shown as u64)),
        };
        let is_narrow = self.width.get() < px(590.);
        h_flex()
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
            .child(div().flex_1())
            .when(may, |bar| bar.child(self.create(is_narrow, is_offline, cx)))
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
            let way = match is_on {
                true => format!(", sorted, {way}"),
                false => String::new(),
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
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(by, cx)))
                .child(h_flex().gap_1().child(label).children(arrow));
            // The names line up with the text below them.
            let button = match by {
                By::Items => div().mr_neg_1().child(button),
                _ => div().ml_neg_1().child(button),
            };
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

    fn row(&self, at: usize, it: &Component, may: bool, cx: &mut Context<Self>) -> AnyElement {
        let has_cursor = at == self.cursor;
        let roles = cx.roles();
        let title = SharedString::from(it.form.name.clone());
        let to_open = it.clone();
        let open = Button::new(SharedString::from(format!("open-component-{}", it.id)))
            .link()
            .tab_stop(has_cursor)
            .when(has_cursor, |open| open.track_focus(&self.row_focus))
            .accessibility_label(format!("Show the work items of {title}"))
            .min_w_0()
            .max_w_full()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(name("name", title.clone())),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let (shell, component) = (this.shell.clone(), to_open.clone());
                // It draws this page, which is busy now.
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.open_component(&component, window, cx);
                    });
                });
            }));
        // Everyone can go to Compass.
        let menu = (may || it.is_compass).then(|| {
            let (shell, component) = (self.shell.clone(), it.clone());
            Button::new(SharedString::from(format!("more-component-{}", it.id)))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .tab_stop(has_cursor)
                .tooltip("More actions")
                .accessibility_label(format!("More actions for {title}"))
                .dropdown_menu(move |menu, _, cx| component_menu(menu, &shell, &component, cx))
        });
        let muted = |text: SharedString, id: &'static str| {
            div()
                .min_w_0()
                .text_color(roles.text_muted)
                .child(name(id, text))
        };
        let about = SharedString::from(it.form.description.replace('\n', " "));
        let width = self.width.get();
        let mut open = Some(open);
        let cells = By::ALL.into_iter().filter(|by| by.fits(width)).map(|by| {
            let cell = by.cell(h_flex());
            match by {
                By::Name => cell.children(open.take()),
                By::Description => cell.child(muted(about.clone(), "description")),
                By::Lead => {
                    let lead = it.form.lead.as_ref();
                    let lead = lead.map(|who| person(Some(it.lead()), cx).of(Some(who.id.clone())));
                    cell.gap_2().children(lead).child(muted(it.lead(), "lead"))
                }
                By::Assignee => cell.child(muted(it.assignee(), "assignee")),
                By::Items => cell.child(thousands(it.items as u64)),
            }
        });
        let cells: Vec<_> = cells.collect();
        let lead = match it.form.lead {
            Some(_) => format!("lead {}", it.lead()),
            None => "no lead".into(),
        };
        let label = [
            title.to_string(),
            about.to_string(),
            lead,
            format!("default assignee: {}", it.assignee()),
            work_items(it.items),
        ];
        let label: Vec<_> = label.into_iter().filter(|it| !it.is_empty()).collect();
        h_flex()
            .id(SharedString::from(format!("component-row-{}", it.id)))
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
            .child(div().w_6().flex_shrink_0().children(menu))
            .into_any_element()
    }

    fn nothing(&self, may: bool, is_offline: bool, cx: &mut Context<Self>) -> AnyElement {
        let has_some = !self.all.is_empty();
        let is_copying = self.shell.upgrade().is_some_and(|shell| {
            let area = shell.read(cx).board_area.clone();
            area.read(cx).is_copying()
        });
        let (title, text) = match has_some {
            true => (
                "No components match",
                "Look for another name, or for a word in a description.",
            ),
            false if is_copying => (
                "No components yet",
                "They come in while Jirst copies the site.",
            ),
            false => (
                "No components yet",
                "A component is a named part of this space that work items can belong to.",
            ),
        };
        let button =
            match has_some {
                true => Some(Button::new("clear-search").label("Clear search").on_click(
                    cx.listener(|this, _, window, cx| {
                        let search = this.search.clone();
                        search.update(cx, |search, cx| search.set_value("", window, cx));
                        this.arrange(cx);
                    }),
                )),
                false => may.then(|| self.create(false, is_offline, cx)),
            };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let empty = Empty::new().header(header);
        let empty = match button {
            Some(button) => {
                empty.content(EmptyContent::new().child(h_flex().justify_center().child(button)))
            }
            None => empty,
        };
        empty.into_any_element()
    }
}

impl Render for Components {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let may = shell.read(cx).may_in(&self.space).components;
        let is_offline = shell.read(cx).is_offline();
        let body = match self.shown.is_empty() {
            true => self.nothing(may, is_offline, cx),
            false => {
                let sizes: Vec<Size<Pixels>> = vec![size(px(0.), ROW); self.shown.len()];
                let rows = v_virtual_list(
                    cx.entity(),
                    "component-rows",
                    Rc::new(sizes),
                    move |this, range: Range<usize>, _, cx| {
                        let rows = this.shown.get(range.clone()).unwrap_or_default().to_vec();
                        let rows = range.zip(&rows);
                        rows.map(|(at, it)| this.row(at, it, may, cx))
                            .collect::<Vec<_>>()
                    },
                );
                let list = div()
                    .id("components-table")
                    .role(Role::Table)
                    .aria_label("Components")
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
            .id("components-page")
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .when(!self.all.is_empty(), |page| {
                page.child(self.bar(may, is_offline, cx))
            })
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
