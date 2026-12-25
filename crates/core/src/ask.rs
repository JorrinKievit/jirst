//! Questions to Jira that someone waits for, and the transitions of the open board.

#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    fmt,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use chrono::Utc;
use serde_json::{Value, json};

use crate::{
    api::{ApiError, BATCH, Client, list, text, work_item_id},
    editor::attachments,
    edits::{Person, Transition},
    facts::Named,
    model::Account,
    query::{Columns, ColumnsFrom, Suggestion, SuggestionKind, suggest::without_tags},
    sync::{IDS_PAGE, RETRY_PART, SyncError, Syncer, or_stop},
};

/// How many cards of a board keep their transitions.
const CARDS: usize = 1000;
/// Jira looks through this many people, and gives only those that fit. It takes no more.
const PEOPLE: &str = "1000";

/// Blocking, so call it on a background thread. A trait, because the screen tests answer the
/// questions themselves.
pub trait Questions: Send + Sync {
    /// The moves that the workflow allows from the status a work item has now.
    fn transitions(&self, item: u64) -> Result<Vec<Transition>, ApiError>;
    /// What a move asks for, with what is required first. `NotFound` when the move isn't there
    /// any more.
    fn form(&self, item: u64, transition: &str) -> Result<Vec<FormField>, ApiError>;
    /// People who can be the assignee. An empty text gives everyone.
    fn assignable(&self, key: &str, text: &str) -> Result<Vec<Person>, ApiError>;
    /// People who can see the work item. An empty text gives nobody.
    fn mentionable(&self, key: &str, text: &str) -> Result<Vec<Person>, ApiError>;
    /// The first work items that a query finds.
    fn query(&self, jql: &str, max: u32) -> Result<Vec<u64>, ApiError>;
    /// Up to 5,000 work items that a query finds, in its order, and where the next page starts.
    /// `after` is what the page before it gave for that. Use [`ask_jira`](crate::query::ask_jira)
    /// for all of them.
    fn query_page(
        &self,
        jql: &str,
        after: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError>;
    /// What Jira says is wrong with a query, in the language of the account. Nothing when it
    /// can answer it.
    fn check(&self, jql: &str) -> Result<Vec<String>, ApiError>;
    /// Values of a field that fit what was typed, as [`Asked::ask`](crate::query::Asked) gives
    /// them.
    fn suggestions(
        &self,
        field: &str,
        typed: &str,
        predicate: Option<&str>,
    ) -> Result<Vec<Suggestion>, ApiError>;
    /// The columns of a filter, or those of the account when it has none.
    fn columns(&self, filter: Option<&str>) -> Result<Columns, ApiError>;
    /// The work item with this key, or that had it before it moved.
    fn find_key(&self, key: &str) -> Result<Option<u64>, ApiError>;
    /// Ids of the attachments in the description or in a comment, in order. Jira leaves out
    /// those in some tables, so compare the number with what the text has.
    fn pictures(&self, item: u64, comment: Option<&str>) -> Result<Vec<String>, ApiError>;
    /// An attachment, or a small picture of it. At most 100 MB.
    fn file(&self, attachment: &str, thumbnail: bool) -> Result<Vec<u8>, ApiError>;
}

/// One field of the form of a transition.
#[derive(Clone, PartialEq)]
pub struct FormField {
    pub id: String,
    pub name: String,
    pub required: bool,
    pub kind: FieldKind,
}

/// Without the name, so Jira content can't end up in a log.
impl fmt::Debug for FormField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FormField({})", self.id)
    }
}

#[derive(Clone, PartialEq)]
pub enum FieldKind {
    /// One of these.
    Choice(Vec<Named>),
    /// Any number of these.
    Choices(Vec<Named>),
    Person,
    Text,
    /// Takes rich text.
    LongText,
    Number,
    Date,
    DateTime,
    Labels,
    /// Jirst can't fill it in yet.
    Unknown,
}

impl FormField {
    fn of(id: &str, field: &Value) -> FormField {
        FormField {
            id: id.into(),
            name: field["name"].as_str().unwrap_or(id).into(),
            required: field["required"].as_bool().unwrap_or(false),
            kind: FieldKind::of(field).unwrap_or(FieldKind::Unknown),
        }
    }
}

impl FieldKind {
    fn of(field: &Value) -> Option<FieldKind> {
        let operations = field["operations"].as_array()?;
        if !operations.iter().any(|it| it == "set") {
            return None;
        }
        let schema = &field["schema"];
        let system = schema["system"].as_str().unwrap_or_default();
        // Such as `com.atlassian.jira.plugin.system.customfieldtypes:textarea`.
        let custom = schema["custom"].as_str().unwrap_or_default();
        let custom = custom.rsplit(':').next().unwrap_or_default();
        Some(match schema["type"].as_str()? {
            "resolution" | "priority" | "option" | "version" | "component" => {
                FieldKind::Choice(choices(field)?)
            }
            "array" => match schema["items"].as_str()? {
                "option" | "version" | "component" => FieldKind::Choices(choices(field)?),
                "string" if system == "labels" || custom == "labels" => FieldKind::Labels,
                _ => return None,
            },
            "user" => FieldKind::Person,
            "string" if matches!(system, "description" | "environment") => FieldKind::LongText,
            "string" if custom == "textarea" => FieldKind::LongText,
            "string" => FieldKind::Text,
            "number" => FieldKind::Number,
            "date" => FieldKind::Date,
            "datetime" => FieldKind::DateTime,
            _ => return None,
        })
    }
}

/// `None` when there is something in it that isn't a simple choice.
fn choices(field: &Value) -> Option<Vec<Named>> {
    let choice = |value: &Value| {
        let name = value["name"].as_str().or(value["value"].as_str())?;
        // The second half of the choice would get lost.
        value["children"].is_null().then_some(Named {
            id: value["id"].as_str()?.into(),
            name: name.into(),
        })
    };
    field["allowedValues"]
        .as_array()?
        .iter()
        .map(choice)
        .collect()
}

/// Asks the site that sync uses, and waits when Jira asked sync to wait.
#[derive(Clone)]
pub struct Ask {
    /// `None` in tests of the app: then nothing can be reached.
    client: Option<Client>,
    account_id: String,
}

impl Ask {
    pub(crate) fn new(client: Client, account: &Account) -> Ask {
        Ask {
            client: Some(client),
            account_id: account.account_id.clone(),
        }
    }

    pub(crate) fn nobody() -> Ask {
        Ask {
            client: None,
            account_id: String::new(),
        }
    }

    fn client(&self) -> Result<&Client, ApiError> {
        self.client.as_ref().ok_or(ApiError::Offline)
    }

    /// With a token that stopped working, Jira finds nothing, says that it isn't there or
    /// doesn't know a field. So an answer like that counts only after a look at who we are.
    fn sure<T>(&self, answer: Result<Vec<T>, ApiError>) -> Result<Vec<T>, ApiError> {
        let doubtful = match &answer {
            Ok(all) => all.is_empty(),
            Err(error) => matches!(
                error,
                ApiError::NotFound | ApiError::NotAllowed | ApiError::Refused { .. }
            ),
        };
        if doubtful && self.client()?.myself()?.account_id != self.account_id {
            return Err(ApiError::SignIn);
        }
        answer
    }

    /// One page of a query, and where the next one starts.
    fn page(
        &self,
        client: &Client,
        jql: &str,
        max: u32,
        after: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError> {
        let mut next = None;
        let page = client.search(jql, "id", max, after);
        // Also for a later page, because the token can stop working halfway.
        let ids = self.sure(page.and_then(|page| {
            next = page.next;
            page.items.iter().map(work_item_id).collect()
        }))?;
        if next.is_none() && !ids.is_empty() {
            // With a dead token, a public space still gives some. Then these aren't all.
            self.sure::<()>(Ok(Vec::new()))?;
        }
        Ok((ids, next))
    }

    fn people(&self, path: &str, key: &str, text: &str) -> Result<Vec<Value>, ApiError> {
        let query = [("issueKey", key), ("query", text), ("maxResults", PEOPLE)];
        let answer = self.client()?.get(path, &query);
        self.sure(answer.and_then(|answer| match answer {
            Value::Array(all) => Ok(all),
            _ => Err(ApiError::Unexpected("no people".into())),
        }))
    }
}

impl Questions for Ask {
    fn transitions(&self, item: u64) -> Result<Vec<Transition>, ApiError> {
        self.sure(self.client()?.transitions(item))
    }

    fn form(&self, item: u64, transition: &str) -> Result<Vec<FormField>, ApiError> {
        let path = format!("/rest/api/3/issue/{item}/transitions");
        let query = [
            ("transitionId", transition),
            ("expand", "transitions.fields"),
        ];
        let answer = self.client()?.get(&path, &query);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, "transitions")))?;
        let wanted = all.iter().find(|it| it["id"] == *transition);
        let fields = wanted.ok_or(ApiError::NotFound)?["fields"].as_object();
        let fields = fields.into_iter().flatten();
        let mut fields: Vec<_> = fields.map(|(id, field)| FormField::of(id, field)).collect();
        // Jira doesn't give them in the order of its own form.
        fields.sort_by_cached_key(|field| (!field.required, field.name.to_lowercase()));
        Ok(fields)
    }

    fn assignable(&self, key: &str, text: &str) -> Result<Vec<Person>, ApiError> {
        let all = self.people("/rest/api/3/user/assignable/search", key, text)?;
        Ok(all.iter().filter_map(Person::of).collect())
    }

    fn mentionable(&self, key: &str, text: &str) -> Result<Vec<Person>, ApiError> {
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let mut all = self.people("/rest/api/3/user/viewissue/search", key, text)?;
        // Apps such as Automation can see everything, and nobody reads there.
        all.retain(|person| person["accountType"] != "app");
        Ok(all.iter().filter_map(Person::of).collect())
    }

    fn query(&self, jql: &str, max: u32) -> Result<Vec<u64>, ApiError> {
        let (client, wanted) = (self.client()?, max as usize);
        let mut ids = Vec::new();
        let mut next = None;
        while ids.len() < wanted {
            let size = max.min(IDS_PAGE);
            let (page, more) = self.page(client, jql, size, next.as_deref())?;
            ids.extend(page);
            next = more;
            if next.is_none() {
                break;
            }
        }
        ids.truncate(wanted);
        Ok(ids)
    }

    fn query_page(
        &self,
        jql: &str,
        after: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError> {
        self.page(self.client()?, jql, IDS_PAGE, after)
    }

    fn check(&self, jql: &str) -> Result<Vec<String>, ApiError> {
        let path = "/rest/api/3/jql/parse?validation=warn";
        let answer = self.client()?.post(path, &json!({"queries": [jql]}))?;
        let query = &answer["queries"][0];
        if !query.is_object() {
            return Err(ApiError::Unexpected("no parsed query".into()));
        }
        let errors = query["errors"].as_array().into_iter().flatten();
        let errors: Vec<String> = errors.filter_map(Value::as_str).map(String::from).collect();
        // With a dead token, Jira doesn't know the fields either.
        if !errors.is_empty() {
            self.sure::<()>(Ok(Vec::new()))?;
        }
        Ok(errors)
    }

    fn suggestions(
        &self,
        field: &str,
        typed: &str,
        predicate: Option<&str>,
    ) -> Result<Vec<Suggestion>, ApiError> {
        let mut query = vec![("fieldName", field), ("fieldValue", typed)];
        if let Some(predicate) = predicate {
            query.extend([("predicateName", predicate), ("predicateValue", typed)]);
        }
        let path = "/rest/api/3/jql/autocompletedata/suggestions";
        let answer = self.client()?.get(path, &query);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, "results")))?;
        let suggestion = |it: &Value| {
            let insert = it["value"].as_str()?;
            Some(Suggestion {
                text: without_tags(it["displayName"].as_str().unwrap_or(insert)),
                insert: insert.into(),
                kind: SuggestionKind::Value,
            })
        };
        Ok(all.iter().filter_map(suggestion).collect())
    }

    fn columns(&self, filter: Option<&str>) -> Result<Columns, ApiError> {
        let read = |path: &str| {
            let answer = self.client()?.get(path, &[]);
            let fields = answer.and_then(|answer| {
                let all = answer.as_array().map(|all| all.iter());
                let all =
                    all.and_then(|all| all.map(|it| Some(it["value"].as_str()?.into())).collect());
                all.ok_or_else(|| ApiError::Unexpected("no columns".into()))
            });
            self.sure::<String>(fields)
        };
        if let Some(id) = filter {
            match read(&format!("/rest/api/3/filter/{id}/columns")) {
                Err(ApiError::NotFound) => {}
                fields => {
                    let from = ColumnsFrom::Filter(id.into());
                    return fields.map(|fields| Columns { fields, from });
                }
            }
        }
        let from = ColumnsFrom::Mine;
        read("/rest/api/3/user/columns").map(|fields| Columns { fields, from })
    }

    fn find_key(&self, key: &str) -> Result<Option<u64>, ApiError> {
        // It can be anything that someone pasted, and it goes into an address.
        let is_key = key.split_once('-').is_some_and(|(space, number)| {
            let mut space = space.chars();
            space.next().is_some_and(|c| c.is_ascii_alphabetic())
                && space.all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !number.is_empty()
                && number.bytes().all(|c| c.is_ascii_digit())
        });
        if !is_key {
            return Ok(None);
        }
        let path = format!("/rest/api/3/issue/{key}");
        let answer = self.client()?.get(&path, &[("fields", "status")]);
        match self.sure(answer.and_then(|item| Ok(vec![work_item_id(&item)?]))) {
            Ok(ids) => Ok(ids.first().copied()),
            Err(ApiError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn pictures(&self, item: u64, comment: Option<&str>) -> Result<Vec<String>, ApiError> {
        let path = format!("/rest/api/3/issue/{item}");
        let client = self.client()?;
        let answer = match comment {
            Some(id) => client.get(
                &format!("{path}/comment/{id}"),
                &[("expand", "renderedBody")],
            ),
            None => client.get(
                &path,
                &[("fields", "description"), ("expand", "renderedFields")],
            ),
        };
        self.sure(
            answer
                .and_then(|answer| match comment {
                    Some(_) => text(&answer, "renderedBody"),
                    // An empty description is `null` or isn't there.
                    None => Ok(answer["renderedFields"]["description"]
                        .as_str()
                        .unwrap_or_default()
                        .into()),
                })
                .map(|html| attachments(&html)),
        )
    }

    fn file(&self, attachment: &str, thumbnail: bool) -> Result<Vec<u8>, ApiError> {
        let size = if thumbnail { "thumbnail" } else { "content" };
        let path = format!("/rest/api/3/attachment/{size}/{attachment}");
        self.sure(self.client()?.file(&path))
    }
}

/// Where the screen leaves the cards of the board it shows.
pub(crate) type CardsSlot = Arc<Mutex<Option<Vec<u64>>>>;

/// The cards whose transitions sync keeps.
#[derive(Default)]
pub(crate) struct Cards {
    pub slot: CardsSlot,
    ids: Vec<u64>,
    /// Jira doesn't give these. They go away with the next check for removals.
    hidden: HashSet<u64>,
    /// After a failure.
    not_before: Option<Instant>,
}

impl Cards {
    /// Takes over what the screen left in the slot.
    fn look(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut ids) = slot.take() else { return };
        ids.truncate(CARDS);
        self.hidden.retain(|id| ids.contains(id));
        self.ids = ids;
        self.not_before = None;
    }

    fn others_wait(&self) -> bool {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.is_some()
    }
}

impl Syncer {
    /// Fetches the transitions of the cards on the screen that aren't here or are old. An error
    /// of Jira is none here, because without them Jirst asks when someone needs them.
    pub(crate) fn fetch_transitions(&mut self) -> Result<(), SyncError> {
        loop {
            self.cards.look();
            if self.cards.not_before.is_some_and(|at| at > Instant::now()) {
                return Ok(());
            }
            let mut due = self
                .store
                .without_transitions(&self.cards.ids, Utc::now())?;
            due.retain(|id| !self.cards.hidden.contains(id));
            // Each only once, because a card can have another status in Jira than here.
            for ids in due.chunks(BATCH) {
                self.check_stop()?;
                if let Some(error) = or_stop(self.fetch_transitions_of(ids))? {
                    if matches!(error, SyncError::Api(ApiError::Offline)) {
                        // This fails too without a connection, and then the next round tries.
                        self.check_sign_in()?;
                    }
                    self.cards.not_before = Some(Instant::now() + RETRY_PART);
                    return Ok(());
                }
                self.do_what_someone_waits_for()?;
                if self.cards.others_wait() {
                    break;
                }
            }
            if !self.cards.others_wait() {
                return Ok(());
            }
        }
    }

    fn fetch_transitions_of(&mut self, ids: &[u64]) -> Result<(), SyncError> {
        let all = self.client.transitions_of(ids)?;
        let there: HashSet<u64> = all.iter().map(|moves| moves.item).collect();
        let hidden: Vec<_> = ids.iter().filter(|id| !there.contains(id)).collect();
        if !hidden.is_empty() || all.iter().any(|moves| moves.all.is_empty()) {
            // A dead token looks the same. In a public space it gives the work item, without
            // its moves.
            self.check_sign_in()?;
            self.cards.hidden.extend(hidden);
        }
        self.store.save_all_transitions(&all)?;
        // Jira has another status for these than we do. Someone just changed it, or changed the
        // workflow, which leaves no trace on the work item.
        let mut stale = self.store.without_transitions(ids, Utc::now())?;
        stale.retain(|id| there.contains(id));
        if !stale.is_empty() {
            let items = self.client.work_items(&stale)?;
            // In a public space, a dead token gives them with less in them.
            self.check_sign_in()?;
            self.save(items)?;
        }
        Ok(())
    }
}
