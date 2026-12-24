# Blocks

The queue for [the swarm](swarm.md). Status: `todo`, `busy`, `done`, `blocked`, `owner`.

| ID | Part | Block | Rows | Needs | Status | Thread and notes |
|---|---|---|---|---|---|---|
| B01 | 1 | Build [sign-in and sync](superpowers/plans/2026-12-23-1-sign-in-and-sync.md) | F001-F005, F009, F010 | | done |  |
| B09 | 1 | Design system: `DESIGN.md`, the light and dark theme, and one page that shows every component in its states. Restyle the sign-in and main window with it, and draw a sample board and work item panel with made-up data. Give Jirst its own icon. Skills: `emil-design-system-setup`, `emil-prototype`, `emil-color`, `emil-typography`, `emil-surfaces`, `emil-unslop-design`, `emil-kitchen-sink`, `emil-design-system-review`. From the review of B01, contrast to fix: error text in light (3.76:1), the "Sign out" button in light (2.9:1), empty stars in light (2.2:1, `opacity(0.35)` in `shell.rs`). In dark, menus have the same background as the page. Space headings in the sidebar need more room above them | none | B01 | done |  |
| B02 | 1 | Plan JQL and boards | F006, F007, F016-F022, F126 | B01 | done |  |
| B03 | 1 | Plan the work item panel, dragging, comments, search and pending edits. With the shortcuts (F012): the sidebar as one tab stop with arrow keys, Enter to open and a key to star, because Tab can't reach boards below the visible part now. Its last block is the polish block for all part 1 screens | F008, F011, F012, F023, F024, F034-F036, F038, F039, F044, F068, F069 | B02 | busy |  |
| B04 | 2 | Design and plan part 2 | all part 2 rows | B03 | todo | |
| B05 | 3 | Design and plan part 3 | all part 3 rows | B04 | todo | |
| B06 | 4 | Design and plan part 4 | all part 4 rows | B05 | todo | |
| B07 | 5 | Design and plan part 5 | all part 5 rows | B06 | todo | |
| B08 | 5 | Final check: try every row in the Windows app, compare with Jira's help pages, go through the whole app with `emil-prep-for-prod` and `emil-unslop-design`, and add blocks for whatever is missing or wrong. `done` when a full pass finds nothing | all | B07 and every build block | todo | |
| B10 | 1 | The local copy knows what JQL asks for: task 1 of [JQL and boards](superpowers/plans/2026-12-24-2-jql-and-boards.md) | part of F006 | B02 | busy |  |
| B11 | 1 | JQL engine: task 2 of the same plan | F006, F007 | B10 | todo | |
| B12 | 1 | What is on a board: task 3 of the same plan | part of F016-F022 | B11 | todo | |
| B13 | 1 | The board on screen: task 4 of the same plan. Skills are listed there. From the review of B09: keep the sideways scrollbar of the board visible, because at rest nothing shows there are more columns | F016-F018 | B09, B12 | todo | |
| B14 | 1 | Filters, swimlanes and card colours: task 5 of the same plan. Skills are listed there | F019-F022, F126 | B13 | todo | |
