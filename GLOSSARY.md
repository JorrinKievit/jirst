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

**Request**:
A work item in a service space that a customer asked for. The customer can read its normal comments. Other work items in such a space aren't requests, and no customer sees them.
_Avoid_: Customer request

**Internal note**:
A comment on a request that the customer can't read. The other kind is a **reply to customer**.
_Avoid_: Private comment

**Flag**:
A mark that something is important or blocked. Everyone sees it.

**Work log**:
The time people logged on a work item. One **entry** is by one person for one stretch of time.

**Rank**:
The manual order of work items, shared by everyone on the site.
_Avoid_: Priority, position

**Backlog**:
The work items of a board that nobody has planned yet. The screen with that name also shows the sprints, or the first work on a kanban board.

**Sprint**:
A period in which a team does a chosen set of work items. It is future, active or closed. Several boards can show the same one.
_Avoid_: Iteration

**Version**:
A set of work items of one space that go out together. It is unreleased, released or archived. The screen that lists them is called Releases, as in Jira.
_Avoid_: Release, fix version. Only the name of Jira's field is "Fix version"

**Component**:
A named part of a space, such as "Quotes", that work items can belong to.

**Filter**:
A JQL query that someone saved in Jira under a name. It has an owner, and can be shared.
_Avoid_: Saved search. Don't confuse it with a custom filter, which belongs to a board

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

**Dependency**:
A "blocks" link between two work items: the second can start when the first is done.

**Plan**:
A view of work from several boards, spaces and filters over time. It belongs to Jirst, on this computer. Jira has plans too, but Jirst can't read what is in them.
_Avoid_: Roadmap

**Scenario**:
One version of the changes in a plan that aren't saved to Jira yet. A plan has one or more.

**Period**:
The time a team plans in: one of its sprints, or a week. A program board has periods of its own, of a few weeks each.
_Avoid_: Iteration, increment

**Program board**:
The part of a plan with teams as rows and periods as columns.

**Goal**:
Something the company wants to reach, from Atlassian Goals, that work items can be linked to.

**Service goal**:
A time within which a request has to be answered or solved, set by its service space. It is **met** or **missed** once the request is done. Jira calls it an SLA.

**Atlassian project**:
A piece of work that people post updates about in Atlassian Projects. A work item has at most one.
_Avoid_: Project alone, which is Jira's old word for a space

**Format rule**:
A condition that colours a row or cell of a list.

**Synced block**:
A piece of text that shows in several descriptions. One of them has its **source**, and the others a **copy** that follows it. Jirst shows both, and Jira changes them.

**Template**:
A piece of text to start from in the editor. A few come with Jirst, and the ones you save are only on this computer.

**Local copy**:
Everything Jirst has stored from a site on this computer.
_Avoid_: Cache

**Pending edit**:
A change made in Jirst that Jira has not confirmed yet. That includes a new work item, which has no key until then.
