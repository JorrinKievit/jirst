# Official Jira APIs only

Jirst talks to Jira only through Atlassian's documented public APIs. Atlassian's customer agreement forbids reverse engineering and non-public APIs, and a breach can get a whole company's Jira suspended, not just one user.

## Consequences

- The public API does not let us read a board's swimlane, card colour or card layout settings, so users set those up again in Jirst.
- Parts of Jira without a public API open in the browser, or Jirst works them out from data it already has.
- The live Jira site may be looked at to learn how a feature behaves, at human pace and without changing anything. Its code and private APIs may not be inspected.
