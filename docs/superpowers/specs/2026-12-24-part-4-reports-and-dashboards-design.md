# Jirst part 4: reports, dashboards and notifications

Status: planned in block B06. Terms are defined in [GLOSSARY.md](../../../GLOSSARY.md). The designs of [part 1](2026-12-23-part-1-boards-design.md), [part 2](2026-12-24-part-2-creating-and-editing-design.md) and part 3 hold here too, including their targets and what would make them a failure.

## Why

Reports answer how a sprint is going and when an epic will be done. Dashboards put such answers together. In Jira each chart loads by itself. Jirst has the work items on this computer, and with their history it can draw every chart from there. That same history tells what happened to your work while you were away.

## Goals

- Every report that Jira draws from work items, with the same numbers wherever Jira's help says how it counts.
- Jira's dashboards, with their gadgets filled from the local copy.
- You hear about work that needs you without a browser or email open.

| Action | Target |
|---|---|
| Open a report on a board of 10,000 work items, or change an option in it | under 200 ms |
| Open a dashboard with 12 gadgets | under 300 ms |
| Move the pointer over a chart | under 16 ms per frame |
| A desktop notification, after sync brought the change in | under 1 second |

## Not in part 4

- The summary of a space (F015, part 5).
- Everything that needs commits or deployments, because Jira doesn't let other apps read those (F100).
- New dashboards, space insights and the agents dashboard (F104, F171, F124).

## What you see

### Reports

```
+------------+------------------------------------------------------------------+
| Dashboards |  ABC board   [Board] [Backlog] [Reports] [Releases] [Components]  |
| ...        +------------------------------------------------------------------+
|            |  Reports > Burndown chart                                         |
|            |  Sprint [Sprint 12 v]  Count by [Story points v]   [Table] [...]  |
|            |  21 |\.                                                          |
|            |     |  \ . ___                                                   |
|            |     |___\___.  \__      grey: guideline                          |
|            |     |        ' .   |___  red: remaining work                     |
|            |   0 +------------------'-----                                    |
|            |     3 Jan        10 Jan       17 Jan                             |
|            |  Date      Work item  What happened         +    -    Left       |
|            |  3 Jan     8 items    Sprint start          21        21         |
|            |  4 Jan     ABC-114    Added to the sprint   3         24         |
+------------+------------------------------------------------------------------+
```

- A board has a tab "Reports". It lists the reports this board has, with what each one is for, in the groups Agile, Forecast, and Work items.
- A scrum board has: burndown chart, burnup chart, sprint report, velocity chart, cumulative flow diagram, control chart, epic report, epic burndown, version report and release burndown.
- A kanban board has the cumulative flow diagram and the control chart.
- A team-managed board has the burndown chart, burnup chart and velocity report when sprints are on, and always the cumulative flow diagram and cycle time report. That is what Jira's API lists for it.
- Every board also has the reports about work items: average age, created and resolved, pie chart, recently created, resolution time, group by, time since, time tracking, user workload, version workload and workload pie chart.
- Every chart can be shown as a table. Pointing at it shows the numbers of that moment. Clicking a point or bar lists the work items behind it.
- What you choose in a report is remembered per board, only for you.
- The deployment frequency report is in the list and opens in the browser.

| Report | Shows |
|---|---|
| Burndown chart | Work left in a sprint, step by step, with a guideline. The list below has every change: started, added, removed, done, reopened, estimate changed |
| Burnup chart | All work in the sprint and the finished part of it |
| Sprint report | The burndown chart, and the work items in four lists: completed, not completed, completed outside of the sprint, removed. A star marks what was added after the start |
| Velocity | Commitment and completed work of the last seven sprints, with the average |
| Cumulative flow | How many work items were in each column, day by day |
| Control chart | A dot for each work item with its time in the columns you choose, the rolling average and its spread |
| Cycle time | For team-managed boards: the median per week over 12 weeks, and each work item of a week |
| Epic report, version report | Total and completed work over time, with what has no estimate. The version report predicts the release date |
| Epic burndown, release burndown | A bar per sprint with completed, remaining and added work, and the sprints that are still needed |

### Insights

- "Insights" on a backlog: how the work planned for a sprint compares to the last five sprints, and the work types in it.
- "Insights" on a board: progress of the sprint, a small burndown chart, work items that need attention (stuck, blocked, flagged), time in each status, and progress per epic.

### Dashboards

- "Dashboards" in the sidebar lists yours, those shared with you, and the ones you starred.
- A dashboard has the same gadgets in the same places as in Jira, with their titles and colours.
- "Edit" lets you add gadgets, drag them to another place, rename, colour, set up and remove them. You can create, copy, rename, share and delete a dashboard.
- Every gadget that comes with Jira works, except the Service Management report. A gadget of an add-on shows its name and "Open in browser".
- **What a gadget shows** was set up in Jira or in Jirst. Jirst reads Jira's setup when it can. When it can't, the gadget asks what to show, with the parts it did understand filled in. What you set up in Jirst is kept with the gadget in Jira, so colleagues who use Jirst see it too. If you may not edit the dashboard, your setup is only for you. In the browser that gadget still has its own setup, and Jirst says so when you save.
- "View as wallboard" shows a dashboard full screen with large text, in your own theme or another one you choose. As in Jira, gadgets of the same colour below each other take turns. "Slide show" goes through several, 30 seconds each unless you change that, in order or shuffled.

### Notifications

- A bell in the header with the number of unread ones. It opens a list with Direct and Watching.
- Direct: work assigned to you, mentions of you, and comments on work that is assigned to you or that you reported.
- Watching: other changes to work you watch, are assigned to or reported.
- Changes to one work item are one row, with the last thing that happened. Opening the work item marks it as read. "Mark all as read" and "Only unread".
- Your own changes aren't there.
- Desktop notifications come for Direct while Jirst is running, unless that work item is open in front of you. A click opens it. Five or more at the same time become one.
- In Settings you choose per kind: in the list and on the desktop, only in the list, or not at all. "Mute" on a work item silences everything but a mention.
- "Open Jira's own list" is at the bottom, because what is read there and here isn't shared.

## How it works

- Sync keeps the history of each work item: status, sprint, estimates, versions, resolution and a few more. The first time it reads that in the background, newest first, and reports say so while it isn't complete. After that it comes along with every change.
- `Past` answers what a field was at a given moment. It starts at the value of now and goes back through the changes, because a value that was there when the work item was made has no entry of its own.
- Each report is a pure function: board, options, `Past` and the time in, numbers out. The screen only draws. Reports, gadgets and insights use the same functions, so they can't disagree.
- An edit that waits counts as a change made at that moment, so a burndown chart follows at once.
- A gadget with a query runs it like any other search: here when Jirst can, otherwise Jira answers and the gadget says when.
- Changes to dashboards wait for Jira's answer, as changes to sprints do in part 3. Dragging a gadget shows at once and goes back when Jira refuses.
- Notifications are worked out when sync saves a newer version of a work item. The first copy makes none.

## Privacy and safety

- A desktop notification can be read over your shoulder and stays in the notification centre of the system. "Show details on the desktop" turns off the summary and the text of comments. Then it only says what kind of thing happened.
- Signing out removes the notifications of Jirst from the desktop.
- Sharing a dashboard says who will see it before you save. A dashboard shows its viewers only what they may see themselves, and Jirst says that too.
- What Jirst stores with a gadget holds ids of filters, boards, spaces and fields, the text of an Introduction, and a query when you wrote one yourself. Everyone who can open the dashboard can read that, which Jirst says before you save a query. It never holds results.
- Text and links in an Introduction go through the same rules as other text from Jira. Html in it is shown as text, without scripts or remote pictures.

## What the API can't do

Settled on 2026-12-24 with Atlassian's published API descriptions and the test site.

| Row | Finding | So |
|---|---|---|
| F097 Cycle time report | Jira measures from the first commit to the deployment. Neither can be read | Measured from "In progress" to "Done", which the screen says, with a link to Jira's own |
| F100 Deployment frequency | The documentation has addresses to send deployments, and to read one if you know its pipeline, environment and number. That one gives 401 with an API token. There is no list | Browser |
| F101, F102 Dashboards | Reading, creating, copying, sharing and deleting are documented, and so are adding, moving and removing gadgets. Starring, the number of columns and restoring a deleted dashboard aren't | Stars are Jirst's own, and start with Jira's. The rest is F174, in the browser |
| F103 Gadgets | `config` of a gadget can be read. What is in it isn't documented. A property of our own works on Jira's gadgets | Read what we recognise, ask for the rest, store our own setup next to it |
| F104 New dashboards | Nothing in the REST descriptions or the public pages of the GraphQL API | Browser |
| F105 Wallboard | Its slide show settings have no API | Local |
| F106 Notifications | No API for Jira's list or what is read | Local |
| F171 Space insights | No API for its charts or how they are set up | Browser |

`GET /rest/agile/1.0/board/{id}/reports` lists the reports of a team-managed board. For a company-managed board it gives 400, so there the list comes from this design.

## Testing

- As in the earlier parts. On the test site, spaces BRPA (company-managed, scrum, board 20) and BRPB (team-managed, scrum, board 21) and dashboard 10001 belong to part 4.
- Jira's own charts can't be compared by a program, because their data has no public address. Reports are tested against timelines written out by hand from Jira's help, among them its own examples with numbers.
- The test site has one account. Changes by someone else come from the fake Jira, so F106 and F107 can only be shown on the test site with a setting for tests that also counts your own changes. The notes of their blocks say so.
- The time to first response gadget is about service spaces, which the test site doesn't have. It is tested against the fake Jira.

## Decided

- **All history is kept, for every work item.** Finding out which work items left a sprint needs the history of all candidates, and a search for that doesn't exist: once a work item is out, JQL can't find it by that sprint. Keeping it for the whole copy also makes gadgets and notifications work without asking.
- **Done is the last column of the board**, as Jira's help says for each of these reports, and not the status category. Insights and the cycle time report are the exceptions: the help says that insights go by category, and the cycle time report runs from the category "In progress" to the category "Done". A report that has no board, such as created and resolved, uses the resolution.
- **Jirst doesn't write Jira's `config`.** The address is documented, but not what belongs in it. A wrong guess would break the gadget for everyone who opens that dashboard in the browser. See [ADR 0002](../../adr/0002-official-jira-apis-only.md).
- **Work that was finished before it came into a sprint never counts as completed in it**, as Jira's help says. It does count in the commitment when it was there at the start, because the help says that is everything in the sprint at that moment.
- **Notifications only while Jirst runs.** Something that keeps running after you close the window needs a program at start-up, which people should choose. That can come later.
