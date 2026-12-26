# Feature map

Jira's features and where they go in Jirst, based on the topics in Jira's public help. The live site has not been checked for missing ones yet. Parity is reached when every row outside "Browser" is done.

Parts: 1 boards, work items and search. 2 creating and editing. 3 backlog, sprints and filters. 4 reports, dashboards and notifications. 5 timeline, calendar, list and plans.

Where the data comes from:

| Source | Meaning |
|---|---|
| API | Jira's official API has it |
| Local | Jirst works it out from its local copy |
| Jirst setting | The API doesn't share it, so you set it in Jirst |
| Check | We don't know yet if the official API has it. Find out first |
| Browser | Opens in Jira |

## Picking up a feature

Features are built in blocks, listed in [blocks.md](blocks.md). [swarm.md](swarm.md) says how to take one and when a row is `done`. If you find something missing, add a row here.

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
| F064 | Goals | 5 | API | todo | [page](https://support.atlassian.com/jira-software-cloud/docs/link-issues-to-goals-in-the-issue-view/) |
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
| F117 | Docs in a space | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/use-docs-in-jira-cloud/) |
| F118 | Forms | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-are-forms-and-what-can-they-do/) |
| F119 | Development and deployments pages | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/what-is-development-in-jira-cloud/) |

## Stays in the browser

| ID | Feature | Part | Source | Status | Jira help |
|---|---|---|---|---|---|
| F120 | Space settings, workflows and permissions | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-and-administer-team-managed-projects/) |
| F121 | Automation | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/add-rules-to-your-team-managed-board/) |
| F122 | Marketplace add-ons | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/manage-atlassian-marketplace-apps-in-team-managed-projects/) |
| F123 | Import from CSV and other tools | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/import-data-into-jira/) |
| F124 | Rovo and coding agents | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/work-with-ai-agents-in-jira/) |
| F125 | Slack, Teams and Gmail connections | - | Browser | - | [page](https://support.atlassian.com/jira-software-cloud/docs/use-jira-cloud-with-other-applications/) |
