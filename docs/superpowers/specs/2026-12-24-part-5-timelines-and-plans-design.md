# Jirst part 5: summary, list, calendar, timeline and plans

Status: planned in block B07. Terms are defined in [GLOSSARY.md](../../../GLOSSARY.md). The designs of [part 1](2026-12-23-part-1-boards-design.md), [part 2](2026-12-24-part-2-creating-and-editing-design.md) and part 3 hold here too, including their targets and what would make them a failure.

## Why

A board shows what happens now. When something will be done, and what is in its way, is on Jira's timeline, calendar and plans. Those are the heaviest pages Jira has, and plans are only for sites that pay for Premium. Jirst already has every work item on the computer, so it can work all of this out itself.

## Goals

- See a space or a board as a summary, list, calendar or timeline, and change work items right there.
- Plan across spaces, try out what happens if things change, and only then save to Jira. This works on every site, also without Premium.
- Dates, colours, links and sprints that Jira has stay Jira's own. What only Jirst knows is named as such.

| Action | Target |
|---|---|
| Open a summary, list, calendar or timeline of 10,000 work items | under 100 ms |
| Open a plan of 10,000 work items | under 300 ms |
| Drag a bar, scroll a timeline | smooth at 60 frames per second |
| Work out a schedule for 1,000 work items | under 1 second |

## Not in part 5

- Docs, forms, and the development and deployments pages (F117 to F119).
- Capacity per person across the whole site (F203). That is a page of its own in Jira Premium without an API, and the hours it holds only mean something when the whole company fills in the same ones.
- Everything from Rovo and agents (F124).

## What you see

### Getting there

- The tabs of a board, from part 3, get Summary, Timeline, Calendar and List. The order is Summary, Board, Backlog, Timeline, Calendar, List, Reports, Releases, Components. A tab shows only when Jira has that feature on for the space.
- A business space has no board. Clicking it in the sidebar opens its list, with Summary, Timeline, Calendar and List as tabs.
- The sidebar gets "Plans" under "Filters".
- On a board, the timeline shows the work items of that board, as in Jira. Summary, calendar and list show the whole space.

### Summary

- Four cards: completed, updated and created in the last 7 days, and due in the next 7 days.
- Status overview, priorities, types of work, and work per person, as charts. The first counts finished work only when it was finished in the last 14 days.
- Progress of each epic, and what happened lately. A business space shows related spaces instead of epics.
- Filter by dates, assignee, type, status, parent and priority.
- Clicking a number or a bar opens the list with exactly those work items.

### List

```
| [Search]  (o)(o)  Type v  Status v  More +      Group v  Format  Views v  ... |
| [ ] Work                              Assignee   Status       Due      Labels |
| [ ] v  # ABC-90   VAT on quotes       Sam        In progress  12 Jan   money  |
| [ ]      o ABC-114 Quote preview...   Kim        In review    29 Dec          |
| [ ] >  # ABC-91   Bulk import         None       To do        None            |
| + Create                                                                      |
```

- All work of the space with children under their parent. Open and close them one by one or all together.
- Everything the table of part 3 can do: change cells, choose, move, resize and sort columns, select many, and the panel next to it.
- Group by a field. "+ Create" in a group fills in the value of that group.
- Sorted by rank, you can drag rows. Dropping a row under another parent changes its parent.
- "Hide done" and closed parents are remembered, only for you.
- Format rules colour a row or a cell when something is true, such as "red row when due date is before today". The first rule in the list wins.

### Calendar

- A month with work items on their dates. The colour is that of the status, and red when it is late.
- Drag to another day, or drag an edge to change one date. Click a day, or drag over several, to create.
- "Unscheduled work" opens a list on the right, to drag from.
- Sprints and versions show when you turn them on, and can be dragged too if you may change them.
- "View settings": first day of the week, weekends, sprints, releases, and for a business space the releases of other spaces.

### Timeline

```
| Work                     Status  |  DEC          | JAN                | FEB     |
|                                  |  Sprint 12 ===|== Sprint 13 =======|         |
|                                  |          (v1.2)|       |      (v1.3)|         |
| v # ABC-90 VAT on quotes [=== ]  |     [=================]             |         |
|     o ABC-114 Quote...   Review  |     [=====]--.|       |            |         |
|     o ABC-120 Rounding   To do   |              '->[=====]            |         |
| + Create epic                    |             today                   |         |
```

- Epics with their work items below them, each with a bar from start date to due date. A parent without dates gets those of its children, and fades out at a side where one of them has no date.
- Drag a bar to move it, or an edge to change one date. Moving a parent moves its children along. Click an empty place to give a work item dates.
- On a scrum board, work items follow their sprint. Dropping a bar on another sprint moves the work item there. A sprint that ends on the day the next one starts shows until the day before. "View settings" switches to dates.
- Weeks, months or quarters, with a line for today. Sprints and versions are at the top.
- Lines between bars are dependencies: "blocks" links in Jira. A line is red when the second starts before the first is done. Drag from the dot at the end of a bar to another bar to make one, and click a line to see or remove it.
- Colour bars by status, by the colour of the epic, or by your own rules. The colour of an epic is Jira's, and everyone sees it.
- Filters, columns, progress, hiding finished parents, and one flat list instead of parents and children.
- "Export" makes a picture of the period you choose.

### Saved views

A list, timeline or plan can be saved as a view with its filters, columns, grouping and settings. Jira has these too, but its API doesn't give them. So Jirst's own are only for you, and the menu says so.

### Goals

The field Goals shows each goal with its status, and links or unlinks goals. "Create goal" makes one. It is a column in lists, a filter and a group too. The field Atlassian project works the same way.

### Synced blocks and templates

- A synced block in a text shows its content in a frame with "Synced". When its source is in a work item you have, a copy of it shows that content too.
- "Unsync" at a copy turns it into normal text. Creating and changing a synced block opens the browser.
- `/` in the editor also lists templates: a few that come with Jirst, and your own. "Save as template" keeps what you selected.

### Plans

```
| Q1 launch   [Summary][Timeline][Program board][Calendar][Dependencies][Releases][Teams]  |
| Scenario: Hire two v    Filters v   (!) 4 warnings   [Schedule]   [Review changes 12]    |
| # Work              Team   Est  Dates           |  JAN          | FEB                    |
| 1 v ABC-7 Launch    -      34   3 Jan - 20 Feb  |  [//////////////////////]              |
| 2   v ABC-90 VAT    Money  13   3 Jan - 17 Jan  |  [======]                              |
```

- A plan takes work from boards, spaces and saved filters. Rules leave out types, statuses, versions, and work that was finished more than 30 days ago. You can also take out single work items.
- It shows every level, also those above epics, over all its spaces.
- **Nothing you change in a plan goes to Jira until you say so.** "Review changes" lists every change with the old and new value. Opening a work item in a plan shows a card of the plan, and changes there stay in the plan too. Save the ones you choose, or discard them. A saved change is an ordinary pending edit.
- **Scenarios** are several versions of the same plan next to each other. Each keeps its own changes, with its own colour.
- **Dates** come from fields you choose, then from the sprint or version if you turn that on, then from the children.
- **Teams** work in sprints or by the week. Each has a capacity, and the timeline shows how full each sprint or week is.
- **Schedule** gives work that has an estimate a place: by rank, after what blocks it, as soon as the team has room. You see the result first and accept it or not.
- **Warnings** say what can't be right, such as a child that ends after its parent.
- **Program board**: teams as rows, periods of a few weeks as columns. Drag work into a period.
- **Dependencies** draws who waits for whom. **Releases** sets versions of several spaces side by side. **Summary** and **Calendar** work as for a space, over the whole plan.
- Views, grouping, colours, columns, a picture and a CSV file.
- "Save to a file" keeps a copy that a colleague can open in Jirst.

## How it works

- `rows.rs` turns work items into rows with parents, groups and order. The list, the timeline and the plan all use it, so they order and filter the same way.
- `spans.rs` works out the start and end of each work item, and where each came from. The calendar, timeline and plan use it.
- Both are pure functions on the `Index`, as `board::build` is.
- Dragging a bar, a row or a line gives the same pending edits as changing the field in the panel. Two dates are two edits. Dragging a sprint or version waits for Jira's answer, as in part 3.
- A plan is a setting in the local copy. A scenario holds a list of steps, in the form that pending edits already have. The plan applies them to a copy of the index in memory, so no other screen sees them.
- Before saving a scenario, Jirst puts what is there now next to what you saw when you changed it. When those differ, the change is marked, and it isn't chosen by itself.
- Program boards, teams and capacities are part of the plan. Jira never gets them.

## Privacy and safety

- A plan saved to a file holds names, summaries of new work items and changes, without encryption. Jirst says so before it saves.
- Signing out deletes plans, saved views and your own templates with the local copy. The question before that names the plans and templates and offers "Save to a file" for a plan. "Copy again", when the local copy can't be opened, says that they are lost.
- A deleted plan stays in the trash for 60 days, as in Jira. One that can't be read is never written over.
- What a plan file calls a field or a person doesn't count. Jirst looks up the names by their ids, so "Review changes" shows what will really change.
- Opening a plan from a file changes nothing in Jira. Its changes go through "Review changes" like any other.
- A CSV file follows the rule of part 3 for texts that look like formulas.

## What the API can't do

Settled on 2026-12-24 with Atlassian's published API descriptions and the test site.

| Row | Finding | So |
|---|---|---|
| F064 Goals | Atlassian documents a [GraphQL API for goals](https://developer.atlassian.com/platform/goals/) that takes an API token at the site's own address. `goals_search`, `goals_create`, `goals_linkWorkItem` and `goals_unlinkWorkItem` are listed there | API |
| F204 Atlassian project | Documented next to goals, as a [GraphQL API for projects](https://developer.atlassian.com/platform/projects/). `projects_search`, `projects_addJiraWorkItemLink` and `projects_removeJiraWorkItemLink` are listed. Keeping a project and an epic in sync is done on Atlassian's side | API |
| F065 Synced blocks and templates | The document format has `bodiedSyncBlock`, with its content, and `syncBlock`, with only an id. Jira accepts both. Nothing documented creates a block or passes a change on to its copies. Templates have no API | Local. Showing, unsyncing and own templates here, the rest in the browser |
| F114 Plans | The API can list, create and change plans, but not their work, scenarios, views or program boards. It asks for a Jira administrator, and gives 403 on a site without Premium | Plans are Jirst's own (Jirst setting). An administrator can copy sources, rules, dates and teams from a Jira plan |
| F115 Scenarios, capacity, auto-schedule | No API | Local |
| F116 Program board | No API | Local |
| F015 Summary | No API for the page. "What happened lately" comes from the history that part 4 keeps | Local |
| F109, F112 View settings | No API for columns, grouping or saved views | Jirst's own |
| Which tabs a space has | `/project/{id}/features` lists summary, list, calendar and timeline. Business spaces give 400 | A tab shows unless Jira says it is off |

Also without an API: capacity per person (F203).

## Testing

- As in the earlier parts. On the test site, spaces BSVA (team-managed, board 19), BSVC (company-managed, scrum, board 22) and BSVB (business) belong to part 5.
- **The test site can't show Jira's own plans**, because it has no Premium. Copying one (part of F114) is tested against the fake Jira. Everything else of F114 to F116 is Jirst's own, and is tried on the test site.
- **No real synced block was seen**, because making one needs the browser. Showing one is tested with blocks sent through the API (F065).
- **Goals and Atlassian projects aren't on the test site** until someone opens them there once. That block waits for the owner.

## Decided

- **Plans live in Jirst, not in Jira.** The API gives no way to read what is in a Jira plan. A plan of our own also works for people without Premium. The price is that colleagues don't see it, except through a file.
- **The rules for scheduling are ours.** Jira's help describes the order and what counts, not the exact steps. The same plan can come out differently, so Jirst shows the result before anything changes.
- **Changing a synced block opens the browser.** The API would take the new text for the source, but nothing says that the copies follow. Two versions of a text that should be one is worse than a click.
- **No limit of 500 parents or 5,000 work items on a timeline**, which Jira has.
- **Saved views are only for you.** Writing them to a property of the space would share them, but it needs an administrator and Jira itself would never show them.
- **GraphQL only for goals and Atlassian projects.** Atlassian's gateway answers many more questions. Jirst uses only what Atlassian describes on a documentation page for that product, which these two have. This fits [ADR 0002](../../adr/0002-official-jira-apis-only.md).
