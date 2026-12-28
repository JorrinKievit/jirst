//! Macros about people and spaces.

use std::cmp::Reverse;

use super::{
    About, Around, Cell, File, Group, Out, Param, ParamKind as Is, Params, People, Someone, Table,
    TableRow,
    lists::{COPYING, On},
    out::{linked, paragraph, text},
    param,
    params::parts,
};
use crate::{
    adf::{Block, Cell as BlockCell, Look, Macro},
    search::fold,
    store::StoreError,
    wiki::{Space, find::Filters},
};

const fn about(
    key: &'static str,
    name: &'static str,
    can_insert: bool,
    params: &'static [Param],
) -> About {
    About {
        key,
        name,
        group: Group::Content,
        params,
        can_insert,
    }
}

const SWITCH: Is = Is::Switch;
const WIDTH: Param = param("width", "Width", Is::Text).or("100%");

pub(super) const FILE: File = File {
    about: &[
        about(
            "contributors",
            "Contributors",
            true,
            &[
                param("page", "Page", Is::Page),
                param(
                    "include",
                    "What they did",
                    Is::Several(&[
                        ("authors", "Wrote"),
                        ("comments", "Commented"),
                        ("labels", "Added labels"),
                        ("watches", "Watch it"),
                    ]),
                )
                .or("authors"),
                param(
                    "order",
                    "Sort by",
                    Is::Choice(&[
                        ("count", "Number of contributions"),
                        ("name", "Name"),
                        ("update", "Last contribution"),
                    ]),
                )
                .or("count"),
                param("reverse", "Reverse order", SWITCH).or("false"),
                param(
                    "limit",
                    "Maximum number of people",
                    Is::Number { most: None },
                ),
                param(
                    "mode",
                    "Show as",
                    Is::Choice(&[("inline", "One line"), ("list", "List")]),
                )
                .or("inline"),
                param("showCount", "Show number of contributions", SWITCH).or("false"),
                param("showLastTime", "Show time of the last one", SWITCH).or("false"),
                param("showAnonymous", "Show anonymous contributions", SWITCH).or("false"),
                param(
                    "scope",
                    "Also below the page",
                    Is::Choice(&[
                        ("children", "The pages directly below it"),
                        ("descendants", "Everything below it"),
                    ]),
                ),
                param("labels", "Labels", Is::Labels),
                param("spaces", "Spaces", Is::Spaces),
                param(
                    "contentType",
                    "Kind",
                    Is::Choice(&[("pages", "Pages"), ("blogposts", "Blog posts")]),
                ),
                param("showPages", "Show the pages it is about", SWITCH).or("false"),
                param("noneFoundMessage", "Text when there is nobody", Is::Text),
            ],
        ),
        about(
            "profile",
            "User profile",
            true,
            &[param("user", "Person", Is::People).required()],
        ),
        about(
            "profile-picture",
            "Profile picture",
            true,
            &[param("User", "Person", Is::People).required()],
        ),
        about(
            "spaces",
            "Spaces list",
            false,
            &[
                param(
                    "",
                    "Which spaces",
                    Is::Choice(&[
                        ("all", "All"),
                        ("category", "By category"),
                        ("favorite", "Starred"),
                        ("new", "New ones"),
                    ]),
                )
                .or("all"),
                WIDTH,
            ],
        ),
        about("space-details", "Space details", false, &[WIDTH]),
    ],
    work_out,
};

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    match &*it.key {
        "contributors" => contributors(&on),
        "profile" => person(&on, "user", "Profile"),
        "profile-picture" => person(&on, "User", "Profile picture"),
        "spaces" => spaces(&on),
        _ => space(&on),
    }
}

fn person(on: &On, param: &str, name: &str) -> Result<Out, StoreError> {
    let Some(id) = on.params.chosen(param) else {
        return Ok(Out::Problem("Choose a person for this macro.".into()));
    };
    Ok(match on.person(Some(id))? {
        Some(who) if who.name.is_some() => Out::People(People {
            name: name.into(),
            people: vec![Someone {
                who,
                count: None,
                at: None,
            }],
            in_line: true,
            of: Vec::new(),
        }),
        // Never seen here. That says nothing about whether they exist.
        _ => Out::Ask,
    })
}

/// The copy only knows who made a page and who changed it last. So everyone who wrote on it is known
/// until its second version, and the rest is for Confluence.
fn contributors(on: &On) -> Result<Out, StoreError> {
    let params = on.params;
    let others = ["scope", "labels", "spaces", "contentType", "publishDate"];
    let only_wrote = parts(params.get("include")).eq(["authors"]);
    if !only_wrote || others.iter().any(|it| params.chosen(it).is_some()) {
        return Ok(Out::Ask);
    }
    let content = match params.chosen("page") {
        Some(title) => match on.page(title)? {
            Some(it) => it,
            None => return Ok(on.no_page(title)),
        },
        None => match on.around.here()? {
            Some(it) => it.clone(),
            None => return Ok(Out::Ask),
        },
    };
    let first = content.made_by.as_deref().zip(content.made);
    let last = content.version.zip(content.changed_by.as_deref());
    let (Some((maker, made)), Some((version, changer))) = (first, last) else {
        return Ok(Out::Ask);
    };
    let wrote = match version.number {
        1 => vec![(maker, 1, version.at)],
        2 if maker == changer => vec![(maker, 2, version.at)],
        2 => vec![(maker, 1, made), (changer, 1, version.at)],
        _ => return Ok(Out::Ask),
    };
    let mut people = Vec::new();
    for (id, count, at) in wrote {
        people.extend(on.person(Some(id))?.map(|who| Someone {
            who,
            count: Some(count),
            at: Some(at),
        }));
    }
    match params.get("order") {
        "name" => people.sort_by_cached_key(|it| fold(it.who.words())),
        "update" => people.sort_by_key(|it| Reverse(it.at)),
        _ => people.sort_by_key(|it| Reverse(it.count)),
    }
    if params.is_on("reverse") && params.chosen("order").is_some() {
        people.reverse();
    }
    people.truncate(params.number("limit").unwrap_or(usize::MAX));
    for it in &mut people {
        it.count = it.count.filter(|_| params.is_on("showCount"));
        it.at = it.at.filter(|_| params.is_on("showLastTime"));
    }
    let of = params.is_on("showPages").then(|| {
        let address = on.address(&content);
        (content.title, address)
    });
    Ok(Out::People(People {
        name: "Contributors".into(),
        people,
        in_line: params.get("mode") != "list",
        of: of.into_iter().collect(),
    }))
}

fn address(on: &On, space: &Space) -> String {
    format!("{}/wiki/spaces/{}/overview", on.around.site, space.key)
}

/// Archived ones too, as in Confluence.
fn spaces(on: &On) -> Result<Out, StoreError> {
    let which = on.params.get("");
    // The copy doesn't know when a space was made.
    if which == "new" {
        return Ok(Out::Ask);
    }
    let mut all = on.around.store.spaces()?;
    let mut is_whole = on.is_whole();
    let mut columns = vec!["Name", "Description"];
    let empty = match which {
        "favorite" => {
            is_whole &= all.iter().all(|it| it.starred.is_some());
            all.retain(|it| it.starred == Some(true));
            "You haven't starred a space."
        }
        "category" => {
            is_whole &= all.iter().all(|it| it.categories.is_some());
            all.retain(|it| it.categories.as_ref().is_some_and(|it| !it.is_empty()));
            columns.push("Categories");
            "No space has a category."
        }
        _ => "There are no spaces.",
    };
    all.sort_by_cached_key(|it| fold(&it.name));
    if which == "category" {
        all.sort_by_cached_key(|it| it.categories.as_ref().map(|it| it.join(", ")));
    }
    let words = |it: &str| {
        Cell::Text(
            (!it.is_empty())
                .then(|| paragraph(it))
                .into_iter()
                .collect(),
        )
    };
    let rows = all.iter().map(|it| {
        let mut cells = vec![Cell::Title(it.name.clone()), words(it.description.trim())];
        if which == "category" {
            let all = it.categories.as_ref().map(|it| it.join(", "));
            cells.push(words(&all.unwrap_or_default()));
        }
        TableRow {
            id: it.id,
            address: address(on, it),
            cells,
        }
    });
    Ok(Out::Table(Table {
        name: "Spaces".into(),
        rows: rows.collect(),
        columns: columns.into_iter().map(String::from).collect(),
        page: 30,
        more: false,
        search: Filters::default(),
        files: None,
        gaps: (!is_whole).then_some(COPYING),
        empty,
    }))
}

fn space(on: &On) -> Result<Out, StoreError> {
    let space = on.here.map(|id| on.around.store.space(id)).transpose()?;
    let Some(space) = space.flatten() else {
        return Ok(Out::Ask);
    };
    let home = space.home.and_then(|id| on.site.get(id));
    let home = home.map(|it| linked(&it.title, &on.address(it)));
    let categories = space.categories.as_ref().map(|it| it.join(", "));
    let words = |it: &str| (!it.trim().is_empty()).then(|| text(it.trim()));
    let rows = [
        ("Name", Some(linked(&space.name, &address(on, &space)))),
        ("Key", words(&space.key)),
        ("Overview", home),
        ("Categories", categories.as_deref().and_then(words)),
        ("Description", words(&space.description)),
    ];
    let rows = rows.into_iter().filter_map(|(name, value)| {
        let cell = |header, it| BlockCell {
            header,
            columns: 1,
            rows: 1,
            colour: None,
            blocks: vec![Block::paragraph(vec![it])],
        };
        Some(vec![cell(true, text(name)), cell(false, value?)])
    });
    let table = Block::Table {
        rows: rows.collect(),
        numbered: false,
        widths: Vec::new(),
        id: None,
        look: Look::default(),
    };
    let more = "Who made the space and who manages it is in its settings.";
    Ok(Out::Doc(vec![table, paragraph(more)]))
}
