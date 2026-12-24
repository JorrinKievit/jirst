# Blocks

The queue for [the swarm](swarm.md). Status: `todo`, `busy`, `done`, `blocked`, `owner`.

| ID | Part | Block | Rows | Needs | Status | Thread and notes |
|---|---|---|---|---|---|---|
| B01 | 1 | Build [sign-in and sync](superpowers/plans/2026-12-23-1-sign-in-and-sync.md) | F001-F005, F009, F010 | | busy |  |
| B02 | 1 | Plan JQL and boards | part 1 rows for JQL, boards and filters | B01 | todo | |
| B03 | 1 | Plan the work item panel, dragging, comments, search and pending edits | all other part 1 rows | B02 | todo | |
| B04 | 2 | Design and plan part 2 | all part 2 rows | B03 | todo | |
| B05 | 3 | Design and plan part 3 | all part 3 rows | B04 | todo | |
| B06 | 4 | Design and plan part 4 | all part 4 rows | B05 | todo | |
| B07 | 5 | Design and plan part 5 | all part 5 rows | B06 | todo | |
| B08 | 5 | Final check: try every row in the Windows app, compare with Jira's help pages, and add blocks for whatever is missing or wrong. `done` when a full pass finds nothing | all | B07 and every build block | todo | |
