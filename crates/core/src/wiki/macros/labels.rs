//! Lists of labels.

use std::{cmp::Reverse, collections::HashMap};

use super::{
    About, Around, File, Group, Label, LabelList, Out, Param, ParamKind as Is, Params,
    lists::{COPYING, On},
    param,
    params::parts,
};
use crate::{adf::Macro, search::fold, store::StoreError, wiki::Content};

const fn about(key: &'static str, name: &'static str, params: &'static [Param]) -> About {
    About {
        key,
        name,
        group: Group::Content,
        params,
        can_insert: true,
    }
}

pub(super) const FILE: File = File {
    about: &[
        about(
            "listlabels",
            "Labels list",
            &[
                param("spaceKey", "Space", Is::Space).or("@self"),
                param("excludedLabels", "Leave these out", Is::Labels),
            ],
        ),
        about(
            "popular-labels",
            "Popular labels",
            &[
                param("count", "Number of labels", Is::Number { most: None }).or("100"),
                param("spaceKey", "Only of this space", Is::Space),
                param(
                    "style",
                    "Style",
                    Is::Choice(&[("list", "List"), ("heatmap", "By size")]),
                )
                .or("list"),
            ],
        ),
        about(
            "related-labels",
            "Related labels",
            &[param("labels", "Related to these labels", Is::Labels)],
        ),
    ],
    work_out,
};

/// Every label with how much content has it, by name.
fn count<'a>(all: impl Iterator<Item = &'a Content>) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for label in all
        .filter_map(|it| it.extras.as_ref())
        .flat_map(|it| &it.labels)
    {
        *counts.entry(label).or_default() += 1;
    }
    let counts = counts.into_iter();
    let mut all: Vec<_> = counts.map(|(it, count)| (it.to_string(), count)).collect();
    all.sort_by_cached_key(|(it, _)| (fold(it), it.clone()));
    all
}

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    let is_whole = on.is_whole() && around.store.extras_complete()?;
    let list = |name: String, space: Option<u64>, labels: Vec<(String, usize)>| LabelList {
        name,
        space,
        labels: labels
            .into_iter()
            .map(|(name, count)| Label {
                name,
                count: Some(count),
            })
            .collect(),
        by_size: false,
        gaps: (!is_whole).then_some(COPYING),
        empty: "There are no labels.",
    };
    if it.key == "related-labels" {
        return related(&on, list);
    }
    let (mut all, mut space) = (on.site.all.iter().collect::<Vec<_>>(), None);
    let key = params.get("spaceKey");
    if !key.is_empty() {
        let these = on.spaces(Some(key));
        if these.is_empty() {
            return Ok(on.no_space(key));
        }
        all.retain(|it| these.contains(&it.space));
        // One of them is a page of its own in Jirst.
        space = these.iter().next().copied().filter(|_| these.len() == 1);
    }
    let mut labels = count(all.into_iter());
    if it.key == "listlabels" {
        let out: Vec<String> = parts(params.get("excludedLabels"))
            .map(str::to_lowercase)
            .collect();
        labels.retain(|(it, _)| !out.contains(&it.to_lowercase()));
        return Ok(Out::Labels(list("Labels".into(), space, labels)));
    }
    labels.sort_by_key(|it| Reverse(it.1));
    labels.truncate(params.number("count").unwrap_or(100));
    let by_size = params.get("style") == "heatmap";
    if by_size {
        labels.sort_by_cached_key(|(it, _)| fold(it));
    }
    Ok(Out::Labels(LabelList {
        by_size,
        ..list("Popular labels".into(), space, labels)
    }))
}

/// Labels that stand next to one of these on some page, the most used first.
fn related(
    on: &On,
    list: impl Fn(String, Option<u64>, Vec<(String, usize)>) -> LabelList,
) -> Result<Out, StoreError> {
    let chosen: Vec<String> = parts(on.params.get("labels"))
        .map(str::to_lowercase)
        .collect();
    let from = match chosen.is_empty() {
        false => chosen,
        true => {
            let here = on.around.here()?;
            // Of a page that the copy doesn't have, or not everything of.
            let Some(extras) = here.and_then(|it| it.extras.as_ref()) else {
                return Ok(Out::Ask);
            };
            extras.labels.iter().map(|it| it.to_lowercase()).collect()
        }
    };
    let mut counts: HashMap<String, usize> = HashMap::new();
    for content in &on.site.all {
        let own = content.extras.as_ref().map_or(&[][..], |it| &it.labels);
        for label in own {
            let name = label.to_lowercase();
            // Next to another one than itself.
            let has_other = own.iter().any(|it| {
                let it = it.to_lowercase();
                it != name && from.contains(&it)
            });
            if has_other {
                *counts.entry(label.clone()).or_default() += 1;
            }
        }
    }
    let mut all: Vec<_> = counts.into_iter().collect();
    all.sort_by_cached_key(|(it, count)| (Reverse(*count), fold(it)));
    Ok(Out::Labels(LabelList {
        empty: "There are no related labels.",
        ..list("Related labels".into(), None, all)
    }))
}
