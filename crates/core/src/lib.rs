//! Everything in Jirst that has no screen: the Jira client, the local copy and sync.

pub mod adf;
pub mod agents;
pub mod api;
pub mod ask;
pub mod avatars;
pub mod backlog;
pub mod board;
pub mod dashboards;
pub mod details;
pub mod development;
pub mod duration;
pub mod editor;
pub mod edits;
pub mod facts;
pub mod files;
pub mod for_you;
pub mod format;
pub mod forms;
pub mod goals;
pub mod history;
pub mod item_layout;
pub mod jql;
pub mod log;
pub mod model;
pub mod month;
pub mod notices;
pub mod permalink;
pub mod plan;
pub mod query;
pub mod rank;
pub mod releases;
pub mod reports;
pub mod rows;
pub mod search;
pub mod service;
pub mod session;
pub mod site;
pub mod site_changes;
pub mod spans;
pub mod sprints;
pub mod store;
pub mod summary;
pub mod sync;
pub mod templates;
pub mod timeline;
pub mod update;
pub mod whats_new;
pub mod wiki;

#[cfg(test)]
mod fake_jira;
#[cfg(test)]
mod fake_wiki;
