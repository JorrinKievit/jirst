# Official Confluence APIs only

[ADR 0002](0002-official-jira-apis-only.md) holds for Confluence too: Jirst talks to it only through the REST APIs that Atlassian documents, v2 and what v1 still has. Confluence's own pages use addresses that aren't documented, for example for reactions, access links and editing together. Jirst doesn't call them, even when that leaves out a feature.

## Consequences

- Several people can't type in one page at the same time in Jirst. It compares versions and merges instead.
- The content of whiteboards and slides, approvals, access links, calendars and other parts without an API open in the browser. The [feature map](../feature-map.md) lists them.
- The live site may be looked at to learn how a feature behaves, as in ADR 0002.
- When Atlassian documents one of these later, its row in the feature map can move out of "Browser".
