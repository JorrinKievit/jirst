# Feature map

The features of Jira and Confluence and where they go in Jirst, based on the topics in their public help. Parity is reached when every row outside "Browser" is done.

Parts: 1 boards, work items and search. 2 creating and editing. 3 backlog, sprints and filters. 4 reports, dashboards and notifications. 5 timeline, calendar, list and plans. Confluence: 6 finding and reading. 7 writing and working together. 8 databases, templates, export, notifications and spaces.

Where the data comes from:

| Source | Meaning |
|---|---|
| API | The official API of Jira or Confluence has it |
| Local | Jirst works it out from its local copy |
| Jirst setting | The API doesn't share it, so you set it in Jirst |
| Check | We don't know yet if the official API has it. Find out first |
| Browser | Opens in Jira or Confluence |

## Picking up a feature

Features are built in blocks, listed in [blocks.md](blocks.md) and, for Confluence, [confluence-blocks.md](confluence-blocks.md). [swarm.md](swarm.md) says how to take one and when a row is `done`. If you find something missing, add a row here.

## Foundation

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F001 | Empty window that builds and runs on Windows | 1 | Local | done |  |
| F002 | Sign in with an API token | 1 | API | done |  |
| F003 | Encrypted local copy | 1 | Local | done |  |
| F004 | First copy of a site | 1 | API | done |  |
| F005 | Fetch changes and remove what is gone | 1 | API | done |  |
| F006 | JQL engine | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/jql-operators/) |
| F007 | Compare JQL answers with Jira | 1 | API | done |  |
| F008 | Pending edits, conflicts and undo | 1 | Local | done |  |

## Navigation

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F009 | Sidebar with spaces and boards | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/switch-between-projects-and-boards/) |
| F010 | Starred and recent boards | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/navigate-to-your-work/) |
| F011 | Command palette | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-command-palette/) |
| F012 | Keyboard shortcuts | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-keyboard-shortcuts/) |
| F013 | Personal settings | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-your-jira-personal-settings/) |
| F014 | For you page | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-for-you-page/) |
| F015 | Space summary | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-summary-view/) |
| F306 | Tabs in the window, for Jira and Confluence | 9 | Local | done | - |

## Boards

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F016 | Kanban board with columns and statuses | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-a-jira-software-board/) |
| F017 | Active sprints on a scrum board | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-active-sprints/) |
| F018 | Column limits | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/configure-columns/) |
| F019 | Custom filters | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/configure-quick-filters/) |
| F020 | Assignee, epic, label and work type filters | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/show-or-hide-issues-on-your-board/) |
| F021 | Swimlanes, including JQL | 1 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/configure-swimlanes/) |
| F022 | Card colours | 1 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/customize-cards/) |
| F023 | Drag to another status | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/transition-an-issue/) |
| F024 | Drag to change rank | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/rank-an-issue/) |
| F025 | Extra fields on cards | 2 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/customize-cards/) |
| F026 | Card covers | 2 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/customize-card-covers/) |
| F027 | Days in column | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/customize-cards/) |
| F028 | Flag a work item | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/flag-an-issue/) |
| F029 | Move several cards at once | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/change-the-status-of-multiple-issues/) |
| F030 | Create a card on the board | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-edit-and-delete-work-items-on-the-board/) |
| F031 | Stand-up mode | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/run-a-standup-meeting-in-jira/) |
| F032 | Create a board from a filter | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-a-board-based-on-filters/) |
| F126 | Search on the board | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/show-or-hide-issues-on-your-board/) |
| F132 | Linked work items on cards | 2 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/link-issues/) |
| F127 | Profile pictures | 2 | API | done |  |
| F128 | Filter panel with every field | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-custom-filters-in-team-managed-projects/) |
| F138 | Full screen board, backlog, timeline and plan | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/customize-your-view-of-the-board-and-backlog/) |
| F139 | Delete a board | 3 | API | done |  |
| F033 | Change columns, limits and custom filters | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/configure-columns/) |

## Work items

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F034 | View a work item | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-a-work-item/) |
| F035 | Change status, with required fields | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/transition-an-issue/) |
| F036 | Change assignee | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/edit-the-assignee-of-an-issue-with-your-keyboard/) |
| F037 | Comments in service spaces | 2 | API | done |  |
| F038 | Comments and mentions | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F039 | View images and attachments | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/download-an-attachment-from-an-issue/) |
| F040 | Create a work item or sub-task | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-a-work-item-and-a-subtask/) |
| F041 | Edit summary and description | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/update-a-work-items-details/) |
| F042 | Edit all other fields | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/update-a-work-items-details/) |
| F043 | Upload and delete attachments | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/add-an-attachment-to-an-issue/) |
| F044 | View child items and links | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/link-issues/) |
| F045 | Link work items | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/link-issues/) |
| F046 | Web links | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/link-issues/) |
| F047 | Change child items and parent | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/customize-the-child-work-item-table/) |
| F048 | History | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-the-different-types-of-activity-on-an-issue/) |
| F049 | Log time | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/log-time-on-an-issue/) |
| F050 | Watch and vote | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F051 | Share by email | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F052 | Clone | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/clone-an-issue/) |
| F053 | Change work type or move to another space | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/move-multiple-issues/) |
| F054 | Delete | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/delete-an-issue-with-your-keyboard/) |
| F055 | Archive | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/archive-an-issue/) |
| F056 | Edit several at once | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/edit-multiple-issues-at-the-same-time/) |
| F057 | Estimate | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/estimate-an-issue/) |
| F058 | Security level | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-change-a-work-items-security-level/) |
| F059 | Classification | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/classify-an-issue/) |
| F060 | Rich text editor shortcuts and Markdown | 2 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/markdown-and-keyboard-shortcuts/) |
| F205 | Tick a task in a description or comment while reading it | 2 | API | done |  |
| F061 | Arrange fields on the work item | 2 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/personalize-the-fields-layout-on-your-work-view/) |
| F062 | Branches, commits and pull requests | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-development-information-for-an-issue/) |
| F063 | Smart links and Confluence pages | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/link-a-confluence-page-to-an-epic/) |
| F064 | Goals | 5 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/link-issues-to-goals-in-the-issue-view/) |
| F204 | Atlassian project field | 5 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-the-atlassian-project-field-in-jira/) |
| F065 | Synced blocks and block templates | 5 | Local | done | No block made by Jira itself was seen. [page](https://support.atlassian.com/jira-software-cloud/docs/create-and-manage-synced-blocks/) |
| F129 | Reply in a comment's thread | 2 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F130 | Reactions on comments | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F131 | Download all attachments | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/download-an-attachment-from-an-issue/) |
| F133 | Split a work item | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-a-work-item-and-a-subtask/) |
| F134 | Rename an attachment | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/add-an-attachment-to-an-issue/) |
| F135 | Edit and delete comments of others | 2 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F136 | Copy a link to a comment or work log entry | 2 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/watch-share-and-comment-on-a-work-item/) |
| F137 | List of archived work items | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/archive-an-issue/) |
| F066 | Approvals | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-approvals/) |
| F067 | Live editing with others | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/collaborate-in-real-time/) |

## Search and filters

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F068 | Text search | 1 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/search-for-work-items-using-the-text-field/) |
| F069 | Saved filters in the command palette | 1 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-filters/) |
| F070 | All-work list | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-new-jira-work-item-search-experience/) |
| F071 | JQL editor with suggestions | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-advanced-search-with-jira-query-language-jql/) |
| F072 | Basic filter builder | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/search-for-work-items-in-jira/) |
| F073 | Choose and sort columns | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/change-the-view-of-search-results/) |
| F074 | Create, edit and share filters | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/save-your-search-as-a-filter/) |
| F075 | Starred filters | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-filters/) |
| F076 | Export results to CSV | 3 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/export-search-results/) |
| F143 | Subscribe to a filter and mail results | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-filters/) |
| F144 | Export to Word, XML, RSS, Google Sheets, print and forms | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/export-search-results/) |

## Backlog and sprints

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F077 | Scrum backlog | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-your-scrum-backlog/) |
| F078 | Kanban backlog | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-your-kanban-backlog/) |
| F079 | Create and edit sprints | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-sprints-in-company-managed-projects/) |
| F080 | Start and complete sprints | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/complete-a-sprint/) |
| F081 | Delete sprints | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/delete-a-sprint/) |
| F140 | Reopen a sprint | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/reopen-a-sprint/) |
| F082 | Reorder sprints | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/reorder-a-sprint-in-a-company-managed-project/) |
| F083 | Parallel sprints | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-parallel-sprints/) |
| F084 | Move work items between sprints | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/add-issues-to-an-active-sprint/) |
| F085 | Epic panel | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-epics-in-a-scrum-project/) |
| F086 | Version panel | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/configure-versions-in-a-scrum-project/) |
| F145 | Colour and finish epics | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-epics-in-a-scrum-project/) |
| F087 | Backlog insights | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/understand-backlog-insights-in-company-managed-projects/) |
| F170 | Board insights | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/understand-insights-on-the-board-in-company-managed-projects/) |

## Releases and components

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F088 | Release list and progress | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-the-release-page-to-check-the-progress-of-a-version/) |
| F089 | Create, edit and release versions | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/release-your-teams-work-in-versions/) |
| F090 | Components | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-a-projects-components/) |
| F141 | Related work and release notes | 3 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-a-version-in-a-classic-project/) |
| F142 | Approvals, warnings, release stages and the text section of a release. Related work without an address, or with a work item of its own | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/use-the-release-page-to-check-the-progress-of-a-version/) |

## Reports and dashboards

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F091 | Burndown chart | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-burndown-chart/) |
| F092 | Burnup chart | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-burnup-chart/) |
| F093 | Sprint report | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-sprint-report/) |
| F094 | Velocity chart | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-velocity-chart/) |
| F095 | Cumulative flow diagram | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-cumulative-flow-diagram/) |
| F096 | Control chart | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-control-chart/) |
| F097 | Cycle time report | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-your-cycle-time-report/) |
| F098 | Epic report and burndown | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-epic-report/) |
| F099 | Version report and release burndown | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-the-version-report/) |
| F100 | Deployment frequency report | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/view-and-understand-your-deployment-frequency-report/) |
| F101 | View dashboards | 4 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-a-classic-jira-dashboard/) |
| F102 | Create and edit dashboards | 4 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-and-edit-dashboards/) |
| F103 | Built-in gadgets | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/add-edit-and-manage-widgets-and-gadgets/) |
| F104 | New dashboards | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-a-new-dashboard/) |
| F105 | Wallboard | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/set-up-a-wallboard/) |
| F172 | Reports about work items: ages, created and resolved, pie chart, group by, time since | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/generate-a-report/) |
| F173 | Time tracking and workload reports | 4 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/generate-a-report/) |
| F171 | Space insights | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-space-insights/) |
| F174 | Change the columns of a dashboard, restore a deleted one | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/create-and-edit-dashboards/) |
| F175 | Starred dashboards | 4 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-a-classic-jira-dashboard/) |

## Notifications

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F106 | Assigned, mentioned and watched updates | 4 | Local | done | Changes by someone else were only tried against the fake Jira |
| F107 | Desktop notifications | 4 | Local | done | Changes by someone else were only tried against the fake Jira |
| F108 | Jira's own notification list | - | Browser | - |  |

## Other views

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F109 | List | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-list-view/) |
| F200 | Saved views of a list, timeline or plan | 5 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/save-and-share-views-from-your-list/) |
| F110 | Format rules | 5 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-format-rules/) |
| F111 | Calendar | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-calendar/) |
| F112 | Timeline | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-timeline-and-how-do-i-use-it/) |
| F113 | Dependencies on the timeline | 5 | API | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-or-remove-dependencies-on-your-timeline/) |
| F201 | Picture of a timeline or plan | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/create-a-static-image-of-your-plan/) |
| F114 | Plans | 5 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-advanced-roadmaps/). Copying a plan from Jira was only tried against the fake Jira |
| F115 | Plan scenarios, capacity and auto-schedule | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-scenarios-in-advanced-roadmaps/) |
| F116 | Program board | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-does-the-program-board-show/) |
| F202 | Summary, calendar, dependencies and releases of a plan | 5 | Local | done | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-the-summary-view-of-your-plan/) |
| F203 | Capacity per person across the site | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/plan-individual-capacity-for-your-team/) |
| F117 | Docs in a space | 8 | Jirst setting | done | [page](https://support.atlassian.com/jira-software-cloud/docs/use-docs-in-jira-cloud/) |
| F118 | Forms | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-forms-and-what-can-they-do/) |
| F119 | Development and deployments pages | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-development-in-jira-cloud/) |

## Stays in the browser

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F120 | Space settings, workflows and permissions | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-and-administer-team-managed-projects/) |
| F121 | Automation | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/add-rules-to-your-team-managed-board/) |
| F122 | Marketplace add-ons | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-atlassian-marketplace-apps-in-team-managed-projects/) |
| F123 | Import from CSV and other tools | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/import-data-into-jira/) |
| F124 | Agents on boards and work items: see, assign and mention them ([plan](superpowers/plans/2026-12-28-agents.md)) | 2 | API | busy | [page](https://support.atlassian.com/jira-software-cloud/docs/work-with-ai-agents-in-jira/) |
| F305 | Rovo chat, setting agents up and stopping them | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/work-with-ai-agents-in-jira/) |
| F125 | Slack, Teams and Gmail connections | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/use-jira-cloud-with-other-applications/) |

## Confluence: the base

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F206 | Confluence next to Jira in the same window | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/improved-confluence-navigation/) |
| F207 | Local copy of Confluence, changes and removals | 6 | API | done |  |
| F208 | CQL engine | 6 | Local | done |  |
| F209 | Pending edits, writing offline and conflicts of pages | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/edit-content-offline/) |
| F210 | Open an address of Confluence in Jirst | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-links-and-anchors/) |

## Confluence: finding your way

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F211 | Space with its content tree | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/decide-how-you-see-pages-in-a-space/) |
| F212 | Other orders of the tree, search by title and hover card | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/decide-how-you-see-pages-in-a-space/) |
| F213 | Home, recent and starred | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-home-to-jump-into-work-and-see-whats-happening/) |
| F214 | All spaces, categories and archived spaces | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/navigate-spaces/) |
| F215 | Overview and blog of a space | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/set-up-your-space-homepage/) |
| F216 | Shortcuts of a space and your own order of the sidebar | 6 | Jirst setting | done | [page](https://support.atlassian.com/confluence-cloud/docs/what-is-the-new-navigation-in-confluence/) |
| F217 | Keyboard shortcuts of Confluence | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/keyboard-shortcuts-markdown-and-autocomplete/) |
| F218 | Quick search | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/search-for-pages-and-posts/) |
| F219 | Advanced search with filters | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/confluence-search-syntax/) |
| F220 | Browse labels | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-labels-to-organize-your-content/) |
| F221 | People, groups and profiles | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/search-the-people-directory/) |

## Confluence: reading

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F222 | Read a page, live doc or blog post | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/view-a-page/) |
| F223 | Layouts, panels, tables and other elements | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-elements-into-a-page/) |
| F224 | Pictures, video and files in a page | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/display-files-and-images/) |
| F225 | Smart links as text, card or embed | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/get-started-with-smart-link-embeds/) |
| F226 | Open a link in a side panel | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/view-content-in-a-side-panel/) |
| F227 | Details of a page | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/get-to-know-the-new-and-simplified-content-layout/) |
| F228 | Read time and views | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/view-insights-on-pages/) |
| F229 | Synced blocks in a page | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/reuse-content-with-synced-blocks/) |
| F230 | Related pages | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/discover-relevant-content-with-related-pages/) |
| F231 | Presenter mode | 8 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/present-your-page-with-presenter-mode/) |
| F232 | Versions: read, compare, restore and delete | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-edit-and-publish-a-page/) |

## Confluence: macros

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F233 | Contents, anchors and navigation | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-macros-to-add-navigation-on-confluence-pages/) |
| F234 | Lists of pages | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-macros-to-show-confluence-content-on-pages/) |
| F235 | Excerpts, included pages and content properties | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-the-page-properties-report-macro/) |
| F236 | People, labels and spaces | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-the-contributors-macro/) |
| F237 | Task and decision reports | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-the-task-report-macro/) |
| F238 | Files, video and web pages | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-macros-to-include-media-on-confluence-pages/) |
| F239 | Charts | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/charts-and-connected-data/) |
| F240 | Jira work items and charts in a page | 6 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-the-jira-issues-macro/) |
| F241 | Old macros and macros of apps | 6 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/legacy-editor-content-in-the-cloud-editor/) |

## Confluence: writing

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F242 | Create a page, live doc or blog post | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-and-edit-content/) |
| F243 | Drafts and unpublished changes | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-edit-and-publish-a-page/) |
| F244 | Publish with a version comment | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-edit-and-publish-a-page/) |
| F245 | Edit layouts, alignment, indents and text size | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-and-manage-layouts/) |
| F246 | Insert menu, block menu and Markdown | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/transform-content-with-the-block-menu/) |
| F247 | Edit tables in full | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/simplify-data-with-tables/) |
| F248 | Make a chart from a table | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/charts-and-connected-data/) |
| F249 | Edit pictures and files in a page | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/work-with-images-videos-and-files/) |
| F250 | Links to pages and headings, and pages that do not exist yet | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/insert-and-manage-links-on-your-pages/) |
| F251 | Insert and set up macros | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/what-are-macros/) |
| F252 | Find and replace | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-edit-and-publish-a-page/) |
| F253 | Emoji, header image and width of a page | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/make-your-page-and-its-title-more-memorable/) |
| F254 | Page status | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/add-a-status-to-your-page-or-blog/) |
| F255 | Action items and your tasks | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/add-action-items-and-mentions/) |
| F256 | Live docs | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-and-collaborate-in-real-time-with-live-docs/) |

## Confluence: working together

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F257 | Footer comments | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/comment-on-pages-and-blog-posts/) |
| F258 | Inline comments | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/comment-on-pages-and-blog-posts/) |
| F259 | Likes | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/add-a-reaction-to-any-content/) |
| F260 | Watch and star | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/watch-pages-spaces-and-blogs/) |
| F261 | Restrictions | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/add-or-remove-page-restrictions/) |
| F262 | Owner and classification | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/transfer-ownership-of-your-content-item/) |
| F263 | Copy a link, or share it by email | 7 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/share-confluence-content/) |
| F264 | Files of a page, with their versions | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/manage-uploaded-files/) |
| F265 | Labels | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-labels-to-organize-your-content/) |

## Confluence: organising

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F266 | Move, reorder and copy | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/move-copy-and-hide-pages/) |
| F267 | Trash, restore and delete | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/delete-restore-or-purge-a-page/) |
| F268 | Archive | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/archive-pages/) |
| F269 | Folders and smart links in the tree | 7 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-folders-to-organize-your-work/) |
| F270 | Change many pages at once | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/manage-your-content-tree/) |
| F271 | Create and set up a space | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-a-space/) |
| F272 | People and roles of a space | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/add-change-or-remove-peoples-access-from-your-space/) |

## Confluence: databases, templates and the rest

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F273 | Read a database, with views of your own | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/database-views/) |
| F274 | Calculations and export of a database | 8 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/perform-simple-calculations-on-your-data/) |
| F275 | Add and change entries of a database | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-and-edit-databases/) |
| F276 | Start from a template | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-a-page-from-a-template/) |
| F277 | Make and change templates | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/create-a-template/) |
| F278 | Export to PDF, Word, HTML and Markdown | 8 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/export-content-to-word-pdf-html-and-xml/) |
| F279 | Import Word, HTML and Markdown | 8 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/import-content-into-confluence-cloud/) |
| F280 | Notifications about pages | 8 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/view-your-notifications/) |
| F281 | Create work items from a page | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-jira-and-confluence-together/) |
| F282 | Jira work of a page | 8 | Local | done | [page](https://support.atlassian.com/confluence-cloud/docs/use-jira-and-confluence-together/) |

## Confluence: stays in the browser

Most of these have no API that Atlassian documents. Public spaces, custom roles, the admin key, the audit log and redaction have one, and are left out on purpose: they are for administrators, and a mistake there shows or removes a lot. F304 is here because of its number.

| ID | Feature | Part | Source | Status | Confluence help |
|---|---|---|---|---|---|
| F283 | Typing together in one page, and who is there | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/create-and-collaborate-in-real-time-with-live-docs/) |
| F284 | What is on a whiteboard | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/confluence-whiteboards/) |
| F285 | Slides | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/create-ai-generated-slides-with-rovo/) |
| F286 | Fields and stored views of a database, deleting entries, and importing | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/database-fields/) |
| F287 | Scheduled publishing, and turning a published page into a live doc or blog post | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/create-edit-and-publish-a-page/) |
| F288 | Make a synced block | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/create-and-use-synced-blocks/) |
| F289 | Cards, carousels, spotlights, Assets and the roadmap planner | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/display-beautiful-dynamic-content-on-your-page-with-cards/) |
| F290 | Reactions other than a like | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/add-a-reaction-to-any-content/) |
| F291 | Rename a folder, whiteboard, database or smart link, and restore from the archive | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/restore-archived-pages-to-the-page-tree/) |
| F292 | Access links, guests, public spaces and access requests | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/share-content-outside-your-space-with-access-links/) |
| F293 | Approvals | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/request-and-manage-approvals-in-confluence/) |
| F294 | Insights per reader and per space | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/view-analytics-to-see-how-content-is-performing/) |
| F295 | Team Calendars | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/use-team-calendars-for-confluence/) |
| F296 | Company Hub | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/use-company-hub-to-deliver-key-information-to-employees/) |
| F297 | Questions | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/use-questions-for-confluence/) |
| F298 | Rovo, audio and agents | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/atlassian-intelligence-features-in-confluence-cloud/) |
| F299 | Automation | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/what-is-confluence-automation/) |
| F300 | Logo, watermark and features of a space, redaction, and export or import of a whole one | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/space-administration/) |
| F301 | RSS feeds, email settings and following people | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/build-an-rss-feed/) |
| F302 | Slack, Teams, Trello and Loom | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/use-confluence-with-other-applications/) |
| F303 | Site administration, custom roles, admin key, audit log and your account | - | Browser | - | [page](https://support.atlassian.com/confluence-cloud/docs/administer-confluence-cloud-sites/) |
| F304 | Theme and default classification of a space | 8 | API | done | [page](https://support.atlassian.com/confluence-cloud/docs/apply-a-theme-to-a-space/) |
