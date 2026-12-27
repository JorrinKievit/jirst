//! The work items that have to do with a page, for its details.

use gpui_kit::{
    App, IntoElement, SharedString,
    assets::IconName,
    component::{button::Button, h_flex},
    div,
    prelude::*,
};
use jirst_core::{dashboards::Here, site::SiteUrl, store::StoreError, wiki::jira::Tie};

use super::{details::MOST, rows::row_with};
use crate::{
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory},
};

/// A work item of a page.
pub struct Row {
    pub key: String,
    pub url: String,
    summary: String,
    status: Option<(String, StatusCategory)>,
    who: Option<String>,
    tie: Tie,
}

pub struct Found {
    /// Not more than the details show.
    pub rows: Vec<Row>,
    pub count: usize,
}

pub fn read(all: Vec<(u64, Tie)>, here: Here, site: &SiteUrl) -> Result<Found, StoreError> {
    let count = all.len();
    let mut rows = Vec::new();
    for (id, tie) in all.into_iter().take(MOST) {
        let Some(known) = here.index.item(id) else {
            continue;
        };
        let Some(item) = here.store.work_item(&known.key)? else {
            continue;
        };
        let text = |it: &serde_json::Value| it.as_str().map(String::from);
        let status = &item.fields["status"];
        let category = StatusCategory::of(status["statusCategory"]["key"].as_str());
        rows.push(Row {
            url: format!("{site}/browse/{}", item.key),
            summary: text(&item.fields["summary"]).unwrap_or_default(),
            status: text(&status["name"]).map(|it| (it, category)),
            who: text(&item.fields["assignee"]["displayName"]),
            tie,
            key: item.key,
        });
    }
    Ok(Found { rows, count })
}

impl Row {
    pub fn button(&self, at: usize, cx: &App) -> Button {
        let who = self.who.as_deref().unwrap_or("Unassigned");
        let who = match self.tie {
            Tie::OnPage => who.to_string(),
            Tie::InList => format!("{who}, in a list"),
            Tie::LinksHere => format!("{who}, links here"),
        };
        let status = self.status.as_ref();
        let kind = status.map_or_else(|| who.clone(), |(name, _)| format!("{name}, {who}"));
        let status = status.map(|(name, category)| Lozenge::new(name.clone(), *category));
        let below = h_flex().gap_1p5().min_w_0().children(status).child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(who),
        );
        let title = SharedString::from(format!("{} {}", self.key, self.summary));
        let (button, icon) = (Button::new(("jira-work", at)), IconName::SquareCheck);
        row_with(button, icon, title, &kind, Some(below.into_any_element()))
    }
}
