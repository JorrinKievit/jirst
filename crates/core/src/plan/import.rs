//! Copying a plan from Jira. Its API gives what is in the settings of a plan, and only to people who
//! administer Jira. It doesn't give scenarios, views and program boards.

use serde_json::Value;

use super::{CrossRelease, Estimate, LeaveOut, Plan, PlanDates, PlanTeam, Source, Style, Taken};
use crate::{
    api::{ApiError, Client, list, text},
    details::type_of,
    edits::Person,
    facts::Named,
    model::{RefKind, Reference},
};

const PLANS: &str = "/rest/api/3/plans/plan";
/// What Jira gives a team that nobody changed.
const POINTS_PER_SPRINT: f64 = 30.0;
const HOURS_PER_WEEK: f64 = 200.0;
const HOURS_PER_DAY: f64 = 8.0;
/// Jira takes at most this many people in one question.
const PEOPLE: usize = 200;

impl Client {
    /// The active plans of the site.
    pub(crate) fn jira_plans(&self) -> Result<Vec<Named>, ApiError> {
        let all = self.by_cursor(PLANS)?;
        let named = |plan: &Value| {
            Some(Named {
                id: id(&plan["id"])?.into(),
                name: plan["name"].as_str()?.into(),
            })
        };
        Ok(all.iter().filter_map(named).collect())
    }

    pub(crate) fn jira_plan(&self, plan: &str) -> Result<Taken, ApiError> {
        let path = format!("{PLANS}/{plan}");
        let json = self.get(&path, &[])?;
        let mut left_out = Vec::new();
        let mut sources = Vec::new();
        for source in json["issueSources"].as_array().into_iter().flatten() {
            let id = id(&source["value"]);
            match (source["type"].as_str(), id) {
                (Some("Board"), Some(id)) => sources.push(Source::Board(id)),
                (Some("Project"), Some(id)) => sources.push(Source::Space(id)),
                (Some("Filter"), Some(id)) => sources.push(Source::Filter(id)),
                _ => left_out.push("A custom source".into()),
            }
        }

        let rules = &json["exclusionRules"];
        let categories = ids(&rules["workStatusCategoryIds"]);
        let mut statuses = ids(&rules["workStatusIds"]);
        if !categories.is_empty() {
            for status in self.references(RefKind::Status)? {
                let category = id(&status.json["statusCategory"]["id"]);
                if category.is_some_and(|it| categories.contains(&it))
                    && !statuses.contains(&status.id)
                {
                    statuses.push(status.id);
                }
            }
        }
        let items = rules["issueIds"].as_array().into_iter().flatten();
        let days = rules["numberOfDaysToShowCompletedIssues"].as_u64();
        let leave_out = LeaveOut {
            work_types: ids(&rules["issueTypeIds"]),
            statuses,
            versions: ids(&rules["releaseIds"]),
            items: items.filter_map(Value::as_u64).collect(),
            done_after: days.map_or(LeaveOut::default().done_after, |days| {
                Some(days.try_into().unwrap_or(u16::MAX))
            }),
        };

        let scheduling = &json["scheduling"];
        let fields = self.references(RefKind::Field)?;
        let inferred = scheduling["inferredDates"].as_str();
        let mut date = |side: &str, name: &str, usual: String| {
            let found = date_field(&scheduling[side], &fields);
            found.unwrap_or_else(|| {
                left_out.push(name.into());
                usual
            })
        };
        let usual = PlanDates::default();
        let dates = PlanDates {
            start: date("startDate", "The field for the start", usual.start),
            end: date("endDate", "The field for the end", usual.end),
            sprints: matches!(inferred, Some("SprintDates" | "AnySprintDates")),
            versions: inferred == Some("ReleaseDates"),
            children: usual.children,
        };
        let estimate = match scheduling["estimation"].as_str() {
            Some("Days") => Estimate::Days,
            Some("Hours") => Estimate::Hours,
            _ => Estimate::Points,
        };
        let releases = json["crossProjectReleases"].as_array();
        let release = |release: &Value| CrossRelease {
            name: release["name"].as_str().unwrap_or_default().into(),
            versions: ids(&release["releaseIds"]),
        };
        let mut teams = Vec::new();
        for team in self.by_cursor(&format!("{path}/team"))? {
            let team = self.team(&path, &team, estimate)?;
            if team.style == Style::Sprints {
                // Jira gives a number for it that isn't among the sources.
                left_out.push(format!("The board of the team {}", team.name));
            }
            teams.push(team);
        }
        let plan = Plan {
            name: json["name"].as_str().unwrap_or_default().into(),
            sources,
            leave_out,
            dates,
            estimate,
            same_period: scheduling["dependencies"] == "Concurrent",
            teams,
            releases: releases.into_iter().flatten().map(release).collect(),
            ..Plan::default()
        };
        Ok(Taken { plan, left_out })
    }

    fn team(&self, plan: &str, team: &Value, estimate: Estimate) -> Result<PlanTeam, ApiError> {
        let id = text(team, "id")?;
        let is_own = team["type"] == "PlanOnly";
        let kind = if is_own { "planonly" } else { "atlassian" };
        let json = self.get(&format!("{plan}/team/{kind}/{id}"), &[])?;
        let style = match json["planningStyle"].as_str() {
            Some("Kanban") => Style::Weeks,
            _ => Style::Sprints,
        };
        let usual = match (estimate, style) {
            (Estimate::Points, Style::Sprints) => POINTS_PER_SPRINT,
            (Estimate::Days, _) => HOURS_PER_WEEK / HOURS_PER_DAY,
            _ => HOURS_PER_WEEK,
        };
        let weeks = json["sprintLength"]
            .as_u64()
            .and_then(|it| it.try_into().ok());
        let name = json["name"].as_str().or(team["name"].as_str());
        Ok(PlanTeam {
            name: name.unwrap_or_default().into(),
            people: self.people_of(&json["memberAccountIds"])?,
            style,
            source: None,
            weeks: weeks.filter(|weeks| *weeks > 0).unwrap_or(2),
            capacity: json["capacity"].as_f64().unwrap_or(usual),
            other: Default::default(),
            id: if is_own { format!("plan:{id}") } else { id },
        })
    }

    fn people_of(&self, ids: &Value) -> Result<Vec<Person>, ApiError> {
        let ids = ids.as_array().into_iter().flatten();
        self.people(&ids.filter_map(Value::as_str).collect::<Vec<_>>())
    }

    /// These people with their names. Jira leaves out the ones that are gone.
    pub(crate) fn people(&self, ids: &[&str]) -> Result<Vec<Person>, ApiError> {
        let mut people = Vec::new();
        for ids in ids.chunks(PEOPLE) {
            let query: Vec<_> = ids.iter().map(|id| ("accountId", *id)).collect();
            let all = self.pages("/rest/api/3/user/bulk", "values", PEOPLE, &query)?;
            people.extend(all.iter().filter_map(Person::of));
        }
        Ok(people)
    }

    /// Every page of a list that tells where the next one starts.
    fn by_cursor(&self, path: &str) -> Result<Vec<Value>, ApiError> {
        let mut all = Vec::new();
        let mut cursor = String::new();
        loop {
            let mut answer = self.get(path, &[("cursor", &cursor), ("maxResults", "50")])?;
            let page = list(&mut answer, "values")?;
            let is_empty = page.is_empty();
            all.extend(page);
            // The description has `last`, and its examples have `isLast`.
            let is_last = answer["last"] == true || answer["isLast"] == true;
            let next = answer["nextPageCursor"].as_str().unwrap_or_default();
            if is_empty || is_last || next.is_empty() || next == cursor {
                return Ok(all);
            }
            cursor = next.into();
        }
    }
}

fn date_field(side: &Value, fields: &[Reference]) -> Option<String> {
    let target = |kind: &str, name: &str| {
        let is_it = |field: &&Reference| {
            let english = field.json["untranslatedName"].as_str();
            type_of(&field.json["schema"]) == kind || english.unwrap_or(&field.name) == name
        };
        fields.iter().find(is_it).map(|field| field.id.clone())
    };
    match side["type"].as_str()? {
        "DueDate" => Some("duedate".into()),
        "TargetStartDate" => target("jpo-custom-field-baseline-start", "Target start"),
        "TargetEndDate" => target("jpo-custom-field-baseline-end", "Target end"),
        "DateCustomField" => {
            let field = format!("customfield_{}", id(&side["dateCustomFieldId"])?);
            fields.iter().any(|it| it.id == field).then_some(field)
        }
        _ => None,
    }
}

fn id(value: &Value) -> Option<String> {
    match value {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn ids(all: &Value) -> Vec<String> {
    all.as_array()
        .into_iter()
        .flatten()
        .filter_map(id)
        .collect()
}
