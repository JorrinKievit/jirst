//! Which accounts are agents, for whatever is on the screen.

use std::collections::HashMap;

use gpui_kit::{App, Global, SharedString};
use jirst_core::edits::Person;

use crate::shell::LocalCopy;

/// The label of an agent among people.
pub const AGENT: &str = "Agent";

/// The agents of the site that is open, by account with their name.
#[derive(Default)]
struct Agents(HashMap<String, SharedString>);

impl Global for Agents {}

/// Reads them again, because sync found another one or the site is another one.
/// Those of another site stay: an account is the same person or agent on every site.
pub fn load(copy: &LocalCopy, cx: &mut App) {
    let store = copy.store.borrow();
    let Some(Ok(all)) = store.as_ref().map(|store| store.agents()) else {
        // What was known stays.
        return;
    };
    drop(store);
    learn(all, cx);
}

/// Also those that did nothing here yet, such as the agent of a column.
pub fn learn(agents: Vec<Person>, cx: &mut App) {
    let all = agents.into_iter().map(|it| (it.id, it.name.into()));
    cx.default_global::<Agents>().0.extend(all);
}

/// The name of this agent. `None` for a person.
pub fn name_of(account: &str, cx: &App) -> Option<SharedString> {
    cx.try_global::<Agents>()?.0.get(account).cloned()
}

/// The accounts of all of them.
pub fn agents(cx: &App) -> Vec<String> {
    let all = cx.try_global::<Agents>();
    all.into_iter()
        .flat_map(|it| it.0.keys().cloned())
        .collect()
}

pub fn is_agent(account: &str, cx: &App) -> bool {
    name_of(account, cx).is_some()
}
