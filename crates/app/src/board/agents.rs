//! The agents of the columns, which Jirst asks for when a board opens.

use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{AppContext, Context, SharedString};

use super::BoardArea;
use crate::agents::learn;

/// How long an answer counts. Someone rarely gives a column an agent.
const COUNTS: TimeDelta = TimeDelta::minutes(10);

/// By board, when Jira was asked and the names by column.
pub(super) type ColumnAgents = HashMap<String, (DateTime<Utc>, HashMap<String, Vec<SharedString>>)>;

impl BoardArea {
    /// Asks for those of the open board. A site without agents gets no question, and an error only
    /// means that nothing shows.
    pub(super) fn ask_column_agents(&mut self, cx: &mut Context<Self>) {
        let has_agents = self
            .names
            .as_ref()
            .is_some_and(|it| it.sessions_field().is_some());
        let (Some(open), Some(questions)) = (&self.open, self.questions.clone()) else {
            return;
        };
        let (board, now) = (open.id.clone(), (self.clock)());
        let asked = self.column_agents.get(&board).map(|it| it.0);
        let is_recent = asked.is_some_and(|at| (at..at + COUNTS).contains(&now));
        if !has_agents || self.is_backlog || is_recent || self.is_offline() {
            return;
        }
        // What is there stays until the answer comes.
        self.column_agents.entry(board.clone()).or_default().0 = now;
        let asking = cx.background_spawn({
            let board = board.clone();
            async move { questions.column_agents(&board) }
        });
        cx.spawn(async move |this, cx| {
            let Ok(found) = asking.await else { return };
            let names = found.iter().map(|(column, agents)| {
                let names = agents.iter().map(|it| it.name.clone().into()).collect();
                (column.clone(), names)
            });
            let names = names.collect();
            let _ = this.update(cx, |this, cx| {
                learn(found.into_iter().flat_map(|it| it.1).collect(), cx);
                this.column_agents.insert(board, (now, names));
                cx.notify();
            });
        })
        .detach();
    }

    /// The names of the agents of a column of the open board.
    pub(super) fn agents_of(&self, column: &str) -> &[SharedString] {
        let board = self
            .open
            .as_ref()
            .and_then(|it| self.column_agents.get(&it.id));
        board
            .and_then(|it| it.1.get(column))
            .map_or(&[], Vec::as_slice)
    }
}
