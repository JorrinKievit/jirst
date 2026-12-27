# Blocks for Confluence

The queue of the Confluence orchestrator in [the swarm](swarm.md). Status: `todo`, `busy`, `review` (passes its tests in WSL, others can build on its branch), `done`, `blocked`, `owner`.

| ID | Part | Block | Rows | Needs | Status | Thread and notes |
|---|---|---|---|---|---|---|
| C01 | 1 | Design and plan Confluence inside Jirst, the same app: sign-in, sync, the editor and the components are there already. The owner asked for Confluence on 2026-12-26. The goal is the same as for Jira: everything Confluence does, as fast as the rest of Jirst, and the browser only as a last resort. Start with the list "Not measured" in `.agents/skills/atlassian-api/confluence.md`: measure it on the test site and write the answers there. List the features of Confluence from its public help and add a row for each to the [feature map](feature-map.md), numbered on from the last one, with new part numbers. Adjust the introduction of that page and GLOSSARY.md, which only speak of Jira. ADR 0002 names only the Jira APIs: write one that says the same for Confluence. Then the design, the plans and the build blocks from C02, with a final check as the last one. Goal for the split: half the time per block that Jira took, see `docs/retrospective.md` | adds them | none | review |  |
