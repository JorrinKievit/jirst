//! The list of Confluence pages to link to a work item.

use std::{rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, SharedString, Task, Window,
    component::{
        ActiveTheme, IndexPath, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        list::{List, ListDelegate, ListItem, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{Page, Questions},
    edits::Change,
};

use super::{What, ask, assignee::REST, note, why};
use crate::{
    shell::Shell,
    theme::ActiveRoles,
    ui::{enter_bar, name},
};

type Choose = Rc<dyn Fn(Page, &mut Window, &mut App)>;

/// The pages that Confluence found.
pub struct Pages {
    questions: Option<Arc<dyn Questions>>,
    query: String,
    found: Vec<Page>,
    note: Option<SharedString>,
    selected: Option<IndexPath>,
    choose: Choose,
    /// A new question takes the place of the last one, so an old answer never comes in.
    asking: Task<()>,
    is_asking: bool,
}

impl Pages {
    fn ask(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.is_asking = true;
        let (questions, query) = (self.questions.clone(), self.query.clone());
        self.asking = cx.spawn_in(window, async move |list, cx| {
            cx.background_executor().timer(REST).await;
            let Ok(asking) = cx.update(|_, cx| ask(questions, move |it| it.find_pages(&query), cx))
            else {
                return;
            };
            let answer = asking.await;
            let _ = list.update_in(cx, |list, window, cx| {
                let pages = list.delegate_mut();
                pages.is_asking = false;
                pages.note = match &answer {
                    Ok(_) => None,
                    Err(ApiError::Offline) => Some("No connection to Confluence".into()),
                    Err(error) => Some(why(error).into()),
                };
                pages.found = answer.unwrap_or_default();
                let first = (!pages.found.is_empty()).then(IndexPath::default);
                list.set_selected_index(first, window, cx);
                cx.notify();
            });
        });
    }
}

impl ListDelegate for Pages {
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
        self.ask(window, cx);
        Task::ready(())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let page = self.found.get(at.row)?;
        let space = div().min_w_0().child(name("space", page.space.clone()));
        let line = v_flex()
            .w_full()
            .relative()
            .min_w_0()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .text_sm()
            .child(div().min_w_0().child(name("title", page.title.clone())))
            .child(space.text_xs().text_color(cx.roles().text_muted));
        let item = ListItem::new(at).py_1().px_2().rounded(cx.theme().radius);
        Some(item.child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, _: &App) -> Option<SharedString> {
        let page = self.found.get(at.row)?;
        Some(format!("{}, in {}", page.title, page.space).into())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let text = match (self.is_asking, &self.note) {
            (true, _) => "Asking Confluence…",
            (false, Some(why)) => &why.clone(),
            (false, None) => "No pages found",
        };
        let text = SharedString::from(text.to_string());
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
        // What is in the list can be of the words before these.
        if self.is_asking {
            return;
        }
        let page = self.selected.and_then(|at| self.found.get(at.row));
        let Some(page) = page.cloned() else { return };
        let choose = self.choose.clone();
        // The list closes, and this with it.
        window.defer(cx, move |window, cx| choose(page, window, cx));
    }
}

/// Where Confluence makes a new page.
const NEW_PAGE: &str = "/wiki/create-content/page";

pub(super) fn menu(list: &Entity<ListState<Pages>>, cx: &mut Context<Shell>) -> AnyElement {
    // The list closes, because it opens again with the new page on top.
    let create = Button::new("create-page")
        .link()
        .small()
        .label("Create page in browser")
        .on_click(cx.listener(|shell, _, window, cx| {
            let site = &shell.session().credentials.site;
            cx.open_url(&format!("{site}{NEW_PAGE}"));
            shell.close_floating(window, cx);
        }));
    let pages = list.read(cx).delegate();
    // The ones above are of the words before these.
    let is_old = pages.is_asking && !pages.found.is_empty();
    v_flex()
        .child(
            List::new(list)
                .search_placeholder("Search Confluence pages")
                .max_h(px(320.))
                .p_1(),
        )
        .child(
            // The line about asking is in here, so the link stays where it is.
            h_flex()
                .h_10()
                .px_3()
                .justify_between()
                .border_t_1()
                .border_color(cx.roles().line)
                .child(create)
                .children(is_old.then(|| note("Asking Confluence…", cx))),
        )
        .into_any_element()
}

impl Shell {
    /// Opens the list of Confluence pages. The chosen one becomes a web link.
    pub(crate) fn choose_page(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let shell = cx.weak_entity();
        let choose: Choose = Rc::new(move |page, window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.close_floating(window, cx);
                let link = Change::WebLink {
                    id: None,
                    url: page.url,
                    title: page.title,
                };
                shell.edit(item, link, cx);
            });
        });
        let questions = self.editing.questions.clone();
        let list = cx.new(|cx| {
            let pages = Pages {
                questions,
                query: String::new(),
                found: Vec::new(),
                note: None,
                selected: None,
                choose,
                asking: Task::ready(()),
                is_asking: false,
            };
            let mut list = ListState::new(pages, window, cx).searchable(true);
            list.delegate_mut().ask(window, cx);
            list
        });
        // The line below the list is drawn here.
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        self.float(What::Pages(list), window, cx);
    }
}
