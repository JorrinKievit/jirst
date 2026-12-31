# What's new in Jirst

What changed for people who use Jirst, newest first. It is in the app, and is the text of each release on GitHub.
Whoever changes something that people notice adds a line under "Next". `scripts/release.sh` gives that part its version.

## Next

## 0.4.1 (2026-12-31)

### Fixed
- A work item shows the same fields as in Jira, in the same order. "Show more fields" has only what Jira hides while it is empty
- Fields are pinned only when you pin them, as in Jira. If you changed the pinned fields before, those that Jirst pinned are still there. "Reset pinned fields" in the menu of a field removes all pins

## 0.4.0 (2026-12-29)

### New
- **Change a card without opening it.** Click the assignee or the priority on a card to pick another. In a work item, "Assign to me" is next to the assignee
- **Group a board by any field**, also your own fields: "Another field…" in the "Group" menu. A new card in a swimlane gets the value of that swimlane
- The version is at the bottom right. Click it to check for updates and to see what's new
- The fields of a work item have its agent sessions, and what an agent is doing is next to the status

### Better
- An agent that is the assignee says who it works with, such as "Robin with Kim"

### Fixed
- A reply to a comment now goes in its thread
- A pull request opens on GitHub, GitLab or wherever it is, and no longer in Jira

## 0.3.0 (2026-12-28)

### New
- **Tabs.** Ctrl+click (Cmd on a Mac) or middle click on a work item, board or page opens it in a tab behind the one you are in. With Shift you go there at once. Each tab keeps its place, its open panel and the comment you were writing, and your tabs are back after a restart
- Keys for tabs as in a browser: Ctrl+T, Ctrl+W, Ctrl+Shift+T, Ctrl+Tab and Ctrl+1 to 9
- Right-click a tab to pin or duplicate it, copy its link, or close the others, those before or after it, or all of them
- Ctrl+Shift+A finds an open or closed tab, and Ctrl+Shift+Page Up and Page Down move the one you are in
- Ctrl+Enter opens what the keyboard is on in a tab, such as a card, a row or a link
- Choose where the tabs are in "Personal settings": in the title bar, next to Search, in a row of their own or in the sidebar
- **Agents.** See them work on boards and work items, assign and mention them, and hear when they need you

### Better
- **Alt+click adds a card to the selection.** Ctrl+click did that before, and now opens the card in a tab. Shift+click still selects everything up to a card
- In Confluence, Ctrl+click and Ctrl+Enter open a tab. "Open behind side panel" is in the menu of a link and of a page in the tree

### Fixed
- A work item that you made just before completing a sprint or releasing a version now goes along with the rest

## 0.2.0 (2026-12-28)

The first release, for Mac, Windows and Linux.

### New
- **Jira, fast.** Boards, backlogs, sprints, lists, timelines, reports and dashboards open from a copy on your computer
- **Confluence next to it.** Read, write and publish pages, live docs and blog posts, with comments and tasks
- **Works without a connection.** Your edits wait, and go to Jira and Confluence once there is one
- **Plans.** Work of several boards over time, with scenarios that nobody sees until you save them
- **Everything with the keyboard.** Ctrl+K finds any work item, page, board or action
- **Updates by itself.** Jirst downloads a new version in the background, and it goes in when you start Jirst again
