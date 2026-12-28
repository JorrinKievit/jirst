# Jirst

A native desktop client for Jira Cloud and Confluence Cloud. It uses their own names, so anyone who knows them knows the words here.

## Language

**Site**:
One Atlassian Cloud address, such as `example.atlassian.net`, with the Jira and the Confluence on it.

**Space**:
A container of work items that share a key prefix. Jira called this a project, and its API still does. Confluence has spaces too: see **Confluence space**.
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
Something that happened to work or a page you are involved in, done by someone else. **Direct** ones ask for your attention, the others are about what you **watch** or what is yours.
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
A piece of text that shows in several descriptions and pages. One of them has its **source**, and the others a **copy** that follows it. Jirst shows both, and Atlassian changes them.

**Template**:
A piece of text to start from in the editor. A few come with Jirst, and the ones you save are only on this computer.

**Update**:
A newer version of Jirst itself. It downloads in the background and goes in at the next start.
_Avoid_: Upgrade, and version alone, which is something in Jira

**What's new**:
What changed in each version of Jirst, in the app and on GitHub.
_Avoid_: Changelog, release notes. Releases are a screen of Jira

**Local copy**:
Everything Jirst has stored from a site on this computer.
_Avoid_: Cache

**Pending edit**:
A change made in Jirst that Jira or Confluence has not confirmed yet. That includes a new work item, which has no key until then, and a page that was just published.

**Agent**:
An account that works on a work item by itself after someone assigns it, mentions it or moves the work item to its column. It is in the lists of people with the word "Agent".
_Avoid_: Bot, AI, assistant

**Agent session**:
One time that an agent works on a work item. It is working, needs input, finished or failed. On screen it is what the agent does, such as "Robin: Working".
_Avoid_: Run, job, conversation

## Confluence

**Side**:
Jira or Confluence, the two halves of the window. One is on the screen, and the switch at the top of the sidebar goes to the other.
_Avoid_: Mode, product, app

**Tab**:
A place that stays open in the window: a screen, or one work item with the whole width. It keeps its own way back, panel and scroll position. The parts of a space, such as "Backlog" and "Timeline", are called tabs in Jira too. In code the tabs of the window are `window_tabs`.
_Avoid_: Window, page

**Confluence space**:
A container of content in Confluence, with a name, a key, an overview and a content tree. On the Confluence side of the screen it says "space", in code `wiki::Space`. It is unrelated to a space in Jira, unless someone chose it as the docs of one.

**Docs**:
The tab of a space in Jira with the content tree of a Confluence space. You choose which one, on this computer.
_Avoid_: Pages, its old name in Jira

**Content**:
Anything in the content tree of a Confluence space or in its blog: a page, live doc, blog post, folder, whiteboard, database, smart link or slides.

**Page**:
A text that people edit and then publish. Readers see the last published version.
_Avoid_: Document, article

**Live doc**:
A text without a publish step: what someone types is in Confluence soon after they stop, and everyone sees it. In Jirst it opens for editing, unless you choose **Only read**.

**Blog post**:
A page that belongs to a date and has no place in the tree.

**Overview**:
The home page of a Confluence space.
_Avoid_: Homepage. Only the API calls it that

**Content tree**:
The content of a Confluence space as parents and children, in an order that everyone shares.
_Avoid_: Page tree

**Shortcut**:
A page, space or address that someone keeps above the content tree of a Confluence space. Only they see it, on this computer. In Confluence shortcuts are for everyone in the space.

**Folder**:
A place in the content tree with only a title.

**Smart link**:
A link that shows the title of what it goes to, inside the text, as a card or as an embed. It can also be content itself, with a place in the tree. The API calls that one an embed.

**Draft**:
A page that was never published, or changes to a published one that nobody else reads yet, which are its **unpublished changes**. In Jirst both are on this computer until you publish. A live doc is a draft too until Confluence has it.
_Avoid_: Pending edit, which is on its way to Confluence

**Publish**:
To make a draft the version that everyone reads. Confluence calls it Update for a page that was published before.

**Version**:
In Confluence, one published state of a page, with a number and perhaps a comment. In Jira the word means something else, see above.

**Macro**:
A block in a page that Confluence or an app works out, such as a list of the pages below it. A macro with a **body** has text inside.
_Avoid_: Extension, which is its name in ADF. A gadget is on a dashboard

**Presenter mode**:
A page that fills the screen, for a room full of people. It goes a **part** at a time: a heading with what is below it, a table, columns, or what follows a rule.
_Avoid_: Slide show, which is several dashboards in turn

**Layout**:
Two to five columns next to each other in a page. On the screen it is called "Columns".
_Avoid_: Section, which is its name in ADF. A column of a board or a table is something else

**Block**:
What stands on a page by itself or in a column, such as a paragraph, a whole list or a table. It has one handle, and is moved, copied and turned into another kind as one.
_Avoid_: Element. A block of the plan for building Jirst is something else

**Excerpt**:
A part of a page that has a macro around it so that other pages can show it.

**Content properties**:
A table in a page with a name and a value per row, which a report on another page collects.

**Page status**:
A name and a colour at the top of a page, such as "In progress". A **status** inside the text is only a coloured word.

**Label**:
A word on content to find it by. On a space it is a **category**.

**Role**:
What someone, a group or everyone on the site may do in a Confluence space, such as "Viewer". Confluence has a fixed list, and the names are in the language of the account. The **administrator** of a space has the role that can change the space itself. Older sites have separate permissions in its place.

**Footer comment**:
A comment below a page. An **inline comment** is about a piece of its text, which has its colour until someone **resolves** it.
_Avoid_: General comment

**Watch**, **Star**, **Like**:
To hear about changes, to find something back yourself, and to tell the author that it was good.

**Restriction**:
A rule on content about who may see or edit it, on top of what its space allows. The content below it follows what it says about seeing.

**Archive** and **Trash**:
Archived content is out of the tree and stays readable. Content in the trash is gone unless someone restores it.

**Database**:
Content that is a table of **entries** with typed **fields**. Its **views** in Jirst are Jirst's own.
_Avoid_: Row and column, except for the table layout

**Action item**:
A line with a box in the text of a page, for someone to do. A list of them is called **Tasks**, as in Confluence, and there each one is a task.
_Avoid_: To-do, checkbox

**CQL**:
The query language of Confluence, as JQL is the one of Jira.

**Confluence template**:
A text to start a page from. It belongs to a Confluence space, to the whole site, or comes with Confluence as part of a **blueprint**. It can have **variables**, which are asked first and filled in, and **instructions**, which only show while you edit. The templates of the editor are something else, see **Template**.
