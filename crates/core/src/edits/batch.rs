//! Moves that are equal go to Jira in one request: to the same sprint, to or from the same board,
//! or one after the other in the order.

use serde_json::{Value, json};

use super::{Change, Edit, EditState, Place, fields, is_new};

/// Jira takes no more in one request.
pub(super) const MOST: usize = 50;

impl Change {
    /// Whether the request for it takes several work items.
    pub(super) fn is_move(&self) -> bool {
        match self {
            Change::OnBoard { .. } | Change::Rank { .. } => true,
            _ => self.to_sprint().is_some(),
        }
    }

    /// Whether search finds the same words after it.
    pub(super) fn keeps_words(&self) -> bool {
        match self {
            Change::Status { form, .. } => form.is_none(),
            Change::Assignee { .. } | Change::Estimate { .. } | Change::Items { .. } => true,
            Change::Field { field, .. } => {
                !self.is_rich() && !["summary", "description"].contains(&&**field)
            }
            _ => self.is_move(),
        }
    }

    /// Whether it changes the sprint, which sub-tasks follow.
    pub(super) fn is_sprint(&self) -> bool {
        self.to_sprint().is_some()
    }

    /// The field with the sprint, and the id of the new one. Null is the backlog.
    fn to_sprint(&self) -> Option<(&str, &Value)> {
        let Change::Field {
            field, from, to, ..
        } = self
        else {
            return None;
        };
        (fields::is_sprint(from) || fields::is_sprint(to)).then_some((field, &to["id"]))
    }

    /// The path and body that do this for all of these work items, which are in order.
    pub(super) fn move_request(&self, items: &[u64]) -> Option<(String, Value)> {
        let items: Vec<String> = items.iter().map(u64::to_string).collect();
        let mut body = json!({"issues": items});
        let path = match self {
            Change::OnBoard { board, on: true } => format!("board/{board}/issue"),
            Change::OnBoard { board, on: false } => format!("backlog/{board}/issue"),
            Change::Rank { field, place, .. } => {
                match place {
                    Place::Before(id) => body["rankBeforeIssue"] = json!(id.to_string()),
                    Place::After(id) => body["rankAfterIssue"] = json!(id.to_string()),
                }
                if let Some(Ok(id)) = field.strip_prefix("customfield_").map(str::parse::<u64>) {
                    body["rankCustomFieldId"] = json!(id);
                }
                "issue/rank".into()
            }
            _ => match self.to_sprint()?.1 {
                Value::Null => "backlog/issue".into(),
                id => format!("sprint/{id}/issue"),
            },
        };
        Some((format!("/rest/agile/1.0/{path}"), body))
    }
}

/// Edits that can go in one request, with the first one first. Never more than 50. For one that
/// was sent, those that can be fetched with it. An edit that was tried before goes alone, so that
/// one of them can't hold up the others.
pub(crate) fn batch(waiting: &[Edit], first: usize) -> Vec<usize> {
    let mut found = vec![first];
    let one = &waiting[first];
    let fits = |edit: &Edit| match one.state {
        EditState::Sent => edit.state == EditState::Sent,
        _ => {
            edit.state == EditState::Waiting
                && !edit.may_have_arrived
                && edit.next_try.is_none()
                && edit.after.is_empty()
                && !is_new(edit.item)
        }
    };
    if !one.change.is_move() || !fits(one) {
        return found;
    }
    for (at, edit) in waiting.iter().enumerate().skip(first + 1) {
        if found.len() == MOST {
            break;
        }
        match (&one.change, &edit.change) {
            // The first one says where, and each of the others comes after the one before it.
            (Change::Rank { field, place, .. }, other) => {
                let Change::Rank {
                    field: its_field,
                    place: its_place,
                    ..
                } = other
                else {
                    continue;
                };
                if edit.is_refused() {
                    continue;
                }
                let (Place::Before(anchor) | Place::After(anchor)) = *place;
                let last = waiting[found[found.len() - 1]].item;
                // An older place of its own can wait for something, and has to go first.
                let is_next = fits(edit)
                    && !is_held_up(waiting, at)
                    && field == its_field
                    && *its_place == Place::After(last)
                    && edit.item != anchor
                    && found.iter().all(|at| waiting[*at].item != edit.item);
                if !is_next {
                    // Places depend on each other, so what comes later can't go before it.
                    break;
                }
                found.push(at);
            }
            (ours, other) => {
                let is_equal = match (ours, other) {
                    (
                        Change::OnBoard { board, on },
                        Change::OnBoard {
                            board: its,
                            on: too,
                        },
                    ) => board == its && on == too,
                    _ => ours.to_sprint() == other.to_sprint(),
                };
                if is_equal && fits(edit) && !is_held_up(waiting, at) {
                    found.push(at);
                }
            }
        }
    }
    found
}

/// Whether an earlier edit about the same thing has to go first.
fn is_held_up(waiting: &[Edit], at: usize) -> bool {
    let edit = &waiting[at];
    waiting[..at].iter().any(|earlier| {
        earlier.item == edit.item
            && !matches!(
                earlier.state,
                EditState::Sent | EditState::Unsure | EditState::Refused { .. }
            )
            && earlier.queue() == edit.queue()
    })
}
