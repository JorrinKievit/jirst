//! The versions of every space in a plan, and those that go out together.

use std::collections::HashMap;

use chrono::NaiveDate;

use super::{CrossRelease, Opened, Plan, Source};
use crate::{facts::date, jql::Names, model::RefKind, releases::part};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanVersion {
    pub id: String,
    /// The id of its space.
    pub space: String,
    pub start: Option<NaiveDate>,
    pub release: Option<NaiveDate>,
    pub is_released: bool,
    /// Its work in the plan: to do, in progress and done.
    pub counts: [usize; 3],
    /// Its release date is over.
    pub is_overdue: bool,
    /// The open work that ends after its release date.
    pub too_late: Vec<u64>,
    /// The plan leaves out its work.
    pub is_left_out: bool,
}

/// The spaces that work in the plan comes from, also when all of it is left out.
pub fn spaces(plan: &Plan, opened: &Opened, names: &Names) -> Vec<String> {
    let sources = plan.sources.iter().filter_map(|source| match source {
        Source::Space(id) => Some(id.clone()),
        Source::Board(id) => names.space_of_board(id.parse().ok()?),
        Source::Filter(_) => None,
    });
    let left_out = plan.leave_out.versions.iter();
    let left_out = left_out.filter_map(|id| space_of(id, names));
    let items = opened.items.iter().filter_map(|id| {
        let space = opened.index.item(*id)?.first("project")?;
        Some(space.id.to_string())
    });
    let mut all: Vec<String> = Vec::new();
    for space in sources.chain(items).chain(left_out) {
        if !all.contains(&space) {
            all.push(space);
        }
    }
    all
}

fn space_of(version: &str, names: &Names) -> Option<String> {
    let (_, json) = names.thing(RefKind::Version, version)?;
    let id = json["projectId"].to_string();
    Some(id.trim_matches('"').into())
}

/// Every version of these spaces that isn't archived: by space, in Jira's order.
pub fn versions(
    plan: &Plan,
    opened: &Opened,
    spaces: &[String],
    names: &Names,
    today: NaiveDate,
) -> Vec<PlanVersion> {
    let mut items: HashMap<&str, Vec<u64>> = HashMap::new();
    for id in &opened.items {
        let its = opened.index.item(*id).map(|it| it.items("fixVersions"));
        for version in its.unwrap_or_default() {
            items.entry(&*version.id).or_default().push(*id);
        }
    }
    let of_space = |space: &String| {
        let all = names.versions_of(space);
        let all = all.filter(|(_, json)| json["archived"] != true);
        let all = all.map(|(id, json)| {
            let day = |name: &str| json[name].as_str().and_then(date);
            let (release, is_released) = (day("releaseDate"), json["released"] == true);
            let mut counts = [0; 3];
            let mut too_late = Vec::new();
            for id in items.get(id).into_iter().flatten() {
                let part = opened.index.item(*id).map_or(0, |it| part(it, names));
                counts[part] += 1;
                let end = opened.spans.get(id).and_then(|it| it.end).map(|it| it.0);
                let is_after = end.zip(release).is_some_and(|(end, day)| end > day);
                if part != 2 && is_after && !is_released {
                    too_late.push(*id);
                }
            }
            PlanVersion {
                id: id.into(),
                space: space.clone(),
                start: day("startDate"),
                release,
                is_released,
                counts,
                is_overdue: !is_released && release.is_some_and(|day| day < today),
                too_late,
                is_left_out: plan.leave_out.versions.iter().any(|it| it == id),
            }
        });
        all.collect::<Vec<_>>()
    };
    spaces.iter().flat_map(of_space).collect()
}

impl CrossRelease {
    /// The first start and the last release date of its versions.
    pub fn dates(&self, names: &Names) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let dates = self.versions.iter().map(|id| names.version_dates(id));
        let (starts, releases): (Vec<_>, Vec<_>) = dates.unzip();
        (
            starts.into_iter().flatten().min(),
            releases.into_iter().flatten().max(),
        )
    }

    /// Whether all of its versions are out.
    pub fn is_released(&self, names: &Names) -> bool {
        !self.versions.is_empty() && self.versions.iter().all(|id| names.is_released(id))
    }
}
