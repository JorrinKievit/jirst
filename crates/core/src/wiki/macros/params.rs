//! Reads what someone chose for a macro.

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};

use super::{About, site::Site};
use crate::{
    adf::Macro,
    search::fold,
    wiki::{Content, Kind, Space},
};

/// The choices of one macro, with the names and defaults that [`About`] has.
pub struct Params<'a> {
    it: &'a Macro,
    about: &'static About,
}

impl<'a> Params<'a> {
    pub fn new(it: &'a Macro, about: &'static About) -> Params<'a> {
        Params { it, about }
    }

    /// What someone chose, also under an older name. Empty counts as nothing, because Confluence
    /// stores an empty field like that.
    pub fn chosen(&self, name: &str) -> Option<&'a str> {
        let known = self.about.params.iter().find(|it| it.name == name);
        let old = known.map_or(&[][..], |it| it.old);
        let mut names = [name].into_iter().chain(old.iter().copied());
        names.find_map(|name| {
            let value = self.it.params.get(name)?.trim();
            (!value.is_empty()).then_some(value)
        })
    }

    /// The same, or what Confluence does without it.
    pub fn get(&self, name: &str) -> &'a str {
        let known = self.about.params.iter().find(|it| it.name == name);
        let default = known.map_or("", |it| it.default);
        self.chosen(name).unwrap_or(default)
    }

    pub(super) fn is_on(&self, name: &str) -> bool {
        self.get(name).eq_ignore_ascii_case("true")
    }

    /// 0 and what isn't a number count as nothing.
    pub(super) fn number(&self, name: &str) -> Option<usize> {
        let number = |text: &str| text.trim().parse().ok().filter(|it| *it > 0);
        let chosen = self.chosen(name).and_then(number);
        chosen.or_else(|| number(self.get(name)))
    }
}

/// The parts of a list with commas or spaces.
pub(super) fn parts(text: &str) -> impl Iterator<Item = &str> {
    let parts = text.split(|c: char| c == ',' || c.is_whitespace());
    parts.filter(|it| !it.is_empty())
}

/// Which labels content has to have.
#[derive(Default)]
pub(super) struct Labels {
    /// At least one of these.
    any: Vec<String>,
    /// All of these: `+vat`.
    all: Vec<String>,
    /// None of these: `-vat`.
    not: Vec<String>,
    /// One that isn't in the copy, such as `my:own`.
    pub strange: bool,
}

impl Labels {
    pub fn read(text: &str, all: bool) -> Labels {
        let mut labels = Labels::default();
        for part in parts(text) {
            let (to, name) = match (part.strip_prefix('-'), part.strip_prefix('+')) {
                (Some(name), _) => (&mut labels.not, name),
                (_, Some(name)) => (&mut labels.all, name),
                _ if all => (&mut labels.all, part),
                _ => (&mut labels.any, part),
            };
            to.push(label(name));
        }
        labels.check()
    }

    /// Any of these, where a `+` or a space is part of the name.
    pub fn any_of(text: &str) -> Labels {
        let names = text.split(',').map(str::trim).filter(|it| !it.is_empty());
        let labels = Labels {
            any: names.map(label).collect(),
            ..Labels::default()
        };
        labels.check()
    }

    fn check(mut self) -> Labels {
        let mut all = self.any.iter().chain(&self.all).chain(&self.not);
        self.strange = all.any(|it| it.contains(':'));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.any.is_empty() && self.all.is_empty() && self.not.is_empty()
    }

    /// `None` when the labels of this aren't known yet.
    pub fn fit(&self, content: &Content) -> Option<bool> {
        if self.is_empty() {
            return Some(true);
        }
        let own = &content.extras.as_ref()?.labels;
        let has = |it: &String| own.iter().any(|own| own.to_lowercase() == *it);
        let any = self.any.is_empty() || self.any.iter().any(has);
        Some(any && self.all.iter().all(has) && !self.not.iter().any(has))
    }

    /// Those of [`Labels::any_of`].
    pub fn names(&self) -> &[String] {
        &self.any
    }

    pub fn words(&self) -> String {
        let not = self.not.iter().map(|it| format!("not {it}"));
        let all: Vec<_> = self.any.iter().chain(&self.all).cloned().collect();
        all.into_iter().chain(not).collect::<Vec<_>>().join(", ")
    }
}

fn label(name: &str) -> String {
    let name = name.to_lowercase();
    name.strip_prefix("global:").unwrap_or(&name).into()
}

/// The ids of the spaces that someone chose, such as `@self`, `-KEY` or `+KEY`. `here` is the space
/// of the page.
///
/// Confluence shows everything when it doesn't know a key. This shows nothing for that key.
pub(super) fn spaces(text: &str, all: &[Space], here: Option<u64>) -> HashSet<u64> {
    let named = |name: &str| -> HashSet<u64> {
        let fits = |space: &&Space| match &*name.to_lowercase() {
            "@self" => Some(space.id) == here,
            "@personal" => space.personal,
            "@global" => !space.personal,
            "@favorite" | "@favourite" => space.starred == Some(true),
            "@all" | "*" | "all" => true,
            key => space.key.to_lowercase() == key,
        };
        all.iter().filter(fits).map(|it| it.id).collect()
    };
    let start = |sign: char| parts(text).filter_map(move |it| it.strip_prefix(sign));
    let plain: Vec<&str> = parts(text)
        .filter(|it| !it.starts_with(['+', '-']))
        .collect();
    let mut found: Option<HashSet<u64>> = None;
    // Content is in one space only, so two of these leave nothing.
    for name in start('+') {
        let these = named(name);
        found = Some(match found {
            Some(found) => found.intersection(&these).copied().collect(),
            None => these,
        });
    }
    let mut found = found.unwrap_or_else(|| match plain.is_empty() {
        true => named("@all"),
        false => plain.iter().flat_map(|it| named(it)).collect(),
    });
    for name in start('-') {
        let these = named(name);
        found.retain(|it| !these.contains(it));
    }
    found
}

/// The moment that is this long ago, such as `3d` or `2h 30m`. A number alone is minutes. `None`
/// when it isn't a time.
pub(super) fn since(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let mut total = 0_i64;
    for part in text.split_whitespace() {
        let digits = part.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let minutes = match &*part[digits.len()..].to_ascii_lowercase() {
            "" | "m" => 1,
            "h" => 60,
            "d" => 24 * 60,
            "w" => 7 * 24 * 60,
            _ => return None,
        };
        let count: u32 = digits.parse().ok()?;
        total = total.checked_add(i64::from(count).checked_mul(minutes)?)?;
    }
    now.checked_sub_signed(TimeDelta::try_minutes(total)?)
}

/// The kinds that a list of types has. Comments and files aren't content of their own.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Kinds {
    pub content: Vec<Kind>,
    pub comments: bool,
    pub files: bool,
}

impl Kinds {
    /// `page, comment`, or everything without the ones with a `-`.
    pub fn read(text: &str) -> Kinds {
        let is_without = |it: &str| it.starts_with('-');
        let only_without = parts(text).all(is_without);
        let mut kinds = Kinds::default();
        if only_without {
            kinds = Kinds {
                content: Kind::ALL.to_vec(),
                comments: true,
                files: true,
            };
        }
        for part in parts(text) {
            let (with, name) = match part.strip_prefix('-') {
                Some(name) => (false, name),
                None => (true, part),
            };
            let kind = match &*name.to_lowercase() {
                "page" | "pages" => Kind::Page,
                "blogpost" | "blog" | "news" | "blogposts" => Kind::Blog,
                "folder" => Kind::Folder,
                "whiteboard" => Kind::Whiteboard,
                "database" => Kind::Database,
                "embed" => Kind::Link,
                "slide" => Kind::Slides,
                "comment" | "comments" => {
                    kinds.comments = with;
                    continue;
                }
                "attachment" | "attachments" => {
                    kinds.files = with;
                    continue;
                }
                // Such as the descriptions of people, which aren't in the copy.
                _ => continue,
            };
            kinds.content.retain(|it| *it != kind);
            if with {
                kinds.content.push(kind);
            }
        }
        kinds
    }
}

/// The page with this title in the space `here`, or in another one for `KEY:Title`. Capitals don't
/// matter.
pub(super) fn page<'a>(text: &str, site: &'a Site, here: Option<u64>) -> Option<&'a Content> {
    let in_space = |title: &str, space: u64| {
        let title = fold(title.trim());
        let mut all = site.all.iter();
        all.find(|it| it.kind == Kind::Page && it.space == space && fold(&it.title) == title)
    };
    // A title can have a colon in it too.
    let own = here.and_then(|here| in_space(text, here));
    own.or_else(|| {
        let (key, title) = text.split_once(':')?;
        let key = key.trim();
        let mut spaces = site.spaces.iter();
        let space = spaces.find(|it| it.key.eq_ignore_ascii_case(key))?;
        in_space(title, space.id)
    })
}
