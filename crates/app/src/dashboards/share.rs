//! What someone does with a whole dashboard: make it, name and share it, copy it or delete it.

use std::rc::Rc;

use gpui_kit::{
    App, Context, WeakEntity, Window,
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
};
use jirst_core::{
    dashboards::{Dashboard, SetupState},
    model::RefKind,
    reports::Source,
    site_changes::{DashboardForm, Share, SiteChange},
};
use serde_json::Value;

use crate::{
    releases::{
        OFFLINE,
        dialog::{Form, Kind, Row, Values, text},
        done,
    },
    screens::Screen,
    share::{Shared, Warns, shares_in},
    shell::Shell,
};

/// A filter that a gadget shows, and who can see that.
#[derive(Default)]
struct Inside {
    /// Without one, Jirst doesn't have this filter: this person can't see it, or it is gone.
    name: Option<String>,
    owner: Option<String>,
    shares: Vec<Share>,
}

impl Inside {
    fn is_seen_by(&self, who: &Share) -> bool {
        let is_owner = matches!(who, Share::Person { id } if self.owner.as_ref() == Some(id));
        is_owner
            || self.shares.iter().any(|share| match (share, who) {
                (Share::Public, _) => true,
                (Share::Everyone, who) => *who != Share::Public,
                (Share::Space { id }, Share::Role { space, .. }) => id == space,
                (share, who) => share == who,
            })
    }
}

/// Which filters some of these people can't see. A gadget never shows more than its viewer may see.
fn hidden_inside(filters: &[Inside], shares: &[Share]) -> Option<String> {
    let hidden = filters
        .iter()
        .filter(|filter| shares.iter().any(|who| !filter.is_seen_by(who)));
    let hidden: Vec<_> = hidden.filter_map(|it| it.name.as_deref()).collect();
    let is_unsure = !shares.is_empty() && filters.iter().any(|it| it.name.is_none());
    let unsure = is_unsure.then(|| {
        "This dashboard uses a filter that you can't see. Jirst can't tell who can.".to_owned()
    });
    let Some((last, others)) = hidden.split_last() else {
        return unsure;
    };
    let known = match others {
        [] => format!(
            "Not everyone here can see the filter {last}. For them, its gadget stays empty."
        ),
        others => format!(
            "Not everyone here can see the filters {} and {last}. For them, those gadgets stay \
             empty.",
            others.join(", ")
        ),
    };
    Some(match unsure {
        Some(unsure) => format!("{known} {unsure}"),
        None => known,
    })
}

fn form(values: &Values) -> DashboardForm {
    DashboardForm {
        name: text(values, "name"),
        description: text(values, "description"),
        viewers: shares_in(values, "viewers"),
        editors: shares_in(values, "editors"),
    }
}

impl Shell {
    fn may_administer(&self) -> bool {
        self.may_on_site().is_some_and(|may| may.administer)
    }

    /// As Jira gives it, because that has names in it.
    fn raw_dashboard(&self, id: &str) -> Option<Value> {
        let store = self.copy.store.borrow();
        let all = store.as_ref()?.references(RefKind::Dashboard).ok()?;
        all.into_iter().find(|it| it.id == id).map(|it| it.json)
    }

    /// What someone should know about the gadgets when they share this dashboard.
    fn warns_about(&self, dashboard: &str, cx: &App) -> Rc<Warns> {
        let gadgets = || {
            let store = self.copy.store.borrow();
            let names = self.board_area.read(cx).names()?;
            store.as_ref()?.gadgets(dashboard, names).ok()?
        };
        let Some(gadgets) = gadgets() else {
            return Rc::new(|shares| {
                let text = "Open this dashboard once. Then Jirst says here which of its filters \
                            these people can't see.";
                (!shares.is_empty()).then(|| text.into())
            });
        };
        let mut inside: Vec<(String, Inside)> = Vec::new();
        for gadget in gadgets {
            let (SetupState::Ready { setup, .. } | SetupState::Asks { known: setup }) =
                gadget.setup;
            let Some(Source::Filter(id)) = setup.source else {
                continue;
            };
            if inside.iter().any(|it| it.0 == id) {
                continue;
            }
            let Some(filter) = self.filters.iter().find(|it| it.id == id) else {
                inside.push((id, Inside::default()));
                continue;
            };
            let DashboardForm {
                viewers, editors, ..
            } = DashboardForm::of(&filter.json);
            let owner = filter.json["owner"]["accountId"].as_str();
            let filter = Inside {
                name: Some(filter.name.clone()),
                owner: owner.map(String::from),
                shares: [viewers, editors].concat(),
            };
            inside.push((id, filter));
        }
        let inside: Vec<_> = inside.into_iter().map(|(_, it)| it).collect();
        Rc::new(move |shares| hidden_inside(&inside, shares))
    }

    /// `of` is what someone changes, and `from` what the gadgets come from.
    fn dashboard_rows(
        &self,
        (name, description): (&str, &str),
        of: Option<&Dashboard>,
        from: Option<&Dashboard>,
        cx: &App,
    ) -> Vec<Row> {
        let json = of.and_then(|it| self.raw_dashboard(&it.id));
        let mut rows = vec![
            Row::line("name", "Name", name),
            Row {
                required: false,
                kind: Kind::Text,
                ..Row::line("description", "Description", description)
            },
        ];
        rows.extend(self.sharing_rows(Shared {
            what: "dashboard",
            json: json.as_ref(),
            url: of.map(|it| it.url.clone()).unwrap_or_default(),
            warns: from.map(|it| self.warns_about(&it.id, cx)),
        }));
        rows
    }

    pub(crate) fn create_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form_of = Form {
            title: "Create dashboard".into(),
            button: "Create",
            is_danger: false,
            about: None,
            rows: self.dashboard_rows(("", ""), None, None, cx),
        };
        let make = |values: &Values| SiteChange::CreateDashboard(form(values));
        let made = |shell: &mut Shell,
                    id: Option<String>,
                    _: &Values,
                    window: &mut Window,
                    cx: &mut Context<Shell>| {
            let Some(id) = id else { return };
            shell.go(Screen::Dashboard(id.clone()), window, cx);
            let mut pages = shell.screens.dashboard_pages();
            if let Some(page) = pages.find(|it| it.read(cx).id() == id) {
                // It asks the shell things, which is busy now.
                window.defer(cx, move |window, cx| {
                    page.update(cx, |page, cx| page.start_editing(window, cx));
                });
            }
        };
        self.ask("", form_of, make, made, window, cx);
    }

    fn copy_dashboard(&mut self, about: &Dashboard, window: &mut Window, cx: &mut Context<Self>) {
        let name = format!("Copy of {}", about.name);
        let form_of = Form {
            title: format!("Copy {}", about.name),
            button: "Copy",
            is_danger: false,
            about: Some("The copy has the same gadgets, and is yours.".into()),
            rows: self.dashboard_rows((&name, &about.description), None, Some(about), cx),
        };
        let id = about.id.clone();
        let make = move |values: &Values| SiteChange::CopyDashboard {
            id: id.clone(),
            to: form(values),
        };
        let made = |shell: &mut Shell,
                    id: Option<String>,
                    _: &Values,
                    window: &mut Window,
                    cx: &mut Context<Shell>| {
            if let Some(id) = id {
                shell.go(Screen::Dashboard(id), window, cx);
            }
        };
        self.ask("", form_of, make, made, window, cx);
    }

    fn rename_dashboard(&mut self, about: &Dashboard, window: &mut Window, cx: &mut Context<Self>) {
        let from = DashboardForm {
            name: about.name.clone(),
            description: about.description.clone(),
            viewers: about.viewers.clone(),
            editors: about.editors.clone(),
        };
        let words = (&*about.name, &*about.description);
        let form_of = Form {
            title: format!("Rename or share {}", about.name),
            button: "Save",
            is_danger: false,
            about: None,
            rows: self.dashboard_rows(words, Some(about), Some(about), cx),
        };
        let id = about.id.clone();
        let make = move |values: &Values| SiteChange::EditDashboard {
            id: id.clone(),
            from: from.clone(),
            to: form(values),
        };
        let saved = |_: &mut Shell, _, _: &Values, _: &mut Window, _: &mut Context<Shell>| {};
        self.ask("", form_of, make, saved, window, cx);
    }

    fn delete_dashboard(&mut self, about: &Dashboard, window: &mut Window, cx: &mut Context<Self>) {
        let text = "Nobody can open it after this. An administrator can restore it in Jira for 60 \
                    days. Its filters and work items stay.";
        let form_of = Form {
            title: format!("Delete {}", about.name),
            button: "Delete",
            is_danger: true,
            about: Some(text.into()),
            rows: Vec::new(),
        };
        let (id, name) = (about.id.clone(), about.name.clone());
        let to_send = id.clone();
        let make = move |_: &Values| SiteChange::DeleteDashboard {
            id: to_send.clone(),
        };
        let gone = move |shell: &mut Shell,
                         _,
                         _: &Values,
                         window: &mut Window,
                         cx: &mut Context<Shell>| {
            shell.notify(done(format!("Deleted {name}")), cx);
            if shell.screens.dashboard() == Some(&id) {
                shell.go(Screen::Dashboards, window, cx);
            }
        };
        self.ask("", form_of, make, gone, window, cx);
    }

    /// Where an administrator finds deleted dashboards. `None` for everyone else.
    pub(crate) fn deleted_dashboards(&self) -> Option<String> {
        let site = &self.session().credentials.site;
        let page = format!("{site}/secure/admin/dashboards/ViewSharedDashboards.jspa");
        self.may_administer().then_some(page)
    }
}

type Act = fn(&mut Shell, &Dashboard, &mut Window, &mut Context<Shell>);

/// What can be done with a dashboard, on its page and in the list.
pub fn dashboard_menu(
    menu: PopupMenu,
    shell: &WeakEntity<Shell>,
    about: &Dashboard,
    cx: &App,
) -> PopupMenu {
    let Some(this) = shell.upgrade() else {
        return menu;
    };
    let this = this.read(cx);
    let is_offline = this.is_offline();
    let act = |label: &'static str, act: Act| {
        let (shell, about) = (shell.clone(), about.clone());
        let item = PopupMenuItem::new(label).disabled(is_offline);
        item.on_click(move |_, window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, &about, window, cx));
        })
    };
    let browse = |label: &'static str| {
        let url = about.url.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| cx.open_url(&url))
    };
    // The default one belongs to the whole site.
    let may_edit = can_edit(about);
    let is_mine = about.owner.as_ref().is_some_and(|it| it.id == this.me().id);
    let may_delete = !about.is_default && (is_mine || this.may_administer());
    menu.when(is_offline, |menu| menu.label(OFFLINE))
        .when(may_edit, |menu| {
            menu.item(act("Rename or share…", Shell::rename_dashboard))
        })
        .item(act("Copy…", Shell::copy_dashboard))
        .separator()
        .when(may_edit, |menu| {
            menu.item(browse("Change layout in browser"))
        })
        .item(browse("Open in browser"))
        .when(may_delete, |menu| {
            menu.separator()
                .item(act("Delete…", Shell::delete_dashboard))
        })
}

/// Whether this person may change it here. The default one belongs to the whole site.
pub fn can_edit(about: &Dashboard) -> bool {
    about.may_edit && !about.is_default
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_sees_a_filter() {
        let group = |id: &str| Share::Group { id: id.into() };
        let filter = |name: &str, shares: Vec<Share>| Inside {
            name: Some(name.into()),
            owner: Some("kim".into()),
            shares,
        };
        let kim = Share::Person { id: "kim".into() };
        let private = filter("Mine", Vec::new());
        assert!(private.is_seen_by(&kim) && !private.is_seen_by(&group("g")));
        let all = filter("All", vec![Share::Everyone]);
        assert!(all.is_seen_by(&group("g")) && !all.is_seen_by(&Share::Public));

        let both = [private, all];
        assert_eq!(hidden_inside(&both, &[]), None);
        assert_eq!(hidden_inside(&both, &[kim]), None);
        let text = hidden_inside(&both, &[Share::Everyone]).unwrap();
        assert!(text.contains("the filter Mine."), "{text}");
        let text = hidden_inside(&both, &[Share::Public]).unwrap();
        assert!(text.contains("the filters Mine and All."), "{text}");
    }
}
