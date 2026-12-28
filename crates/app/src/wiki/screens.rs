//! The screens of Confluence, and what shows for one that Jirst doesn't have yet.

use gpui_kit::{
    AnyView, Context, IntoElement, Render, Window,
    assets::IconName,
    component::{
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        v_flex,
    },
    prelude::*,
};
use jirst_core::wiki::FilesOf;
use serde::{Deserialize, Serialize};

use crate::{
    screens::{Screen, TopEntry},
    shell::Shell,
    ui::web_link,
    wiki::{
        blog::BlogView,
        home::{HomePage, Which},
        labels::Labels,
        manage::{ManageView, Of},
        page::{Goal, PageView, Where},
        page_files::FilesPage,
        people::PeopleView,
        profile::ProfileView,
        search::SearchPage,
        space::SpaceView,
        space_settings::SettingsView,
        spaces::SpacesView,
        tasks::{TasksPage, Whose},
        template_edit::TemplateEdit,
        templates::{Place, Templates},
        trash::TrashView,
    },
};

/// Spaces, people and content go by their id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WikiScreen {
    /// "For you".
    Home,
    Recent,
    Starred,
    Drafts,
    /// What this person has to do, and what they gave others.
    Tasks,
    SpaceTasks {
        space: String,
    },
    PageTasks {
        id: String,
    },
    /// Those that someone else has to do.
    PersonTasks {
        id: String,
    },
    /// All of them.
    Spaces,
    /// Without a space those of the whole site, and with a label the content that has it.
    Labels {
        space: Option<String>,
        label: Option<String>,
    },
    People,
    Person {
        id: String,
    },
    /// Who is in it.
    Group {
        id: String,
    },
    Search,
    /// Its overview.
    Space {
        space: String,
    },
    Blog {
        space: String,
    },
    SpaceSettings {
        space: String,
    },
    Trash {
        space: String,
    },
    /// The files of a page, or of something else that has them.
    PageFiles {
        id: String,
    },
    SpaceFiles {
        space: String,
    },
    /// Those of a space with those of the whole site, or only the latter.
    Templates {
        space: Option<String>,
    },
    /// One that this person writes, by its number in the copy.
    TemplateDraft {
        draft: String,
    },
    /// Everything in a space, to change several at once.
    Manage {
        space: String,
    },
    /// The same of what a search found. It is a search as JSON.
    ManageFound {
        search: String,
    },
    /// A page, or something else in the content tree.
    Content {
        id: String,
        /// Opens at this one.
        comment: Option<String>,
        /// An older one.
        version: Option<u64>,
    },
}

impl WikiScreen {
    pub fn name(&self) -> &'static str {
        match self {
            WikiScreen::Home => "For you",
            WikiScreen::Recent => "Recent",
            WikiScreen::Starred => "Starred",
            WikiScreen::Drafts => "Drafts",
            WikiScreen::Tasks
            | WikiScreen::SpaceTasks { .. }
            | WikiScreen::PageTasks { .. }
            | WikiScreen::PersonTasks { .. } => "Tasks",
            WikiScreen::Spaces => "Spaces",
            WikiScreen::Labels { .. } => "Labels",
            WikiScreen::People => "People",
            WikiScreen::Person { .. } => "Profile",
            WikiScreen::Group { .. } => "Group",
            WikiScreen::Search => "Search",
            WikiScreen::Space { .. } => "Space",
            WikiScreen::Blog { .. } => "Blog",
            WikiScreen::SpaceSettings { .. } => "Space settings",
            WikiScreen::Trash { .. } => "Trash",
            WikiScreen::PageFiles { .. } | WikiScreen::SpaceFiles { .. } => "Files",
            WikiScreen::Templates { .. } => "Templates",
            WikiScreen::TemplateDraft { .. } => "Template",
            WikiScreen::Manage { .. } | WikiScreen::ManageFound { .. } => "Manage content",
            WikiScreen::Content { .. } => "Page",
        }
    }

    /// Where Confluence has it, below the address of the site. `None` when that isn't documented, or
    /// needs more than Jirst knows, such as the key of a space.
    fn address(&self) -> Option<String> {
        Some(match self {
            WikiScreen::Spaces => "/wiki/spaces".into(),
            WikiScreen::Search => "/wiki/search".into(),
            WikiScreen::People => "/wiki/people".into(),
            WikiScreen::Person { id } => format!("/wiki/people/{id}"),
            WikiScreen::Content { id, .. } => {
                format!("/wiki/pages/viewpage.action?pageId={id}")
            }
            _ => return None,
        })
    }
}

/// At the top of the sidebar, in the order on screen.
pub const ENTRIES: &[TopEntry] = &[
    TopEntry {
        name: "For you",
        icon: IconName::User,
        screen: || Screen::Wiki(WikiScreen::Home),
    },
    TopEntry {
        name: "Recent",
        icon: IconName::Clock,
        screen: || Screen::Wiki(WikiScreen::Recent),
    },
    TopEntry {
        name: "Starred",
        icon: IconName::Star,
        screen: || Screen::Wiki(WikiScreen::Starred),
    },
    TopEntry {
        name: "Drafts",
        icon: IconName::Pencil,
        screen: || Screen::Wiki(WikiScreen::Drafts),
    },
    TopEntry {
        name: "Tasks",
        icon: IconName::SquareCheck,
        screen: || Screen::Wiki(WikiScreen::Tasks),
    },
    TopEntry {
        name: "Spaces",
        icon: IconName::LayoutGrid,
        screen: || Screen::Wiki(WikiScreen::Spaces),
    },
    TopEntry {
        name: "People",
        icon: IconName::Users,
        screen: || Screen::Wiki(WikiScreen::People),
    },
];

/// The view of a screen. One that is built gets a line here.
pub fn make(
    screen: &WikiScreen,
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyView {
    match screen {
        WikiScreen::Search => return SearchPage::new(shell, window, cx).into(),
        WikiScreen::People => return PeopleView::new(None, shell, window, cx).into(),
        WikiScreen::Group { id } => {
            return PeopleView::new(Some(id), shell, window, cx).into();
        }
        WikiScreen::Person { id } => return ProfileView::new(id, shell, cx).into(),
        WikiScreen::Labels { space, label } => {
            return Labels::new(space.as_deref(), label.as_deref(), shell, window, cx).into();
        }
        WikiScreen::PageFiles { id } => {
            if let Ok(id) = id.parse() {
                return FilesPage::new(FilesOf::Page(id), shell, window, cx).into();
            }
        }
        WikiScreen::SpaceFiles { space } => {
            if let Ok(space) = space.parse() {
                return FilesPage::new(FilesOf::Space(space), shell, window, cx).into();
            }
        }
        WikiScreen::Templates { space } => {
            let space = space.as_ref().and_then(|it| it.parse().ok());
            return Templates::new(Place::Screen, space, None, shell, window, cx).into();
        }
        WikiScreen::TemplateDraft { draft } => {
            if let Ok(draft) = draft.parse() {
                return TemplateEdit::new(draft, shell, window, cx).into();
            }
        }
        WikiScreen::Manage { space } => {
            if let Ok(space) = space.parse() {
                return ManageView::new(Of::Space(space), shell, window, cx).into();
            }
        }
        WikiScreen::ManageFound { search } => {
            if let Ok(search) = serde_json::from_str(search) {
                return ManageView::new(Of::Search(search), shell, window, cx).into();
            }
        }
        _ => {}
    }
    if let Some(whose) = Whose::of(screen) {
        return TasksPage::new(whose, shell, cx).into();
    }
    let start = match screen {
        WikiScreen::Home => Some(Which::Home),
        WikiScreen::Recent => Some(Which::Recent),
        WikiScreen::Starred => Some(Which::Starred),
        WikiScreen::Drafts => Some(Which::Drafts),
        _ => None,
    };
    if let Some(which) = start {
        return HomePage::new(which, shell, window, cx).into();
    }
    if let WikiScreen::Content { id, version, .. } = screen
        && let Ok(id) = id.parse()
    {
        let page = PageView::new(id, Where::Main, shell, cx);
        if let Some(version) = version {
            let goal = Some(Goal::Version(*version));
            page.update(cx, |page, cx| page.start_at(goal, cx));
        }
        return page.into();
    }
    match screen {
        WikiScreen::Spaces => return SpacesView::new(shell, window, cx).into(),
        WikiScreen::Space { space } if let Ok(id) = space.parse() => {
            return SpaceView::new(id, shell, cx).into();
        }
        WikiScreen::SpaceSettings { space } if let Ok(id) = space.parse() => {
            return SettingsView::new(id, shell, cx).into();
        }
        WikiScreen::Trash { space } if let Ok(id) = space.parse() => {
            return TrashView::new(id, shell, cx).into();
        }
        WikiScreen::Blog { space } if let Ok(id) = space.parse() => {
            return BlogView::new(id, shell, window, cx).into();
        }
        _ => {}
    }
    let site = &shell.session().credentials.site;
    let (link, address) = match screen.address() {
        Some(address) => ("Open in browser", address),
        // Its start page, which has a way to all of them.
        None => ("Open Confluence", "/wiki/home".into()),
    };
    let url = format!("{site}{address}");
    let name = screen.name();
    cx.new(|_| NotYet { name, link, url }).into()
}

/// A screen that only Confluence has for now.
struct NotYet {
    name: &'static str,
    link: &'static str,
    url: String,
}

impl Render for NotYet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = "Jirst can't show this yet. You can find it in Confluence.";
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(self.name))
            .description(EmptyDescription::new().child(text));
        let link = web_link("open-wiki", self.link, self.url.clone());
        let empty = Empty::new().header(header);
        // In the middle, as when no board is open.
        v_flex()
            .size_full()
            .child(empty.content(EmptyContent::new().child(link)))
    }
}
