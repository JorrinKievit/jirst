# Agents in Jira

Status: approved by the owner on 2026-12-28, and made simpler the same day after looking at a real agent. Row F124 of the [feature map](../../feature-map.md).

## Why

The owner's company has its own agent in Jira. It sits on a column of a board, and people assign it to work items, mention it and watch it work. In Jirst none of that is visible, so they open the browser for it.

## Goals

- Agents work as they do in Jira: the same words, places and results.
- You see an agent start, ask something and finish without doing anything yourself.
- It costs hardly any requests. A site without agents costs none extra.

A session that Jirst starts twice, or that nobody caused, is a failure even if everything else works, because sessions can cost credits.

## Decided by the owner on 2026-12-28

- Sessions are part of the local copy, so boards, lists and filters read them there.
- Jirst may use a call that is only in Atlassian's public GraphQL schema, with no page in the documentation.
- It works the same as Jira, live, and is careful with rate limits.
- Talking to an agent goes through comments. "Open chat" opens Jira's own chat in the browser.
- A notification when an agent you started needs input, finishes or fails.
- The test site stays free.

## Not included

- Creating and setting up agents, choosing which agent is on a column, and the agents dashboard. Those open in Jira.
- Starting an agent without assigning, moving or mentioning. Jira can, and a mention does the same with your words as the task.
- Stopping an agent, and a chat of Jirst's own. The calls for it have only the scope `jira:atlassian-external` or `rovo:atlassian-external`, for Atlassian's own apps, and none was found that sends a message to a session. The documented [gateway for Rovo](https://developer.atlassian.com/cloud/rovo-a2a/architecture/) takes no API tokens.
- Agents in Confluence.

## Approaches

1. **In the local copy, with one search for the whole site (chosen).** Everything reads the same data, also offline. It touches sync.
2. **Only live, for what is on screen.** Less work, but a big board needs many requests, and filters and lists know nothing.
3. **Pushed by Atlassian.** The schema has subscriptions for this, only for Atlassian's own apps.

## Words

For the glossary:

- **Agent**: an AI helper with an account on the site that can work on work items.
- **Agent session**: one time that an agent works on a work item. It is working, needs input or finished.

## What Jira really does

Seen on 2026-12-28 on a site with an agent of its own, only by looking.

- A session is in a normal field of the work item, of type `com.atlassian.jira.plugin.system.customfieldtypes:agent-sessions`. It is `null` or a list, the newest first:

  ```json
  {"sessionId": "…", "state": "COMPLETED", "stateCategory": "FINISHED",
   "authorAccountId": "…", "agentAccountId": "…", "isRovo": false,
   "invocationType": "ISSUE_ASSIGNMENT", "startTime": "2026-12-28T16:02:52.350Z",
   "lastStateChangeAt": "2026-12-28T16:53:44.492Z", "convoAiAgentId": "…", "agentAri": "…"}
  ```
- **A session that changes doesn't change `updated`.** So the check of today misses it.
- JQL finds sessions: `agentSessions[lastStateChangeAt] >= -2m`, and `[state]`, `[stateCategory]`, `[agent]`, `[owner]`, `[startTime]`, `[invocationType]`.
- An agent is a normal assignee. Assigning starts a session within a second (`ISSUE_ASSIGNMENT`), a move to its column too (`ISSUE_WORKFLOW_ASSIGNMENT`), and a mention in a comment too (`ISSUE_COMMENT_MENTION`). The normal search for assignees gives the agent.
- The agent answers in comments, and changes its comment while it works. It can write with another account than the one people assign, with the same name.
- The history has a line per start and end, with `field` `AgentSession`, the id of the session as `fieldId`, and JSON with `"v": 1` and an `eventType` in `to`. Its author is who started it.
- A session can need input for weeks, also on work that is done.

States: `LOADING`, `WORKING`, `INPUT_REQUIRED`, `AUTH_REQUIRED`, `ARTEFACT_READY`, `COMPLETED`, `FAILED`, `REJECTED`, `CANCELLED`, `UNKNOWN`. Categories: `WORKING`, `NEEDS_INPUT`, `FINISHED`. A state that Jirst doesn't know counts by its category, and is never an error.

Agents of a column: GraphQL `jira_view` with `itemId: "board"`, then `transitionAgents`. It allows the scope `read:jira-work`. On the test site it answers without agents.

**Not seen yet:** that a move, an assignment or a mention *through the API* starts the agent too, how fast the search finds a change, and a column with an agent. The owner tries those, see "Done when".

## Live, with few requests

- **No agent is working:** no extra requests. The check for changes that Jirst already does (every 15 seconds with focus, every 60 without) also asks for sessions that changed, in the same search. Only when the site has the field.
- **An agent is working, or you just gave one something to do, and Jirst has focus:** one small search every 5 seconds, with only the sessions field. That is 12 requests a minute for the whole site, however many agents work.
- A session that didn't change for 24 hours, or that needs input, doesn't keep the fast check going.
- **Agents of a column:** once when a board opens, and then at most every 10 minutes while it stays open. Only when the site has the field.
- When Jira asks to slow down, all of Jirst waits as long as Jira says, as it does now. After that the fast check stays off for 10 minutes. Any other error of an agent call never stops the rest of sync.

## On screen

- **Card:** the agent and "Working", "Needs input" or "Failed". "Needs input" stands out most. "Failed" goes away after a day or when a new session starts. Nothing for finished sessions, and nothing on work that is done. The working sign moves a little, and stands still for people who chose less motion.
- **Column:** the agents in the header, with their names on hover.
- **Work item:** a part "Agents" with each session: agent, state, who started it and how, and how long ago. The newest three, and the rest behind "Show all".
- **Talk to the agent** opens a comment that starts with a mention of it. **Open chat** opens the work item in Jira.
- **Assignee and mentions:** agents are in both lists, with the word "Agent" next to the name.
- **History:** "started" and "finished" in words, where it shows an id now.
- **Lists and filters:** sessions as a column. A query with `agentSessions[...]` is answered by Jira, as every query that Jirst doesn't know.
- **For you:** a tab "Agents" with the sessions you started in the last 28 days: needs input first, then working, then the rest, latest first.
- **Notifications:** when a session you started needs input, finishes or fails. A row of its own in the settings, next to the other kinds.
- On a site without the field, or where no agent ever worked, none of this shows.

## Starting

- Assigning, moving and mentioning stay the pending edits that they are now, also offline. Jirst never starts a session in any other way.
- Assigning an agent to several work items at once first says how many sessions that can start. Moving several cards doesn't ask, as in Jira.

## Done when

- Tests against the fake Jira cover each state, slowing down, a site without the field and a refused query.
- An hour with an open board and no agent working makes as many requests as today, apart from the agents of the columns.
- On the owner's site: assigning, moving and mentioning from Jirst each start one session, it shows on the board within 20 seconds and each later change within 10, and the column shows its agent.

## Left to the builder

The look within [DESIGN.md](../../../DESIGN.md), and the exact times above if measuring shows better ones.
