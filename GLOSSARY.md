# Jirst

A native desktop client for Jira Cloud. It uses Jira's own names, so anyone who knows Jira knows the words here.

## Language

**Site**:
One Jira Cloud address, such as `example.atlassian.net`, with everything in it.

**Space**:
A container of work items that share a key prefix. Jira called this a project, and its API still does.
_Avoid_: Project

**Work item**:
Anything tracked in Jira that has a key, whatever its work type.
_Avoid_: Issue, ticket

**Work type**:
The kind of a work item, such as Epic or Sub-task. Each site defines its own, and a site can have a work type that is itself called "Work item".
_Avoid_: Issue type

**Status**:
Where a work item is in its workflow.

**Transition**:
A move from one status to another that the workflow allows. It can ask for extra fields.

**Board**:
A view of work items as cards in columns. It belongs to Jira, so everyone who opens it gets the same columns.

**Column**:
A named group of statuses on a board. It can hold several, or none.
_Avoid_: Lane, status

**Swimlane**:
A horizontal group of cards across a board's columns, for example per assignee or per JQL query.
_Avoid_: Row, group

**Custom filter**:
A named JQL query on a board that narrows the cards shown. It belongs to the board. Jira called this a quick filter, and its API still does.
_Avoid_: Quick filter

**Parent**:
The work item one level up, such as the epic of a story or the story of a sub-task. The one below is its **child item**.
_Avoid_: Epic link, main task

**Linked work item**:
A work item with a named relation to another one, such as "blocks". A **web link** goes to an address outside the site.

**Flag**:
A mark that something is important or blocked. Everyone sees it.

**Work log**:
The time people logged on a work item. One **entry** is by one person for one stretch of time.

**Rank**:
The manual order of work items, shared by everyone on the site.
_Avoid_: Priority, position

**History**:
What changed on a work item, when and by whom. Jira's API calls it a changelog.
_Avoid_: Changelog, audit log

**Estimate**:
How much work a work item is, in the field its board uses for that, such as story points.
_Avoid_: Statistic, points

**Dashboard**:
A page of gadgets that belongs to Jira. It can be shared.

**Gadget**:
One block on a dashboard. Its **setup** is what it shows, such as a filter and a field.
_Avoid_: Widget

**Notification**:
Something that happened to work you are involved in, done by someone else. **Direct** ones ask for your attention, the others are about work you **watch**.
_Avoid_: Alert

**Local copy**:
Everything Jirst has stored from a site on this computer.
_Avoid_: Cache

**Pending edit**:
A change made in Jirst that Jira has not confirmed yet. That includes a new work item, which has no key until then.
