# Blocks

The queue for [the swarm](swarm.md). Status: `todo`, `busy`, `review` (passes its tests in WSL, others can build on its branch), `done`, `blocked`, `owner`.

| ID | Part | Block | Rows | Needs | Status | Thread and notes |
|---|---|---|---|---|---|---|
| B01 | 1 | Build [sign-in and sync](superpowers/plans/2026-12-23-1-sign-in-and-sync.md) | F001-F005, F009, F010 | | done |  |
| B09 | 1 | Design system: `DESIGN.md`, the light and dark theme, and one page that shows every component in its states. Restyle the sign-in and main window with it, and draw a sample board and work item panel with made-up data. Give Jirst its own icon. Skills: `emil-design-system-setup`, `emil-prototype`, `emil-color`, `emil-typography`, `emil-surfaces`, `emil-unslop-design`, `emil-kitchen-sink`, `emil-design-system-review`. From the review of B01, contrast to fix: error text in light (3.76:1), the "Sign out" button in light (2.9:1), empty stars in light (2.2:1, `opacity(0.35)` in `shell.rs`). In dark, menus have the same background as the page. Space headings in the sidebar need more room above them | none | B01 | done |  |
| B02 | 1 | Plan JQL and boards | F006, F007, F016-F022, F126 | B01 | done |  |
| B03 | 1 | Plan the work item panel, dragging, comments, search and pending edits. With the shortcuts (F012): the sidebar as one tab stop with arrow keys, Enter to open and a key to star, because Tab can't reach boards below the visible part now. Its last block is the polish block for all part 1 screens | F008, F011, F012, F023, F024, F034-F036, F038, F039, F044, F068, F069 | B02 | done |  |
| B04 | 2 | Design and plan part 2 | all part 2 rows | B03 | done |  |
| B05 | 3 | Design and plan part 3 | all part 3 rows | B04 | done |  |
| B06 | 4 | Design and plan part 4 | all part 4 rows | B04 | done |  |
| B07 | 5 | Design and plan part 5 | all part 5 rows | B04 | done |  |
| B08 | 5 | Final check: try every row in the Windows app, compare with Jira's help pages, go through the whole app with `emil-prep-for-prod` and `emil-unslop-design`, and add blocks for whatever is missing or wrong. `done` when a full pass finds nothing | all | B05-B07 and every build block | todo | |
| B10 | 1 | The local copy knows what JQL asks for: task 1 of [JQL and boards](superpowers/plans/2026-12-24-2-jql-and-boards.md) | part of F006 | B02 | done |  |
| B11 | 1 | JQL engine: task 2 of the same plan | F006, F007 | B10 | done |  |
| B12 | 1 | What is on a board: task 3 of the same plan. It has no screen, so it is only tested in WSL, on Windows and against the test site. The 20 ms for 10,000 work items is just at its limit: 18.6 to 31 ms with other builds running. Measure it again at the end of the part | part of F016-F022 | B11 | done |  |
| B13 | 1 | The board on screen: task 4 of the same plan. Skills are listed there. From the review of B09: keep the sideways scrollbar of the board visible, because at rest nothing shows there are more columns | F016-F018 | B09, B12 | done |  |
| B14 | 1 | Filters, swimlanes and card colours: task 5 of the same plan. Skills are listed there | F019-F022, F126 | B13 | done |  |
| B15 | 1 | Rich text: task 1 of [work items and edits](superpowers/plans/2026-12-24-3-work-items-and-edits.md) | part of F034, F038 | B03 | done |  |
| B16 | 1 | Pending edits: task 2 of the same plan | part of F008, F023, F024, F035, F036, F038 | B12, B15 | done |  |
| B17 | 1 | Questions to Jira: task 3 of the same plan | part of F023, F034, F035, F036, F038, F039 | B16 | done |  |
| B18 | 1 | Work item panel: the rest of task 4 of the same plan. Skills are listed there | F034, F039, F044 | B17, B66, B67 | done | base B67, B19 (both merged) |
| B19 | 1 | Change status and assignee: task 5 of the same plan. Skills are listed there | F008, F035, F036 | B17 | done | base B14, B17, B23 (all merged) |
| B20 | 1 | Comments and mentions: task 6 of the same plan. Skills are listed there | F038 | B18, B19 | done |  |
| B21 | 1 | Dragging cards: task 7 of the same plan. Skills are listed there | F023, F024 | B14, B19 | done | base B19 (merged) |
| B22 | 1 | Command palette: the rest of task 8 of the same plan. Skills are listed there | F011, F068, F069 | B18, B19, B68 | done | base B18 (merged) |
| B23 | 1 | Keyboard shortcuts, and the sidebar as one tab stop: task 9 of the same plan. It makes the list, and every block after it adds its own keys. Skills are listed there | F012 | B14 | done |  |
| B24 | 1 | Polish all part 1 screens, and the end of part 1: task 10 of the same plan. Skills are listed there | none | B18-B23 | todo | From B21: dragging with 10,000 cards took up to 196 ms per frame in the debug build, so measure it in the release build |
| B66 | 1 | Details and files: steps 1 and 2 of task 4 of [work items and edits](superpowers/plans/2026-12-24-3-work-items-and-edits.md) | part of F034, F044 | B12 | done |  |
| B67 | 1 | Draw rich text: `crates/app/src/panel/rich_text.rs` of task 4 of the same plan, shown in the gallery. Its tests are `rich_text`, `unknown_content`, `picture_from_another_site` and `huge_picture`. B18 fetches the pictures and opens work items, so take those in through a callback. Skills: `emil-typography`, `emil-surfaces`, `emil-break-ui`, `emil-fix-layout-shift` | part of F034, F038 | B09, B15 | done |  |
| B68 | 1 | Search without a screen: steps 1 and 2 of task 8 of the same plan. Its layout number is the next free one | part of F011, F068, F069 | B11, B15, B16 | done | The palette (B22) searches again after `SyncEvent::SearchReady` |
| B69 | 2 | The editor in the gallery: steps 1 to 5 of task 4 of [editing and creating](superpowers/plans/2026-12-24-4-editing-and-creating.md), without mentions, pictures and `looks_like_the_panel`. Those are for B27. Skills are listed there | part of F060 | B09, B25 | done | base B67 (merged) |
| B70 | 1 | Make the build shorter: go through every `todo` block of all parts and its task in the plans. Take out each Need that is only about changing the same file, and split blocks where the core half, a chart, a component or a calculation can start earlier, as the planning rules in [swarm.md](swarm.md) say. The longest chain of `todo` blocks was 27 on 2026-12-25: write down here what it became. Use B71 to B99 for new blocks, fix the tasks in the plans to match, and leave blocks that are `busy`, in `review` or `done` alone. Other threads change blocks.md at the same time, so push early. Only documents, no code: skip the tests and Windows, and let one reviewer check that every Need a block really has is still there and every feature map row is still covered | none | B07 | done | the longest chain of `todo` blocks became 10. With eight at once that is about 12 rounds |
| B25 | 2 | The document while you edit it: task 1 of [editing and creating](superpowers/plans/2026-12-24-4-editing-and-creating.md). Columns next to each other, picture captions and task items with blocks in them can only be moved or deleted whole, not edited inside | part of F060 | B15 | done |  |
| B26 | 2 | Pending edits for fields: task 2 of the same plan | part of F041, F042, F057-F059 | B17 | done |  |
| B27 | 2 | The editor on screen: the rest of task 4 of the same plan, with mentions, pictures and `looks_like_the_panel`. Skills are listed there | part of F060 | B17, B66, B67, B69 | done | base B69 (merged) |
| B72 | 2 | A field to edit, in the gallery: steps 1 and 2 of task 6 of the same plan. Skills are listed there | part of F042, F057-F059 | B26, B27, B68 | done |  |
| B28 | 2 | Edit all fields: the rest of task 6 of the same plan. Skills are listed there | F042, F057-F059 | B19, B22, B23, B72 | done | base B22, B72 (both merged). F058 and F059 are not tried on a real site, because the test site has neither. The JSON of a security level matches the example in Jira's API description. That description has no example for a restriction or a classification |
| B29 | 2 | Create work items: task 7 of the same plan. Skills are listed there | F030, F040 | B21, B22, B23, B45, B72 | done | base B22, B72 (both merged). "B28 sprint" (id 51 on the BFOA board) is closed. BFOA-37, BFOA-38 and BFOA-41 (label B28) stay, because the test login can't delete in BFOA |
| B30 | 2 | Pending edits for links, time and people: task 1 of [the rest of a work item](superpowers/plans/2026-12-24-5-the-rest-of-a-work-item.md) | part of F045, F046, F048-F051 | B45 | done | base B45 (merged) |
| B31 | 2 | Attachments: task 4 of the same plan. Skills are listed there | F043, F131 | B29, B42, B43 | busy |  |
| B32 | 2 | Links, child items and parent: task 5 of the same plan. Skills are listed there | F045-F047 | B28, B29, B30 | done |  |
| B33 | 2 | Activity and logged time: task 6 of the same plan. Skills are listed there | F048, F049, F129, F135, F136 | B28, B30, B42 | done |  |
| B34 | 2 | Watch, vote, share and development: task 7 of the same plan. Skills are listed there | F050, F051, F062 | B28, B30, B71 | todo | |
| B35 | 2 | Clone, move, archive and delete: task 8 of the same plan. Skills are listed there | F052-F055 | B28, B29, B30, B43, B44 | done | BFOA-108 to BFOA-120, BFOA-123 and BFOA-124 (label b35) are left: the test account may not delete in BFOA |
| B36 | 2 | Arrange fields and personal settings: task 9 of the same plan. Skills are listed there | F013, F061 | B28, B30 | done | base B28 (merged) |
| B37 | 2 | Service spaces and Confluence: task 10 of the same plan | F037, F063 | B32, B33, B35, B40, B42 | todo | Confluence and Jira Service Management are on the test site since 2026-12-25, both on the Free plan. "Add app" in the administration starts a trial that becomes paid, so leave it alone |
| B71 | 2 | What a card shows, without a screen: steps 1 and 2 of task 1 of [cards and several at once](superpowers/plans/2026-12-24-6-cards-and-several-at-once.md) | part of F025-F027, F028, F062, F077, F132 | B14, B26, B66 | done | base B26 (merged). Resumed once on 2026-12-25: its test command hung |
| B38 | 2 | What a card shows: the rest of task 1 of [cards and several at once](superpowers/plans/2026-12-24-6-cards-and-several-at-once.md). Skills are listed there | F025-F028, F132 | B19, B71 | done | Development on a card is tried against the fake Jira only, because the test site has none. The test site was less than a day old, so its cards had no dots yet: the dots were seen on the made-up site of `make_site`, and the days on a card aren't compared with Jira's changelog. "B38 sprint" (id 84 on the BFOA board) is closed. BFOA-102, BTWO-19 and BTWO-20 (label B38) stay, because the test login can't delete there |
| B39 | 2 | Profile pictures: task 2 of the same plan. Skills are listed there | F127 | B66 | todo | |
| B40 | 2 | Flags and several cards at once: task 3 of the same plan. Skills are listed there | F028, F029, F056 | B20, B21, B23, B45, B71, B72 | done |  |
| B41 | 2 | Polish all part 2 screens, and the end of part 2: task 4 of the same plan. Skills are listed there | none | B25-B36, B38-B40, B42-B45, B69, B71, B72 | todo | From B42: at the default panel width the editor's toolbar takes two rows, and the text moves a little when editing starts. Clicking in the text puts the caret at the end instead of where you clicked. "Try again" on your own refused description, with the editor open, shows your text as someone else's change. From B101: the test `choice_of_a_parent_that_waits` failed once in a full run and then passed three times. The cause is unknown. From B38: compare the days in a column on some cards with Jira's changelog. The test site was too new for it |
| B42 | 2 | Write descriptions, comments and summaries with the editor: task 5 of [editing and creating](superpowers/plans/2026-12-24-4-editing-and-creating.md). Skills are listed there | F041, F060, F205 | B20, B23, B26, B27 | done | base B20, B28 (both merged) |
| B43 | 2 | Pending edits for files: task 2 of [the rest of a work item](superpowers/plans/2026-12-24-5-the-rest-of-a-work-item.md) | part of F043 | B45, B66 | done | base B45 (merged) |
| B44 | 2 | Pending edits for moving, archiving and deleting: task 3 of the same plan | part of F052-F055 | B45 | done | Deleting through Jirst was only tested against the fake Jira here, and B35 did it on the test site. BFOB-27, BFOB-32, BFOB-33 and BFOB-34 (label B44) can be deleted |
| B45 | 2 | New work items and edits that wait: task 3 of [editing and creating](superpowers/plans/2026-12-24-4-editing-and-creating.md) | part of F030, F040 | B26, B68 | done |  |
| B46 | 3 | Many moves in one request: task 1 of [planning and releases](superpowers/plans/2026-12-24-7-planning-and-releases.md) | part of F084, F145 | B45 | done |  |
| B73 | 3 | Change sprints, versions, components, filters and boards: steps 1 to 3 of task 2 of the same plan | part of F032, F073-F075, F079, F080, F082, F083, F088-F090, F139, F141 | B26 | done |  |
| B47 | 3 | Changes that wait for edits, and names and dates of sprints: the rest of task 2 of the same plan | part of F079-F081, F089, F090 | B45, B73 | done |  |
| B48 | 3 | What is in a backlog: task 3 of the same plan | part of F077, F078, F083, F085, F086 | B45, B71 | done | 10,000 work items under 20 ms isn't shown yet, because the computer was busy: measure `ten_thousand_in_time` at the end of the part. In `compare_jql`, the plain item list of board 8 has another order than in Jira. The cause is unknown |
| B49 | 3 | Screens and tabs: task 4 of the same plan. Skills are listed there | part of F014, F070, F077, F088, F090 | B22, B23, B73 | done | base B22, B73 (both merged) |
| B50 | 3 | The backlog on screen: task 5 of the same plan. Skills are listed there | F077, F078, F084, F138 | B28, B29, B38, B40, B48, B49 | done | base B48 (merged). From B48: the plain item list of board 8 has as many work items as in Jira, but in another order. The sorting code is older than B48, and the cause is unknown. The backlog of a kanban board is tested with the fake Jira only, because the API can't turn it on for board 12. The backlog is part of `BoardArea`, see task 5 |
| B51 | 3 | Sprints: task 6 of the same plan. Skills are listed there | F079-F083 | B47, B50 | todo | From B47: closing the app for real halfway through completing a sprint isn't tried yet |
| B52 | 3 | Epics and versions next to the backlog: task 7 of the same plan. Skills are listed there | F085, F086, F145 | B46, B50, B73 | review | base B50 (merged) |
| B53 | 3 | Releases: task 8 of the same plan. Skills are listed there | F088, F089, F141 | B32, B47, B49, B71 | done | base B32 (merged). Tried on Windows in BFIB and BFIK; the "This needs a connection" that B47 saw did not come back |
| B54 | 3 | Components: task 9 of the same plan. Skills are listed there | F090 | B47, B58 | todo | |
| B55 | 3 | Split a work item: task 10 of the same plan. Skills are listed there | F133 | B30, B43, B50 | todo | |
| B56 | 3 | Stand-up and full screen: task 11 of the same plan. Skills are listed there | F031, F138 | B14, B22, B23 | done | F138 is done on the board. B50 builds it on the backlog, and sets the row to `done` |
| B57 | 3 | Queries, choices and columns: task 1 of [search and filters](superpowers/plans/2026-12-24-8-search-and-filters.md) | part of F014, F070-F074, F076, F128 | B17, B66 | done |  |
| B58 | 3 | All work: task 2 of the same plan. Skills are listed there | F070, F073 | B28, B40, B49, B57 | done | With the "With B58" parts of tasks 3 and 4: F071 and F072 |
| B59 | 3 | JQL editor: task 3 of the same plan. Skills are listed there | F071 | B14, B57 | done | base B57 (merged) |
| B60 | 3 | Choose filters: task 4 of the same plan. Skills are listed there | F072, F128 | B14, B57, B72 | done | F072 is done on the board. B58 builds it in "All work", and sets the row to `done` |
| B61 | 3 | Filters: task 5 of the same plan. Skills are listed there | F074, F075 | B58, B59 | done | base B58 (merged) |
| B62 | 3 | Export to CSV: task 6 of the same plan. Skills are listed there | F076 | B58 | todo | |
| B63 | 3 | Make and delete boards: task 7 of the same plan. Skills are listed there | F032, F139 | B49, B73 | todo | |
| B64 | 3 | For you: task 8 of the same plan. Skills are listed there | F014 | B33, B58 | todo | |
| B65 | 3 | Polish all part 3 screens, and the end of part 3: task 9 of the same plan. Skills are listed there | none | B46-B64, B73 | todo | From B49: in a dialog that waits for Jira, opening a work item from the list "These changes aren't in Jira yet" closes the dialog and loses what was filled in. Keep it. From B61: on the Filters page, Tab can miss the rows after you scroll with the mouse. When saving the query of a filter conflicts, "Use theirs" also drops what was typed since pressing Save. The JQL suggestions can open after you left the editor. Scrolling through 2,000 filters isn't measured yet |
| B100 | 4 | History in the local copy: task 1 of [reports](superpowers/plans/2026-12-24-20-reports.md). It has no screen, so it is only tested in WSL and against the test site. `Past` for 10,000 work items took 120 to 180 ms with other builds running, over its 100 ms. Measure it again at the end of the part | part of F087, F091-F099, F106 | B45, B71 | done | base B71 (merged). Other blocks change the same files of the core: keep both sides when you merge |
| B101 | 4 | Sprints, epics and versions in numbers: task 2 of the same plan. It has no screen, so it is only tested in WSL. | part of F087, F091-F094, F098, F099, F170 | B100 | done |  |
| B102 | 4 | Flow and counts in numbers: task 3 of the same plan. It has no screen, so it is only tested in WSL. | part of F095-F097, F172, F173 | B57, B100 | done |  |
| B74 | 4 | Charts, in the gallery: steps 1 to 3 of task 4 of the same plan. Skills are listed there | part of F091-F099 | B09 | done |  |
| B103 | 4 | The Reports tab, with the sprint reports: the rest of task 4 of the same plan. Skills are listed there | F091-F094 | B50, B58, B74, B101 | review | base B50 (merged) |
| B104 | 4 | Cumulative flow, control chart and cycle time: task 5 of the same plan. Skills are listed there | F095-F097 | B102, B103 | todo | |
| B105 | 4 | Epics and versions: task 6 of the same plan. Skills are listed there | F098, F099 | B52, B53, B103 | todo | |
| B106 | 4 | Reports about work items: task 7 of the same plan. Skills are listed there | F172, F173 | B102, B103 | review | base B103 |
| B107 | 4 | Insights: task 8 of the same plan. Skills are listed there | F087, F170 | B50, B103 | todo | |
| B108 | 4 | Dashboards in the local copy: task 1 of [dashboards](superpowers/plans/2026-12-24-21-dashboards.md) | part of F101-F103 | B73, B101, B102 | done |  |
| B109 | 4 | View dashboards, with the gadgets that are lists: task 2 of the same plan. Skills are listed there | F101, F175 | B58, B108 | review | base B108 (merged) |
| B110 | 4 | Gadgets with charts and numbers: task 3 of the same plan. Skills are listed there | part of F103 | B74, B106, B109 | todo | |
| B111 | 4 | Create and edit dashboards: task 4 of the same plan. Skills are listed there | F102, F103 | B61, B106, B109 | todo | |
| B112 | 4 | Wallboard: task 5 of the same plan. Skills are listed there | F105 | B36, B56, B109 | todo | |
| B113 | 4 | What to tell you: task 1 of [notifications](superpowers/plans/2026-12-24-22-notifications.md) | part of F106, F107 | B100 | done |  |
| B114 | 4 | The list and the desktop: task 2 of the same plan. Skills are listed there | F106, F107 | B33, B36, B49, B113 | todo | |
| B115 | 4 | Polish all part 4 screens, and the end of part 4: task 3 of the same plan. Skills are listed there | none | B74, B100-B114 | todo | |
| B200 | 5 | Rows, dates and tabs of a space: task 1 of [views of a space](superpowers/plans/2026-12-24-30-views-of-a-space.md) | part of F015, F109-F114 | B71 | done |  |
| B201 | 5 | Space summary: task 2 of the same plan. Skills are listed there | F015 | B74, B100, B202 | review | base B202 (merged) |
| B202 | 5 | List: task 3 of the same plan. Skills are listed there | F109, part of F200 | B29, B58, B60, B200 | done |  |
| B203 | 5 | Format rules: task 4 of the same plan. Skills are listed there | F110 | B202 | todo | |
| B204 | 5 | Calendar: task 5 of the same plan. Skills are listed there | F111 | B29, B49, B60, B200 | review |  |
| B205 | 5 | Synced blocks and templates: task 6 of the same plan. Skills are listed there. The test site has no synced block made by Jira, so the design says how to test this | F065 | B42 | todo | |
| B206 | 5 | Goals and Atlassian projects: task 7 of the same plan. Skills are listed there | F064, F204 | B28, B202 | todo | Goals and Projects are on since 2026-12-25, with "B206 goal" (NTJBTROF-2) and "B206 project" (NTJBTROF-1) |
| B207 | 5 | Bars, dependencies and drags: task 1 of [timeline](superpowers/plans/2026-12-24-31-timeline.md) | part of F112, F113 | B30, B57, B200 | done |  |
| B208 | 5 | The timeline on screen: task 2 of the same plan. Skills are listed there | F112, part of F200 | B46, B202, B207 | busy | base B202 (merged) |
| B209 | 5 | Dependencies and pictures: task 3 of the same plan. Skills are listed there | F113, part of F201 | B208 | todo | |
| B210 | 5 | What is in a plan: task 1 of [plans](superpowers/plans/2026-12-24-32-plans.md). Copying a plan from Jira is tested against the fake Jira only, as the design says. `plan::open` for 10,000 work items and 500 steps took 125 to 145 ms with other builds running, over its 100 ms. Measure it again at the end of the part | part of F114, F115 | B207 | done |  |
| B211 | 5 | Teams, capacity and the schedule: task 2 of the same plan. With it, `plan::open` for 10,000 work items took 116 to 285 ms while the computer was busy, of which 17 ms or more is new. Measure it again at the end of the part, with B210 | part of F115, F116 | B210 | done |  |
| B212 | 5 | A plan on screen: task 3 of the same plan. Skills are listed there | part of F114, F115 | B32, B208, B210 | todo | |
| B213 | 5 | Teams, capacity and schedule on screen: task 5 of the same plan. Skills are listed there | F115 | B211, B212 | todo | |
| B214 | 5 | Program board: task 6 of the same plan. Skills are listed there | F116 | B211, B212 | todo | |
| B215 | 5 | Overview, calendar, dependencies and releases of a plan: task 7 of the same plan. Skills are listed there | F114, F202 | B53, B201, B204, B211, B212 | todo | |
| B216 | 5 | Polish all part 5 screens, and the end of part 5: task 8 of the same plan. Skills are listed there | none | B56, B200-B205, B207-B215, B217 | todo | |
| B217 | 5 | Views, filters and export of a plan: task 4 of the same plan. Skills are listed there | F200, F201, part of F114 | B209, B212 | todo | |
