//! Everything in Jirst that has no screen: the Jira client, the local copy and sync.

pub mod api;
pub mod model;
pub mod session;
pub mod site;
pub mod store;
pub mod sync;

#[cfg(test)]
mod fake_jira;
