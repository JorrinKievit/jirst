//! Running a query, on the local copy or at Jira.

use chrono::{DateTime, Utc};

use crate::{
    api::ApiError,
    ask::Questions,
    facts::Index,
    jql::{Clause, Names, NotLocal, Op, Query, Value, write},
};

/// What a query found, in the order of the query.
#[derive(Clone, PartialEq)]
pub struct Results {
    pub ids: Vec<u64>,
    pub by: AnsweredBy,
    /// How many of them aren't copied, so nothing can be shown of them.
    pub missing: usize,
    /// `false` when Jira has more than these.
    pub complete: bool,
    /// They aren't complete because a page failed, and not because someone stopped it.
    pub failed: bool,
    /// The local copy holds only the spaces that someone chose, and Jirst looked nowhere else.
    pub only_copied_spaces: bool,
}

#[derive(Clone, PartialEq)]
pub enum AnsweredBy {
    Jirst,
    /// `part` is the piece of the query that Jirst can't answer. Show it, but don't log it.
    Jira {
        part: String,
        at: DateTime<Utc>,
    },
}

/// Jira's own filters, in its order. Its API doesn't list them.
pub const SYSTEM_FILTERS: [(&str, &str); 9] = [
    (
        "My open work items",
        "assignee = currentUser() AND resolution = Unresolved ORDER BY updated DESC",
    ),
    (
        "Reported by me",
        "reporter = currentUser() ORDER BY created DESC",
    ),
    ("All work items", "ORDER BY created DESC"),
    (
        "Open work items",
        "resolution = Unresolved ORDER BY priority DESC, updated DESC",
    ),
    (
        "Done work items",
        "statusCategory = Done ORDER BY updated DESC",
    ),
    // Finds nothing through the API, so Jirst shows what was opened in Jirst.
    (
        "Viewed recently",
        "issuekey in issueHistory() ORDER BY lastViewed DESC",
    ),
    ("Created recently", "created >= -1w ORDER BY created DESC"),
    (
        "Resolved recently",
        "resolutiondate >= -1w ORDER BY updated DESC",
    ),
    ("Updated recently", "updated >= -1w ORDER BY updated DESC"),
];

/// Runs a query on the local copy. Without `ORDER BY`, the highest key comes first, as in Jira.
/// [`NotLocal`] says why Jira has to do it: see [`ask_jira`].
pub fn run(
    query: &Query,
    names: &Names,
    index: &Index,
    now: DateTime<Utc>,
) -> Result<Results, NotLocal> {
    let bound = query.bind(names, index, now)?;
    let mut found = index.iter().filter(|item| bound.matches(item)).collect();
    bound.sort(&mut found, index);
    Ok(Results {
        ids: found.into_iter().map(|item| item.id).collect(),
        by: AnsweredBy::Jirst,
        missing: 0,
        complete: true,
        failed: false,
        only_copied_spaces: names.only_some_spaces(),
    })
}

/// The text of a query for Jira, which refuses one without any limit.
pub fn for_jira(query: &Query) -> String {
    let everything = || Clause::Term {
        field: "created".into(),
        op: Op::IsNot,
        value: Value::Empty,
    };
    write(&Query {
        clause: Some(query.clause.clone().unwrap_or_else(everything)),
        order: query.order.clone(),
    })
}

/// Whether it is about what someone opened. Jira finds nothing for that through the API, and
/// [`Store::viewed`](crate::store::Store::viewed) has it.
pub fn is_history(query: &Query) -> bool {
    let history = crate::jql::parse("issuekey in issueHistory()");
    history.is_ok_and(|history| history.clause == query.clause)
}

/// Asks Jira for everything a query finds. `each` gets what there is after every page, and stops
/// it with `false`. Blocking, so call it on a background thread.
///
/// When a later page fails, the ones before it are the results, and they aren't complete.
pub fn ask_jira(
    questions: &dyn Questions,
    query: &Query,
    part: &str,
    is_here: impl Fn(u64) -> bool,
    now: DateTime<Utc>,
    mut each: impl FnMut(&Results) -> bool,
) -> Result<Results, ApiError> {
    let jql = for_jira(query);
    let part = part.into();
    let mut results = Results {
        ids: Vec::new(),
        by: AnsweredBy::Jira { part, at: now },
        missing: 0,
        complete: false,
        failed: false,
        only_copied_spaces: false,
    };
    let mut seen = std::collections::HashSet::new();
    let mut next: Option<String> = None;
    loop {
        let (mut ids, more) = match questions.query_page(&jql, next.as_deref()) {
            Ok(page) => page,
            Err(error) if next.is_none() => return Err(error),
            Err(_) => {
                results.failed = true;
                return Ok(results);
            }
        };
        // Something that changes while we read can come on two pages.
        ids.retain(|id| seen.insert(*id));
        results.missing += ids.iter().filter(|id| !is_here(**id)).count();
        results.ids.extend(ids);
        results.complete = more.is_none();
        if !each(&results) || more.is_none() {
            return Ok(results);
        }
        next = more;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jql::{parse, tests::Site};

    #[test]
    fn runs_here_or_there() {
        let site = Site::new();
        let run = |jql: &str| run(&parse(jql).unwrap(), &site.names, &site.index, site.now);
        for (jql, expected) in site.list("orders") {
            let results = run(&jql).unwrap_or_else(|_| panic!("{jql}"));
            let keys = results
                .ids
                .iter()
                .map(|id| &*site.index.item(*id).unwrap().key);
            assert!(keys.eq(expected.iter().map(|key| &**key)), "{jql}");
            assert!(results.by == AnsweredBy::Jirst && results.complete && results.missing == 0);
        }
        assert_eq!(run("ORDER BY created DESC").unwrap().ids.len(), 38);
        let part = |jql: &str| run(jql).err().unwrap().part;
        assert_eq!(part("assignee in membersOf(a)"), "membersOf()");
        assert_eq!(part("ORDER BY votes"), "votes");
    }

    #[test]
    fn says_that_only_some_spaces_are_copied() {
        let mut site = Site::new();
        let query = parse("ORDER BY created").unwrap();
        let only_some = |site: &Site| {
            let results = run(&query, &site.names, &site.index, site.now);
            results.ok().unwrap().only_copied_spaces
        };
        assert!(!only_some(&site));
        crate::sync::choose_spaces(&mut site.store, &["BTWO".into()]).unwrap();
        site.reload();
        assert!(only_some(&site));
    }

    #[test]
    fn unlimited_query() {
        let text = |jql: &str| for_jira(&parse(jql).unwrap());
        assert_eq!(
            text("ORDER BY votes"),
            "created is not EMPTY ORDER BY votes"
        );
        assert_eq!(text("votes = 1"), "votes = 1");
    }

    #[test]
    fn system_filters_can_be_read() {
        let site = Site::new();
        for (name, jql) in SYSTEM_FILTERS {
            let query = parse(jql).unwrap_or_else(|_| panic!("{name}"));
            let here = run(&query, &site.names, &site.index, site.now).is_ok();
            assert_eq!(here, name != "Viewed recently", "{name}");
        }
    }
}
