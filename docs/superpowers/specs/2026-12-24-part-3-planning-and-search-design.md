# Jirst part 3: backlog, sprints and search

Status: planned in block B05. Terms are defined in [GLOSSARY.md](../../../GLOSSARY.md). The designs of [part 1](2026-12-23-part-1-boards-design.md) and [part 2](2026-12-24-part-2-creating-and-editing-design.md) hold here too, including their targets and what would make them a failure.

## Why

After part 2 you can do everything with a work item that you already have in front of you. Planning a sprint, finding work across spaces and releasing a version still mean opening Jira. Those are also the pages where Jira is slowest, because they list hundreds of work items.

## Goals

- Plan and run sprints without opening Jira, except to reopen one.
- Any search that Jirst can answer itself shows its results while you type.
- Lists of 10,000 work items scroll as smoothly as a board.
- Filters, stars, columns, sprints, versions and components stay Jira's own. A colleague in the browser sees what you did here.

| Action | Target |
|---|---|
| Open a backlog, the list of all work, or For you | under 100 ms |
| Run a query that Jirst answers itself, 10,000 results | under 100 ms |
| A keypress in the JQL editor, with its suggestions | under 16 ms |
| Drop 50 work items in a sprint, until it shows | under 100 ms |

## Not in part 3

- Backlog insights, reports, dashboards and notifications: part 4.
- The space's own List, Calendar, Timeline and Summary: part 5. They can use the table of this part.
- Changing a board's columns, limits, swimlanes or custom filters (F033).

## What you see

### Getting around

```
+------------+------------------------------------------------------------------+
| For you    |  ABC board   [Board] [Backlog] [Releases] [Components]           |
| All work   |  [Search]  (o)(o)(o)  Epic v  Version v  Filter     View settings |
| Filters  > +---------------------------------------------------+--------------+
| Starred    | v Sprint 12   3 Jan - 17 Jan   8 items  (21)(5)(0)| ABC-114    x |
|  Bugs      |   Goal: quotes with VAT       [Complete sprint] ..| ...          |
| Recent     |   ABC-114 Quote preview...   ABC-90  In review  3 |              |
| Spaces     | v Sprint 13   Add dates      4 items  [Start]   ..|              |
|  ABC       |   ...                                             |              |
|   Board 1  | v Backlog     112 items           [Create sprint] |              |
|            |   ...                                             |              |
+------------+---------------------------------------------------+--------------+
```

- The sidebar gets "For you", "All work" and "Filters" at the top. Under Filters are your starred ones.
- A board has tabs: Board, Backlog, Releases and Components. A tab shows only when Jira has that feature on for the space.
- Alt+left and Alt+right go back and forward between screens. Jirst opens where you left it.

### Backlog

- A scrum board shows its active and future sprints, then the backlog. A kanban board with a backlog shows its second column, then the backlog. A team-managed board without sprints shows "Board" and "Backlog".
- The same work items as in Jira: in the board's filter, in one of its columns but not the last, no sub-tasks and no epics. A sprint also shows its finished work.
- Each list has its number of work items and the sum of the estimates for to do, in progress and done. The people in a sprint are at its top, with how much each has.
- Drag to change the order or to move to another list, one or many at once. The menu does the same: "Move to" with each sprint, the backlog, top and bottom. Drag the line between a sprint and the next list to take along what is at the top.
- Summary, status, assignee, estimate, parent and priority can be changed in the row.
- "+ Create" at the bottom of a list, or between two rows.
- `E` shows the epics on the left, `V` the versions. Drag work items onto one, or click it to filter. Each shows its progress.
- Filters, custom filters, search and the work item panel work as on the board. "View settings" chooses the fields, up to three extra ones, and a compact view, and opens or folds all sub-tasks.
- "Split work item" makes two or more out of one, with their estimates.

### Sprints

- "Create sprint" makes one with the next number in its name. Its name, dates and goal can be changed, and future sprints can be moved up and down.
- "Start sprint" asks for the name, dates and goal, and suggests now, with the length of the last sprint. Several sprints can be active when the site allows that.
- "Complete sprint" says how much is done and how much is open, where done means in the last column of the board, as in Jira, and asks where the open work goes: the backlog, a future sprint or a new one. As in Jira, it can't be completed while a finished work item has open sub-tasks.
- "Delete sprint" says how many work items go back to the backlog.
- Reopening one opens the browser.

### Releases and components

- Releases lists the versions of a space with status, progress, dates and description. You can search, filter by status and change the order.
- A version's page has its progress, its work items by status, related work, and the approvers when it has any. Create, edit, release, unrelease, archive, merge and delete.
- Releasing asks what to do with open work: leave it, or move it to another version.
- A kanban board has "Release", for what is in its last column.
- "Copy release notes" gives the finished work items by work type, to paste anywhere.
- Components lists them with their lead, default assignee and number of work items. A click shows the work items.

### All work

```
| Filters          |  All work   [Basic | JQL]              [Save filter] [...]  |
|  My open work    |  Space v  Type v  Status v  Assignee v  + More   [text]     |
|  Reported by me  | [ ] Type Key      Summary               Assignee  Status    |
|  ...             | [ ]  o   ABC-114  Quote preview shows.. Kim       In review |
|  Starred         | [ ]  o   ABC-90   VAT on quotes         Sam       To do     |
|  Quotes          |  248 work items                          Refresh (3 new)    |
```

- A table of everything a query finds, with the work item panel next to it.
- Basic: choose spaces, types, statuses, people and any other field. JQL: write it, with colours, suggestions and errors at the place where they are. You can switch between both. A query that Basic can't show stays in JQL, and says so.
- Columns: choose, move, resize, and sort with a click. A filter has its own columns, otherwise you get your defaults, as in Jira.
- Cells can be edited. Rows can be selected, and everything that works for several cards works here.
- Results stay in place while you work in them. When there are new ones, "Refresh" says how many.
- Save as a filter, share it, star it, copy it, delete it, or give it to someone else. The page Filters lists all filters you can see.
- Export to CSV, with the columns you see or with all fields.
- On the board and backlog, "Filter" opens a panel with every field, next to the filters that are already there.

### For you

- Recommended: work that is due soon, mentions of you, and comments on your work that you haven't answered.
- Assigned to me, Starred, Worked on and Viewed.

### Stand-up

- "Start stand-up" on a board lists the people with work on it. Choose one and the board shows only their cards, while two minutes count down.
- Leave people out, shuffle, mute, turn off the timer, and "End stand-up".

## How it works

- Moving a work item to a sprint, version, epic or place in the order is a pending edit, as in parts 1 and 2. It shows at once and also works offline. Jirst sends up to 50 of the same move in one request.
- Sprints, versions, components, filters and boards themselves are changed in a dialog that waits for Jira's answer, because the next step often needs it and others have to see the same thing. That takes about half a second. Nothing is shown before Jira has it, except a star, which goes back when Jira refuses. Offline the buttons say why they are off.
- Before such a change, Jirst looks at what Jira has now. If someone else changed the same thing, you see both.
- Completing, releasing and deleting wait until your own changes to that work are in Jira. If one of those was refused, you see which.
- Completing a sprint is several steps. Jirst writes down what it is going to do first, so it goes on after a lost connection or a restart. Releasing finished kanban work as a new version works the same way.
- Results come from the local copy. Jira answers only what Jirst doesn't understand, as on a board, and the screen says so.
- Suggestions come from the local copy first. Jira adds to them 250 ms after the last key.

## Privacy and safety

- A CSV file can hold formulas that Excel runs. A text that starts with `=`, `+`, `-`, `@`, a tab or a line break gets a `'` in front.
- Making a filter visible to more people says who will see it, before you save.
- The list of what you viewed stays on this computer, in the encrypted copy.

## What the API can't do

Settled on 2026-12-24 with Atlassian's published API descriptions and the test site.

| Row | Finding | So |
|---|---|---|
| F081 Reopen and delete sprints | Deleting works for every sprint. "Other changes to state are not allowed", and the test site refuses closed to active | F081 is deleting, through the API. Reopening is F140, in the browser |
| F078 Kanban backlog, team-managed without sprints | The address for the list exists but gives an error 500 on the test site, and no field tells where a work item is | Two lists when Jira answers. Otherwise a message and "Open in browser" |
| F073 Columns | Your defaults and a filter's columns have an API. Widths don't | Columns are Jira's, widths are Jirst's |
| F014 For you | No API | From the local copy. Approvals and reviews of pull requests aren't there |
| F081 Work of a deleted sprint | Jira's screen moves it to the next sprint, the API to the backlog | The backlog, and the question says so |
| F088 Releases | Approvers can be read. Setting them did nothing on the test site. The text section and release stages have no API. Warnings need development details | Approvers show, the rest is F142, in the browser |
| F141 Related work | An address is required, and the work item for it can only be read | No placeholders, and no work item of its own |

Also without an API: subscribing to a filter and mailing results (F143), and the exports to Word, XML, RSS, Google Sheets, print and forms (F144).

## Testing

- As in parts 1 and 2. On the test site, spaces BFIA (company-managed, scrum, board 10), BFIB (team-managed, scrum, board 11), BFIK (company-managed, kanban, board 12) and BFIT (team-managed with a backlog and no sprints, board 18) belong to part 3.
- The API can't turn on the backlog of a company-managed kanban board, and the backlog of board 18 can't be read. Both are tested against the fake Jira, and the notes of their block say so.
- The test account can't delete versions in company-managed spaces. Deleting and merging is tried in BFIB.

## Decided

- **Changes to sprints, versions and filters wait for Jira.** They are rare, others depend on them at that moment, and a sprint that exists only here can't be started. Moving work items is what happens a hundred times a day, and that never waits.
- **Open work is moved after a sprint is closed, not before.** That is the order that keeps Jira's sprint report right: a work item that leaves before the end counts as removed from the sprint.
- **Adding to a version keeps the other versions.** Jira's help doesn't say what dropping on a version does with those. Adding never loses anything.
- **Results don't jump.** Jira's list also stays as it is until you search again.
