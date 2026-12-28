//! Action items.

use serde_json::{Value, json};

use super::{V2, address, doc_in, id_in, text_in, time_in, whole};
use crate::{
    api::{ApiError, Client},
    wiki::Task,
};

/// Whose or where.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Of {
    /// Given to this account, and made by it. The copy has these too, see
    /// [`Store::tasks`](crate::wiki::Store::tasks).
    Me(String),
    Space(u64),
    /// Also a blog post.
    Page(u64),
    /// Given to this account.
    Person(String),
}

/// Open and done ones, as far as this person can see their pages.
pub fn tasks(client: &Client, of: &Of) -> Result<Vec<Task>, ApiError> {
    let queries = match of {
        Of::Me(id) => vec![("assigned-to", id.clone()), ("created-by", id.clone())],
        Of::Space(id) => vec![("space-id", id.to_string())],
        // Confluence finds nothing for a page that is a blog post, and the other way round.
        Of::Page(id) => vec![("page-id", id.to_string()), ("blogpost-id", id.to_string())],
        Of::Person(id) => vec![("assigned-to", id.clone())],
    };
    let mut found: Vec<Task> = Vec::new();
    for (name, value) in &queries {
        let query = [
            (*name, &**value),
            ("body-format", "atlas_doc_format"),
            ("limit", "250"),
        ];
        let all = whole(client, address(&format!("{V2}/tasks"), &query))?;
        let new = all.iter().filter_map(read);
        let new: Vec<Task> = new
            .filter(|it| found.iter().all(|old| old.id != it.id))
            .collect();
        found.extend(new);
    }
    Ok(found)
}

fn read(it: &Value) -> Option<Task> {
    Some(Task {
        id: id_in(&it["id"])?,
        page: id_in(&it["pageId"]).or_else(|| id_in(&it["blogPostId"]))?,
        local: text_in(&it["localId"]).unwrap_or_default(),
        doc: doc_in(it).unwrap_or_else(|| json!({"type": "doc", "version": 1, "content": []})),
        done: it["status"] == "complete",
        assigned: text_in(&it["assignedTo"]),
        due: time_in(&it["dueAt"]),
        by: text_in(&it["createdBy"]),
        at: time_in(&it["createdAt"])?,
        done_by: text_in(&it["completedBy"]),
        done_at: time_in(&it["completedAt"]),
    })
}
