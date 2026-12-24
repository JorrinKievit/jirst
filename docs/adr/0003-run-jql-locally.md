# Run JQL locally

Boards, swimlanes and filters are all JQL queries. Jirst keeps a full local copy of the site and answers JQL from it, so they are instant and work offline. Jira answers only the queries that Jirst does not understand.

## Considered Options

- **Full local copy, Jira answers every query**: less code and always right, but each filter waits on the network. Jira's search can also lag behind an edit, so a card you just moved could jump back.
- **Store only what was opened**: the smallest build, but first opens stay slow and search misses work items.

## Consequences

- Our answers can differ from Jira's. Jira has a public endpoint that checks work items against a query (`POST /rest/api/3/jql/match`), and we test against it.
