//! How often people looked at a page. Reading it through the API, as Jirst does, doesn't count.

use chrono::{DateTime, SecondsFormat, Utc};

use super::{V1, address};
use crate::api::{ApiError, Client};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Views {
    pub views: u64,
    /// How many different people and agents.
    pub viewers: u64,
}

pub fn of(client: &Client, id: u64) -> Result<Views, ApiError> {
    Ok(Views {
        views: count(client, id, "views", None)?,
        viewers: count(client, id, "viewers", None)?,
    })
}

/// The views from each of these moments to the next one, and from the last one to now. They go from
/// old to new. One request each, because Confluence only counts up to now.
pub fn between(client: &Client, id: u64, from: &[DateTime<Utc>]) -> Result<Vec<u64>, ApiError> {
    let since = from.iter().map(|at| count(client, id, "views", Some(*at)));
    let since: Vec<u64> = since.collect::<Result<_, _>>()?;
    let next = since.iter().skip(1).copied().chain([0]);
    // Someone can look while we ask.
    let views = since
        .iter()
        .zip(next)
        .map(|(it, next)| it.saturating_sub(next));
    Ok(views.collect())
}

fn count(
    client: &Client,
    id: u64,
    what: &str,
    from: Option<DateTime<Utc>>,
) -> Result<u64, ApiError> {
    let path = format!("{V1}/analytics/content/{id}/{what}");
    let at = match from {
        Some(from) => {
            let from = from.to_rfc3339_opts(SecondsFormat::Millis, true);
            address(&path, &[("fromDate", &from)])
        }
        None => path,
    };
    let answer = client.get(&at, &[])?;
    let count = answer["count"].as_u64();
    count.ok_or_else(|| ApiError::Unexpected("views without a number".into()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::fake_wiki::{FakeWiki, doc};

    #[test]
    fn views_per_week() {
        let wiki = FakeWiki::start();
        let space = wiki.space("HR", "People");
        let page = wiki.page(space, "Rounding", doc(&["one"]));
        let start: DateTime<Utc> = "2026-12-27T07:00:00Z".parse().unwrap();
        let week = Duration::from_secs(7 * 24 * 3600);
        for views in [2, 0, 3] {
            (0..views).for_each(|_| wiki.view(page));
            wiki.wait(week);
        }
        wiki.other_person().view(page);
        let client = wiki.client();
        let all = of(&client, page).unwrap();
        assert_eq!((all.views, all.viewers), (6, 2));
        let from: Vec<_> = (0..4).map(|it| start + week * it).collect();
        assert_eq!(between(&client, page, &from).unwrap(), [2, 0, 3, 1]);
        assert_eq!(of(&client, 5), Err(ApiError::NotFound));
    }
}
