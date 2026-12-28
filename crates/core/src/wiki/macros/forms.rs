//! Putting a macro in a page and changing what someone chose for it.
//!
//! What the form of Confluence writes for the same choices is recorded in `macros/forms.json`.

use serde_json::{Map, Value, json};

use super::{
    About, CORE, Group, Param, ParamKind as Is,
    conditions::{self, CURRENT_SPACE},
    files::WIDGET,
    known, param,
    params::since,
    tasks::{DECISIONS, TASKS, day},
};
use crate::adf::Macro;
use crate::wiki::links::named;

/// A macro that can still be put in a page.
#[derive(Clone, Copy)]
pub struct Offer {
    pub about: &'static About,
    /// What it does, in one line.
    pub does: &'static str,
    /// It goes around text.
    pub has_body: bool,
}

/// What it does, the version of its parameters, and whether it has text in it.
///
/// Confluence takes parameters without a version for those of long ago and changes them: a "Filter
/// by label" became a block that nobody can edit.
const OFFERS: &[(&str, &str, &str, bool)] = &[
    ("toc", "The headings of this page as links", "1", false),
    ("toc-zone", "The headings of only the text in it", "1", true),
    ("anchor", "A place that a link can go to", "1", false),
    (
        "children",
        "The pages below this or another one",
        "2",
        false,
    ),
    ("pagetree", "The pages of a space as a tree", "1", false),
    (
        "contentbylabel",
        "Pages by label, space, person and more",
        "3",
        false,
    ),
    (
        "content-report-table",
        "A table of pages with a label",
        "1",
        false,
    ),
    ("blog-posts", "Blog posts, new ones first", "1", false),
    (
        "recently-updated",
        "What changed last in a space",
        "1",
        false,
    ),
    (
        "livesearch",
        "A search box that finds while you type",
        "1",
        false,
    ),
    (
        "pagetreesearch",
        "A search box for what is below one page",
        "1",
        false,
    ),
    (JIRA_LIST, "A list of work items in Jira", "1", false),
    ("jirachart", "A chart of work items in Jira", "1", false),
    ("excerpt", "A part that other pages can show", "1", true),
    ("details", "A table that a report can collect", "1", true),
    ("include", "The whole text of another page", "1", false),
    ("excerpt-include", "An excerpt of another page", "1", false),
    (
        "detailssummary",
        "A table of the content properties of pages",
        "2",
        false,
    ),
    (
        TASKS,
        "Action items of spaces and pages, to tick",
        "1",
        false,
    ),
    (DECISIONS, "The decisions on pages", "1", false),
    ("contributors", "Who worked on a page", "1", false),
    (
        "contributors-summary",
        "How much each person did, as a table",
        "1",
        false,
    ),
    ("change-history", "The versions of this page", "1", false),
    ("profile", "A person with their name", "1", false),
    ("profile-picture", "The picture of a person", "1", false),
    ("userlister", "The people in a group", "1", false),
    ("listlabels", "The labels of a space", "1", false),
    (
        "popular-labels",
        "The labels that are used most",
        "1",
        false,
    ),
    (
        "related-labels",
        "Labels that go together with those of this page",
        "1",
        false,
    ),
    (
        "widget",
        "Shows a video or a post of another site",
        "1",
        false,
    ),
    ("iframe", "Shows a web page in this one", "1", false),
    ("attachments", "The files of a page as a table", "1", false),
];

/// These have a form, but Jirst has Confluence work them out.
const MORE: &[About] = &[
    About {
        key: "contributors-summary",
        name: "Contributors summary",
        group: Group::Content,
        params: &[
            param("page", "Page", Is::Page),
            param(
                "groupby",
                "A row for each",
                Is::Choice(&[("contributors", "Person"), ("pages", "Page")]),
            )
            .or("contributors"),
            param(
                "columns",
                "Columns",
                Is::Several(&[
                    ("edits", "Edits"),
                    ("comments", "Comments"),
                    ("labels", "Labels"),
                    ("watches", "Watches"),
                    ("lastupdate", "Last contribution"),
                ]),
            )
            .or("edits,comments,labels"),
            param(
                "order",
                "Sort by",
                Is::Choice(&[
                    ("edits", "Edits"),
                    ("name", "Name"),
                    ("editTime", "Last edit"),
                    ("update", "Last contribution"),
                ]),
            )
            .or("edits"),
            param("reverse", "Reverse order", Is::Switch).or("false"),
            param("limit", "Maximum number of rows", Is::Number { most: None }),
            param("showAnonymous", "Show anonymous contributions", Is::Switch).or("false"),
            param("showZeroCounts", "Show rows with nothing", Is::Switch).or("false"),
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
        ],
        can_insert: true,
    },
    About {
        key: "change-history",
        name: "Change history",
        group: Group::Content,
        params: &[],
        can_insert: true,
    },
    About {
        key: "userlister",
        name: "User list",
        group: Group::Content,
        params: &[param("groups", "Groups, or * for all", Is::Text).required()],
        can_insert: true,
    },
];

const BY_LABEL: &str = "contentbylabel";
const REPORT: &str = "detailssummary";
/// These find their content with CQL.
const WITH_QUERY: [&str; 3] = [BY_LABEL, REPORT, DECISIONS];
const JIRA_LIST: &str = "jira";
const JIRA_CHART: &str = "jirachart";
/// The spaces and pages of a task report together, as `space:HR,page:12`.
const PLACES: &str = "spaceAndPage";

/// What Jirst knows about one of Confluence's own macros.
pub fn about(key: &str) -> Option<&'static About> {
    known().chain(MORE).find(|it| it.key == key)
}

/// The same for one in a page. An app can have a macro with the same key.
pub fn about_of(it: &Macro) -> Option<&'static About> {
    about(&it.key).filter(|_| it.app == CORE)
}

/// Every macro that can still be put in a page.
pub fn offers() -> impl Iterator<Item = Offer> {
    OFFERS.iter().filter_map(|(key, does, _, has_body)| {
        let about = about(key).filter(|it| it.can_insert)?;
        Some(Offer {
            about,
            does,
            has_body: *has_body,
        })
    })
}

/// The attributes of a new macro, as they are in a page.
pub fn attrs(about: &About, chosen: &[(&str, &str)]) -> Value {
    let version = OFFERS.iter().find(|it| it.0 == about.key);
    let version = version.map_or("1", |it| it.2);
    let params = chosen
        .iter()
        .map(|(name, value)| (name.to_string(), json!({"value": value})));
    let mut params: Map<_, _> = params.collect();
    if about.key == JIRA_CHART {
        params.entry("chartType").or_insert(json!({"value": "pie"}));
        params
            .entry("statType")
            .or_insert(json!({"value": "statuses"}));
        // It names the site of Jira, and without a name it has no work items.
        params.insert("server".into(), json!({"value": "System Jira"}));
    }
    if about.key == JIRA_LIST {
        params.insert("server".into(), json!({"value": "System Jira"}));
    }
    // Without a choice, a task report is about the whole site.
    if about.key == TASKS && !params.contains_key("pages") {
        params
            .entry("spaces")
            .or_insert(json!({"value": CURRENT_SPACE}));
    }
    if about.key == DECISIONS {
        let here = format!("space = {CURRENT_SPACE}");
        params.entry("cql").or_insert(json!({"value": here}));
    }
    let mut params = Value::Object(params);
    if about.key == TASKS {
        name_places(&mut params);
    }
    json!({
        "extensionType": CORE,
        "extensionKey": about.key,
        "layout": "default",
        "parameters": {
            "macroParams": params,
            "macroMetadata": {
                "schemaVersion": {"value": version},
                "title": about.name,
            },
        },
    })
}

/// The form of Confluence reads the spaces and pages of a task report from one other choice.
fn name_places(params: &mut Value) {
    let mut all = Vec::new();
    for (name, kind) in [("spaces", "space"), ("pages", "page")] {
        let chosen = params[name]["value"].as_str().unwrap_or_default();
        let chosen = chosen.split(',').map(str::trim);
        let chosen = chosen.filter(|it| !it.is_empty());
        all.extend(chosen.map(|it| format!("{kind}:{it}")));
    }
    match (all.is_empty(), params.as_object_mut()) {
        (true, Some(params)) => _ = params.remove(PLACES),
        _ => params[PLACES] = json!({"value": all.join(",")}),
    }
}

/// What someone chose for one macro, to look at and to change. What the form doesn't know stays.
#[derive(Clone)]
pub struct Settings {
    pub about: &'static About,
    parameters: Value,
    /// Of Jira: it was about one work item, or only how many there are, when the form opened.
    is_one_item: bool,
    is_count: bool,
}

impl Settings {
    /// `None` for a macro of an app, and for one that Jirst doesn't know.
    pub fn of(it: &Macro) -> Option<Settings> {
        let about = about_of(it)?;
        let mut it = Settings {
            about,
            parameters: it.params.raw.clone(),
            is_one_item: false,
            is_count: false,
        };
        if about.key == JIRA_LIST {
            // Without its key it is one too, see `set`.
            let has_key = it.parameters["macroParams"].get("key").is_some();
            it.is_one_item =
                it.stored("key").is_some() || has_key && it.stored("jqlQuery").is_none();
            it.is_count = !it.is_one_item && it.stored("count").is_some();
        }
        // A form without what it can't say would throw that away.
        it.query()?;
        Some(it)
    }

    /// In the order of the form: what has to be filled in comes first.
    pub fn params(&self) -> Vec<&'static Param> {
        let mut all: Vec<_> = self.about.params.iter().collect();
        if self.about.key == JIRA_CHART {
            all.retain(|it| self.is_for_chart(it.name));
        }
        if self.about.key == JIRA_LIST {
            all.retain(|it| self.is_for_list(it.name));
        }
        all.sort_by_key(|it| !it.required);
        all
    }

    /// One work item, a number and a list are the same macro. Confluence puts the first two in a line
    /// of text, so it stays what it was, also while someone types another key.
    fn is_for_list(&self, name: &str) -> bool {
        match name {
            "key" | "showSummary" => self.is_one_item,
            "count" => self.is_count,
            "jqlQuery" | "columns" | "maximumIssues" => !self.is_one_item,
            _ => false,
        }
    }

    /// Each kind of chart has choices of its own.
    fn is_for_chart(&self, name: &str) -> bool {
        let kind = match self.stored("chartType") {
            Some("twodimensional") => "twodimensional",
            Some("createdvsresolved") => "createdvsresolved",
            _ => "pie",
        };
        match name {
            "statType" => kind == "pie",
            "xstattype" | "ystattype" | "numberToShow" => kind == "twodimensional",
            "periodName"
            | "daysprevious"
            | "isCumulative"
            | "showUnresolvedTrend"
            | "versionLabel" => kind == "createdvsresolved",
            // There is one Jira on a site.
            name => name != "server",
        }
    }

    /// As it goes in the page.
    pub fn parameters(&self) -> &Value {
        &self.parameters
    }

    fn stored(&self, name: &str) -> Option<&str> {
        let value = self.parameters["macroParams"][name]["value"].as_str()?;
        Some(value.trim()).filter(|it| !it.is_empty())
    }

    /// What someone chose, also under an older name. Empty when Confluence decides, which it stores
    /// as 0 for a number.
    pub fn get(&self, param: &Param) -> &str {
        let is_none = |it: &&str| matches!(param.kind, Is::Number { .. }) && *it == "0";
        let mut names = [param.name].into_iter().chain(param.old.iter().copied());
        let found = names.find_map(|name| self.stored(name).filter(|it| !is_none(it)));
        found.unwrap_or_default()
    }

    /// The query of [`WITH_QUERY`], also when it is one from before there was CQL. `None` when
    /// CQL can't say the same.
    pub fn query(&self) -> Option<String> {
        if !WITH_QUERY.contains(&self.about.key) {
            return Some(String::new());
        }
        match self.stored("cql") {
            Some(cql) => Some(cql.into()),
            None => conditions::from_old(|name| self.stored(name)),
        }
    }

    /// What it is, also when nobody chose it.
    pub fn value(&self, param: &Param) -> &str {
        match self.get(param) {
            "" => param.default,
            chosen => chosen,
        }
    }

    /// Chooses this. Empty, or what Confluence does anyway, takes it out.
    pub fn set(&mut self, param: &Param, value: &str) {
        let value = value.trim();
        if !self.parameters["macroParams"].is_object() {
            if !self.parameters.is_object() {
                self.parameters = json!({});
            }
            self.parameters["macroParams"] = json!({});
        }
        let Some(all) = self.parameters["macroParams"].as_object_mut() else {
            return;
        };
        for old in param
            .old
            .iter()
            .chain(goes_with(self.about.key, param.name))
        {
            all.remove(*old);
        }
        if self.is_one_item && param.name == "key" {
            // Without it this would be a list the next time that the form opens.
            all.insert(param.name.into(), json!({"value": value}));
            return;
        }
        match value.is_empty() || value == param.default {
            true => _ = all.remove(param.name),
            false => _ = all.insert(param.name.into(), json!({"value": value})),
        }
        if self.about.key == JIRA_CHART {
            self.name_defaults();
        }
        if self.about.key == TASKS && matches!(param.name, "spaces" | "pages") {
            name_places(&mut self.parameters["macroParams"]);
        }
    }

    /// Confluence draws no chart of Jira that leaves out what it is about, also when that is the
    /// default.
    fn name_defaults(&mut self) {
        for param in self.params() {
            let is_open = matches!(param.kind, Is::Choice(_)) && self.get(param).is_empty();
            if is_open && !param.default.is_empty() {
                self.parameters["macroParams"][param.name] = json!({"value": param.default});
            }
        }
    }

    /// The first one that has to be filled in.
    pub fn missing(&self) -> Option<&'static Param> {
        let mut all = self.about.params.iter();
        all.find(|it| match it.kind {
            Is::Cql => it.required && self.query().is_none_or(|it| it.is_empty()),
            // One of the two is enough.
            Is::SpaceKeys if self.stored("pages").is_some() => false,
            _ if self.is_one_item => it.name == "key" && self.value(it).is_empty(),
            _ => it.required && self.value(it).is_empty(),
        })
    }

    /// Whether an include shows the page that it is on, which Confluence refuses to draw. An excerpt
    /// of the page itself is fine. `here`
    /// are the key of its space and its title.
    pub fn shows_itself(&self, here: (&str, &str)) -> bool {
        if self.about.key != "include" {
            return false;
        }
        let page = named(self.stored("").unwrap_or_default());
        let is_title = |it: &str| it.trim().to_lowercase() == here.1.trim().to_lowercase();
        let in_space = page.split_once(':');
        is_title(&page)
            || in_space.is_some_and(|(key, title)| {
                key.trim().eq_ignore_ascii_case(here.0) && is_title(title)
            })
    }
}

/// What Confluence stores twice, or worked out from this one. An old value would win from the new
/// choice.
fn goes_with(key: &str, name: &str) -> &'static [&'static str] {
    match (key, name) {
        ("children", "all") => &["depth", "allChildren"],
        ("children", "depth") => &["all", "allChildren"],
        ("children", "first") => &["allChildren"],
        ("children", "sort" | "reverse") => &["sortAndReverse"],
        (BY_LABEL, "max") => &["maxCheckbox"],
        (BY_LABEL | REPORT, "cql") => conditions::OLD,
        ("recently-updated", "max") => &["maxToggle"],
        ("jira", "columns") => &["columnIds"],
        ("anchor", "") => &["legacyAnchorId"],
        // The id of the page that the title was about.
        ("include" | "excerpt-include", "") => &["_referencedContentId"],
        (WIDGET, "url") => &["overlay", "_template"],
        _ => &[],
    }
}

/// What is wrong with this, for someone who types it.
pub fn problem(param: &Param, value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    match param.kind {
        Is::Number { most } => match (value.parse::<u64>(), most) {
            (Ok(0) | Err(_), _) => Some("Use a whole number above 0".into()),
            (Ok(it), Some(most)) if it > most => Some(format!("At most {most}")),
            _ => None,
        },
        Is::Period => {
            let is_time = since(value, chrono::Utc::now()).is_some();
            (!is_time).then(|| "Use a time like 3d or 2h 30m".into())
        }
        Is::Day => (day(value).is_none()).then(|| "Use a day like 31-12-2026".into()),
        _ => None,
    }
}

/// The sites whose videos and posts a page can show, with a name for each.
const SITES: [(&str, &str); 6] = [
    ("youtube.com", "YouTube"),
    ("youtu.be", "YouTube"),
    ("vimeo.com", "Vimeo"),
    ("flickr.com", "Flickr"),
    ("twitter.com", "X"),
    ("x.com", "X"),
];

/// The site of an address that a widget can show, such as one video. `None` for all others.
pub fn site_of_widget(url: &str) -> Option<&'static str> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    let host = ["www.", "m.", "mobile."]
        .iter()
        .find_map(|it| host.strip_prefix(it))
        .unwrap_or(host);
    let (_, name) = SITES.iter().find(|it| it.0 == host)?;
    let mut path = url.path().split('/').filter(|it| !it.is_empty());
    let (first, second, third) = (path.next(), path.next(), path.next());
    let is_number = |it: &str| it.bytes().all(|it| it.is_ascii_digit());
    // What it makes starts at the beginning, so Confluence leaves this a link.
    if url.query_pairs().any(|it| it.0 == "t" || it.0 == "start") {
        return None;
    }
    let has = |name: &str| url.query_pairs().any(|it| it.0 == name && !it.1.is_empty());
    let is_one = match host {
        "youtube.com" => {
            first == Some("watch") && has("v")
                || matches!(first, Some("shorts" | "embed" | "live")) && second.is_some()
        }
        "youtu.be" => first.is_some(),
        "vimeo.com" => first.is_some_and(is_number),
        "flickr.com" => first == Some("photos") && (third.is_some() || second == Some("tags")),
        _ => second == Some("status") && third.is_some_and(is_number),
    };
    is_one.then_some(*name)
}

/// A widget with this address.
pub fn widget(url: &str) -> Option<Value> {
    Some(attrs(about(WIDGET)?, &[("url", url)]))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde::Deserialize;

    use super::*;
    use crate::{
        adf,
        editor::{Act, Editor, NewBlock, Node, Spot},
        query::{Control, Test},
    };

    /// What someone chose in the form of Confluence, and what it wrote.
    #[derive(Deserialize)]
    struct Recorded {
        r#macro: String,
        choices: Map<String, Value>,
        wrote: Map<String, Value>,
    }

    fn new(key: &str) -> Settings {
        let attrs = attrs(about(key).unwrap(), &[]);
        Settings::of(&Macro::of(&attrs)).unwrap()
    }

    fn param_of(it: &Settings, name: &str) -> &'static Param {
        let mut all = it.about.params.iter();
        let found = all.find(|it| it.name == name);
        found.unwrap_or_else(|| panic!("{} has no {name:?}", it.about.key))
    }

    fn text_of(it: &Settings) -> Map<String, Value> {
        let all = it.parameters()["macroParams"].as_object().unwrap().iter();
        all.map(|(name, it)| (name.clone(), it["value"].clone()))
            .collect()
    }

    #[test]
    fn writes_what_confluence_writes() {
        let all: Vec<Recorded> = serde_json::from_str(include_str!("forms.json")).unwrap();
        for it in &all {
            let mut form = new(&it.r#macro);
            for (name, value) in &it.choices {
                form.set(param_of(&form, name), value.as_str().unwrap());
            }
            // It stores what someone could have chosen but didn't, and how the form itself looks.
            let only_chosen = |all: Map<String, Value>| -> Map<String, Value> {
                let of_form = ["maxToggle", "maxCheckbox", "sortAndReverse", "allChildren"];
                let says_more = |(name, value): &(String, Value)| {
                    let param = form.about.params.iter().find(|it| it.name == name);
                    let is_number = param.is_some_and(|it| matches!(it.kind, Is::Number { .. }));
                    let is_none = value == "" || is_number && value == "0";
                    let is_usual = param.is_some_and(|it| value == it.default);
                    !of_form.contains(&&**name) && !is_none && !is_usual
                };
                all.into_iter().filter(says_more).collect()
            };
            assert_eq!(
                only_chosen(text_of(&form)),
                only_chosen(it.wrote.clone()),
                "{}",
                it.r#macro
            );
        }
        // The form of a chart of Jira couldn't be recorded, and those of C50 and C55 weren't. The test site
        // kept their settings as they were sent.
        let mut not_recorded: Vec<_> = offers()
            .map(|it| it.about.key)
            .filter(|key| !all.iter().any(|it| it.r#macro == *key))
            .collect();
        not_recorded.sort();
        assert_eq!(
            not_recorded,
            [
                "attachments",
                "change-history",
                "contributors",
                "contributors-summary",
                "decisionreport",
                "detailssummary",
                "excerpt-include",
                "iframe",
                "include",
                "jira",
                "jirachart",
                "listlabels",
                "popular-labels",
                "profile",
                "profile-picture",
                "related-labels",
                "tasks-report-macro",
                "userlister",
            ]
        );
    }

    /// Nothing that Confluence wrote itself is wrong, so its own macros can be changed and saved.
    #[test]
    fn what_confluence_wrote_is_right() {
        let all: Vec<Recorded> = serde_json::from_str(include_str!("forms.json")).unwrap();
        for it in all {
            let mut form = new(&it.r#macro);
            for (name, value) in &it.wrote {
                form.parameters["macroParams"][name] = json!({"value": value});
            }
            for param in form.about.params {
                let value = form.get(param);
                assert_eq!(problem(param, value), None, "{} {}", it.r#macro, param.name);
            }
        }
    }

    #[test]
    fn labels_from_before_cql() {
        let old = |params: Value| {
            let mut attrs = attrs(about(BY_LABEL).unwrap(), &[]);
            attrs["parameters"]["macroParams"] = params;
            Settings::of(&Macro::of(&attrs))
        };
        let form = old(
            json!({"labels": {"value": "vat, tax"}, "spaces": {"value": "HR,@self"},
            "type": {"value": "page"}, "author": {"value": "70121:kim"}}),
        );
        let mut form = form.unwrap();
        let cql = "label in (\"vat\",\"tax\") and space in (\"HR\",currentSpace()) \
            and type = \"page\" and creator = \"70121:kim\"";
        assert_eq!(form.query().unwrap(), cql);
        assert!(conditions::read(cql).is_some());
        assert!(form.missing().is_none());
        // A report has them too.
        let mut attrs = super::attrs(about(REPORT).unwrap(), &[]);
        attrs["parameters"]["macroParams"] = json!({"label": {"value": "vat"}});
        let mut report = Settings::of(&Macro::of(&attrs)).unwrap();
        assert_eq!(report.query().unwrap(), "label = \"vat\"");
        report.set(param_of(&report, "cql"), "label = \"tax\"");
        assert_eq!(text_of(&report).keys().collect::<Vec<_>>(), ["cql"]);
        // Nobody changed it, so it stays as it was.
        assert_eq!(form.get(param_of(&form, "cql")), "");
        form.set(param_of(&form, "cql"), cql);
        assert_eq!(text_of(&form).keys().collect::<Vec<_>>(), ["cql"]);
        let both = old(json!({"labels": {"value": "+vat -old"}}));
        let both = both.unwrap().query().unwrap();
        assert_eq!(both, "label = \"vat\" and label != \"old\"");
        // Nothing in CQL is about the spaces that someone starred.
        let starred = json!({"labels": {"value": "vat"}, "spaces": {"value": "@favourite"}});
        assert!(old(starred).is_none());
        assert_eq!(old(json!({})).unwrap().query().unwrap(), "");
    }

    /// Something to fill in that isn't what Confluence does anyway.
    fn sample(param: &Param) -> &'static str {
        let other = |all: &'static [(&str, &str)]| {
            let mut all = all.iter().map(|it| it.0);
            all.find(|it| *it != param.default).unwrap()
        };
        match param.kind {
            Is::Text | Is::Pattern | Is::Colour => "some words",
            Is::Labels => "vat,tax",
            Is::Number { .. } if param.default == "7" => "3",
            Is::Number { .. } => "7",
            Is::Switch if param.default == "true" => "false",
            Is::Switch => "true",
            Is::Choice(all) | Is::Several(all) => other(all),
            Is::Page => "HR:Leave",
            Is::Space => "HR",
            Is::Spaces => "HR,@self",
            Is::SpaceKeys => "HR,VAT",
            Is::Pages => "12,13",
            Is::Day => "31-12-2026",
            Is::People => "70121:kim",
            Is::Cql => "label = \"vat\"",
            Is::Period => "2h 30m",
        }
    }

    #[test]
    fn every_known_macro() {
        for about in known().chain(MORE) {
            let start = attrs(about, &[]);
            let mut form = Settings::of(&Macro::of(&start)).unwrap();
            let is_jira = [JIRA_CHART, JIRA_LIST].contains(&about.key);
            let is_open = |it: &&Param| !is_jira || it.name != "server";
            for param in about.params.iter().filter(is_open) {
                // A chart of Jira names its defaults.
                let is_named = about.key == JIRA_CHART && form.get(param) == param.default;
                let is_here = [TASKS, DECISIONS].contains(&about.key)
                    && form.get(param).ends_with(CURRENT_SPACE);
                assert!(form.get(param).is_empty() || is_named || is_here);
                let value = sample(param);
                assert_eq!(problem(param, value), None);
                form.set(param, value);
                assert_eq!(form.get(param), value, "{} {}", about.key, param.name);
            }
            assert!(form.missing().is_none());
            // Through the text of a page.
            let offer = offers().find(|it| it.about.key == about.key);
            let mut editor = Editor::new(None);
            let body = offer.is_some_and(|it| it.has_body);
            let new = NewBlock::Macro { attrs: start, body };
            editor.act(Act::InsertBlock(new), Instant::now());
            let at = |it: &Editor| {
                let is_macro = |node: &&Node| !matches!(node, Node::Text(_));
                it.nodes().iter().find(is_macro).unwrap().key()
            };
            let spot = Spot {
                text: at(&editor),
                at: 0,
            };
            let done = editor.set_macro(spot, form.parameters().clone(), true);
            assert_eq!(done, Ok(()));
            let doc = editor.document().unwrap();
            let node = doc["content"].as_array().unwrap().iter();
            let mut node = node.filter(|it| it["attrs"]["extensionKey"] == about.key);
            let node = node.next().unwrap();
            let again = Settings::of(&Macro::of(&node["attrs"])).unwrap();
            for param in about.params {
                assert_eq!(again.get(param), form.get(param));
            }
            // Putting it there and choosing is one step.
            assert!(editor.undo() && !editor.changed() && !editor.undo());
            // And everything out again.
            for param in about.params {
                form.set(param, "");
            }
            assert!(
                text_of(&form)
                    .keys()
                    .all(|it| it == "server" || about.key == JIRA_CHART)
            );
        }
        assert!(offers().all(|it| !it.does.is_empty() && it.about.can_insert));
        let missing = known().filter(|it| it.can_insert);
        let mut missing = missing.filter(|it| !OFFERS.iter().any(|offer| offer.0 == it.key));
        assert!(missing.next().is_none());
    }

    #[test]
    fn unknown_parameter_stays() {
        let raw = json!({"macroParams": {"maxResults": {"value": "3"}, "odd": {"value": "x"}},
            "macroMetadata": {"macroId": {"value": "id"}}, "more": 1});
        let it = Macro::of(&json!({"extensionType": CORE, "extensionKey": "blog-posts",
            "parameters": raw}));
        let mut form = Settings::of(&it).unwrap();
        let max = param_of(&form, "max");
        assert_eq!(form.get(max), "3");
        form.set(max, "4");
        let mut expected = raw;
        expected["macroParams"] = json!({"max": {"value": "4"}, "odd": {"value": "x"}});
        assert_eq!(*form.parameters(), expected);
        // Not one of an app that has the same name.
        let it = Macro::of(&json!({"extensionType": "an.app", "extensionKey": "toc"}));
        assert!(Settings::of(&it).is_none());
    }

    #[test]
    fn choices_of_a_chart() {
        let mut form = new("jirachart");
        let names = |it: &Settings| -> Vec<_> { it.params().iter().map(|it| it.name).collect() };
        assert_eq!(names(&form), ["jql", "chartType", "statType"]);
        form.set(param_of(&form, "chartType"), "twodimensional");
        assert_eq!(
            names(&form)[2..],
            ["xstattype", "ystattype", "numberToShow"]
        );
        // Without these Confluence says "The chart is not supported".
        assert_eq!(form.get(param_of(&form, "xstattype")), "statuses");
        assert_eq!(form.get(param_of(&form, "ystattype")), "assignees");
        form.set(param_of(&form, "chartType"), "createdvsresolved");
        assert_eq!(names(&form).len(), 7);
        form.set(param_of(&form, "chartType"), "pie");
        assert_eq!(form.get(param_of(&form, "chartType")), "pie");
    }

    #[test]
    fn list_of_work_items() {
        let names = |it: &Settings| -> Vec<_> { it.params().iter().map(|it| it.name).collect() };
        let mut form = new(JIRA_LIST);
        assert_eq!(names(&form), ["jqlQuery", "columns", "maximumIssues"]);
        assert_eq!(form.missing().unwrap().name, "jqlQuery");
        form.set(param_of(&form, "jqlQuery"), "project = HR");
        assert!(form.missing().is_none());
        assert_eq!(
            form.parameters()["macroParams"]["server"]["value"],
            "System Jira"
        );
        // One work item stays one.
        let one = attrs(about(JIRA_LIST).unwrap(), &[("key", "HR-1")]);
        let one = Settings::of(&Macro::of(&one)).unwrap();
        assert_eq!(names(&one), ["key", "showSummary"]);
        assert!(one.missing().is_none());
        // It stays one while someone types another key.
        let mut one = one;
        one.set(param_of(&one, "key"), "");
        assert_eq!(names(&one), ["key", "showSummary"]);
        assert_eq!(one.missing().unwrap().name, "key");
        // Also when the form opens again.
        let mut again = attrs(about(JIRA_LIST).unwrap(), &[]);
        again["parameters"] = one.parameters().clone();
        let again = Settings::of(&Macro::of(&again)).unwrap();
        assert_eq!(names(&again), ["key", "showSummary"]);
        one.set(param_of(&one, "key"), "HR-2");
        assert!(one.missing().is_none());
        let count = attrs(
            about(JIRA_LIST).unwrap(),
            &[("jqlQuery", "a"), ("count", "true")],
        );
        let mut count = Settings::of(&Macro::of(&count)).unwrap();
        count.set(param_of(&count, "count"), "false");
        assert!(names(&count).contains(&"count"));
    }

    #[test]
    fn old_choice_goes_with_the_new_one() {
        let mut form = new("children");
        form.parameters["macroParams"] = json!({"all": {"value": "true"},
            "allChildren": {"value": "true"}});
        form.set(param_of(&form, "depth"), "2");
        assert_eq!(text_of(&form), *json!({"depth": "2"}).as_object().unwrap());
        let mut form = new("widget");
        form.parameters["macroParams"] = json!({"url": {"value": "https://youtu.be/a"},
            "overlay": {"value": "youtube"}, "_template": {"value": "youtube.vm"}});
        form.set(param_of(&form, "url"), "https://vimeo.com/1");
        let url = json!({"url": "https://vimeo.com/1"});
        assert_eq!(text_of(&form), *url.as_object().unwrap());
    }

    #[test]
    fn include_yourself() {
        let here = ("HR", "Leave");
        for (page, is_it) in [
            ("Leave", true),
            ("hr:leave ", true),
            ("VAT:Leave", false),
            ("<ri:page ri:content-title=\"Leave\" />", true),
            ("Other", false),
            ("", false),
        ] {
            let mut form = new("include");
            form.set(param_of(&form, ""), page);
            assert_eq!(form.shows_itself(here), is_it, "{page}");
        }
        for (key, name) in [("children", "page"), ("excerpt-include", "")] {
            let mut form = new(key);
            form.set(param_of(&form, name), "Leave");
            assert!(!form.shows_itself(here));
        }
    }

    #[test]
    fn says_what_is_wrong() {
        let depth = param_of(&new("children"), "depth");
        assert_eq!(problem(depth, "10").unwrap(), "At most 9");
        assert!(problem(depth, "0").is_some() && problem(depth, "two").is_some());
        assert!(problem(depth, " 9 ").is_none() && problem(depth, "").is_none());
        let time = param_of(&new("blog-posts"), "time");
        assert!(problem(time, "3 days").is_some());
        let mut form = new("contentbylabel");
        assert_eq!(form.missing().unwrap().name, "cql");
        form.set(param_of(&form, "cql"), "label = \"a\"");
        assert!(form.missing().is_none());
        // Confluence does something without this one.
        assert!(new("blog-posts").missing().is_none());
    }

    #[test]
    fn conditions_and_back() {
        for text in [
            r#"label = "a""#,
            r#"label in ("a","b") and space = currentSpace() and type != "page""#,
            r#"title ~ "say \"x\"" and creator not in ("70121:kim",currentUser())"#,
            r#"created >= "2026-12-01" and created <= "2026-12-27" and ancestor = "12""#,
            r#"lastmodified >= now("-7d")"#,
            r#"lastmodified >= startOfWeek() and lastmodified <= endOfWeek()"#,
            "",
        ] {
            let all = conditions::read(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(conditions::write(&all), text);
        }
        // As Confluence stores it.
        let spaced = r#"label in ( "a" , "b" ) and space = "HR""#;
        let all = conditions::read(spaced).unwrap();
        assert_eq!(
            conditions::write(&all),
            r#"label in ("a","b") and space = "HR""#
        );
        for text in [
            r#"label = "a" or label = "b""#,
            r#"label = "a" order by title"#,
            r#"label = "a" and label = "b""#,
            r#"space in favouriteSpaces()"#,
            r#"title !~ "x""#,
            r#"created >= now()"#,
            "label =",
        ] {
            assert!(conditions::read(text).is_none(), "{text}");
        }
        // What nobody filled in isn't in it.
        let empty = |control| match control {
            Control::Text => Test::Contains(" ".into()),
            _ => Test::Any(Vec::new()),
        };
        let all = conditions::FIELDS
            .iter()
            .map(|it| crate::query::FieldFilter {
                field: it.0.into(),
                test: empty(it.2),
            });
        assert_eq!(conditions::write(&all.collect::<Vec<_>>()), "");
    }

    /// What was sent, and what came back.
    #[test]
    fn saving_is_no_change() {
        let page = |node: Value| json!({"type": "doc", "content": [node]});
        let node = |kind: &str, key: &str, params: Value| {
            json!({"type": kind, "attrs": {"extensionType": CORE, "extensionKey": key,
                "layout": "default", "parameters": {"macroParams": params}}})
        };
        let tree = json!({"root": {"value": "@home"}});
        let sent = page(node("extension", "pagetree", tree.clone()));
        let mut inline = node("inlineExtension", "pagetree", tree);
        inline["attrs"].as_object_mut().unwrap().remove("layout");
        let back = page(json!({"type": "paragraph", "content": [inline]}));
        let one = |cql: &str| {
            let cql = json!({"cql": {"value": cql}});
            page(node("extension", "contentbylabel", cql))
        };
        let widget = |params| page(node("extension", "widget", params));
        let url = json!({"value": "https://youtu.be/a"});
        let profile = json!({"user": {"value": "70121:kim"}});
        let profile = page(node("extension", "profile", profile));
        let mut drawn = profile.clone();
        drawn["content"][0]["attrs"]["parameters"]["macroOutput"] = json!("<div>Kim</div>");
        let emoji = json!({"type": "emoji", "attrs": {"shortName": ":rocket:", "text": "🚀"}});
        let mut known = emoji.clone();
        known["attrs"]["id"] = json!("1f680");
        for (sent, back) in [
            (sent, back),
            (page(emoji), page(known)),
            (profile, drawn),
            (
                one(r#"label in ("a b","c")"#),
                one(r#"label in ( "a b" , "c" )"#),
            ),
            (
                widget(json!({"url": url, "height": {"value": "200"}})),
                widget(json!({"url": url, "overlay": {"value": "youtube"},
                    "_template": {"value": "youtube.vm"}, "width": {"value": "400px"},
                    "height": {"value": "200px"}})),
            ),
        ] {
            assert_eq!(adf::difference(&sent, &back), None);
        }
        assert!(!adf::same(
            &one(r#"label = "a b""#),
            &one(r#"label = "ab""#)
        ));
    }

    #[test]
    fn addresses_to_show() {
        for (url, name) in [
            ("https://www.youtube.com/watch?v=abc", Some("YouTube")),
            ("https://www.youtube.com/watch?v=abc&t=9s", None),
            ("https://youtu.be/abc", Some("YouTube")),
            ("https://www.youtube.com/feed/library", None),
            ("https://vimeo.com/148751763", Some("Vimeo")),
            ("https://vimeo.com/watch", None),
            ("https://www.flickr.com/photos/kim/sets/12", Some("Flickr")),
            ("https://www.flickr.com/photos/kim", None),
            ("https://x.com/kim/status/12", Some("X")),
            ("https://x.com/kim", None),
            ("https://example.com/youtube.com/watch?v=a", None),
            ("youtube.com/watch?v=a", None),
        ] {
            assert_eq!(site_of_widget(url), name, "{url}");
        }
        let it = Macro::of(&widget("https://youtu.be/abc").unwrap());
        assert_eq!(it.params.get("url"), Some("https://youtu.be/abc"));
    }
}
