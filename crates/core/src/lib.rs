//! Everything in Jirst that has no screen: the Jira client, the local copy and sync.

pub mod adf;
pub mod api;
pub mod board;
pub mod editor;
pub mod facts;
pub mod jql;
pub mod model;
pub mod session;
pub mod site;
pub mod store;
pub mod sync;

#[cfg(test)]
mod fake_jira;
