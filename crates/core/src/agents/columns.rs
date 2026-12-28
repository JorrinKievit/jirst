//! The agents that start when a card comes into a column. Only Atlassian's GraphQL has them.

use serde_json::json;

use crate::{
    api::{ApiError, Client},
    edits::Person,
};

const QUERY: &str = "query ColumnAgents($c: ID!, $b: Long!) { \
    jira_view(input: {boardIdAndItemQuery: {cloudId: $c, boardId: $b, itemId: \"board\"}}) { \
    ... on JiraBoardView { columns(first: 100) { edges { node { \
    ... on JiraBoardViewStatusColumn { name transitionAgents { agent { accountId name } } } \
    } } } } } }";

impl Client {
    /// By the name of the column. Nothing for a board that Jira can't give this way.
    pub(crate) fn column_agents(
        &self,
        board: &str,
    ) -> Result<Vec<(String, Vec<Person>)>, ApiError> {
        let Ok(board) = board.parse::<u64>() else {
            return Ok(Vec::new());
        };
        let variables = json!({"c": self.cloud()?, "b": board});
        let answer = self.graphql("ColumnAgents", QUERY, &variables)?;
        let columns = answer["jira_view"]["columns"]["edges"].as_array();
        let columns = columns.into_iter().flatten().filter_map(|column| {
            let column = &column["node"];
            let agents = column["transitionAgents"].as_array()?.iter();
            let agents = agents.filter_map(|it| {
                Some(Person {
                    id: it["agent"]["accountId"].as_str()?.into(),
                    name: it["agent"]["name"].as_str()?.into(),
                    email: None,
                })
            });
            let agents: Vec<Person> = agents.collect();
            (!agents.is_empty()).then_some((column["name"].as_str()?.into(), agents))
        });
        Ok(columns.collect())
    }
}
