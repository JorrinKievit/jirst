# A call from the GraphQL schema

Jira's REST API doesn't say which agents a column of a board has. Atlassian's GraphQL does, in `jira_view`. That call has a description in the public schema and no page in the documentation.

Jirst may use such a call when its description in the public schema allows a public scope and doesn't call it experimental. This adds to [ADR 0002](0002-official-jira-apis-only.md), which still counts for everything else.

## Consequences

- `jira_view` for the agents of columns. It allows `read:jira-work`.
- `linkedPullRequests` of a work item, for the name, state and address of each pull request. It allows `read:jira-work`. REST only has how many there are. Branches and commits have experimental calls only, so those still open in Jira.
- `issueContainersByType` for which fields a work item shows and in which order. It allows `read:jira-work`. REST doesn't have the layout an admin made.
- Another call needs its own line here.
- Atlassian can change it without notice. Jirst then shows no agents above the columns, pull requests open in Jira again, fields are in Jirst's own order, and everything else goes on.
