---
name: atlassian-api
description: Use when calling, testing or planning anything on Jira, Jira Software, Service Management, Confluence, goals or projects of Atlassian, when changing sync, pending edits or the local copy in Jirst, or when making data on the test site.
---

# Atlassian's API and the local copy

Official APIs only ([ADR 0002](../../../docs/adr/0002-official-jira-apis-only.md), for Confluence [ADR 0004](../../../docs/adr/0004-official-confluence-apis-only.md)). Most of what was measured is in "What Jira really does" of each plan in `docs/superpowers/plans`. Read that part of the plan for your area first: `-2-` JQL and boards, `-3-` transitions, comments and rank, `-4-` creating, fields and rich text, `-5-` files, links, moving, service notes and Confluence, `-7-` sprints and versions, `-8-` filters, `-20-` history, `-21-` dashboards, `-30-` goals and projects.

| You work on | Read |
|---|---|
| Confluence | [confluence.md](confluence.md): what was measured, and what the API can't |
| Sync, pending edits, the store | [local-copy.md](local-copy.md) |
| Test data | "The test site" below |

## What goes wrong most

1. **A dead login looks like an empty site.** Search, `bulkfetch` and public spaces answer 200 with nothing or with less. Work items give 404, files 403, GraphQL and rank 401. Before you store or remove anything because of an empty list, 400, 403 or 404: `check_sign_in`, which asks `/rest/api/3/myself`.
2. **204 can mean that nothing happened.** `PUT /issue/{id}` with a goal, with `project` or with `update.parent.set.none`; `POST /sprint/{id}/issue` for a sub-task; `PUT /mypreferences` with a text. After a write of a new kind, read the value back.
3. **A lost answer isn't a refusal.** Look before you send again, and count "not there" only after two minutes. Check every part of a change that has several.
4. **`updated` stays the same** when children follow or lose their parent, sub-tasks move along to a sprint, something is archived, a sprint starts or closes, a version is released or renamed, or an agent does something. So sync doesn't see those, except the last, which has a condition of its own in its query.
5. **The site answers in the language of the account.** Go by id, `schema.custom` or `untranslatedName`, never by a name or an error text.
6. **The fake Jira accepts what Jira refuses.** Try each new write on the test site, in a company-managed, a team-managed and a service space, and put every refusal you find into the fake. The fake Confluence is made from recordings, see the top of [confluence.md](confluence.md).

## Endpoints

- `/rest/agile/1.0/.../issue` and `/backlog` are being removed. Use `/rest/software/1.0/board/{id}/issue`, `/backlog` and `/sprint/{id}/issue`.
- `bulkfetch` is right directly after a write. Search lags 1 to 2 seconds.
- One wrong id in a request for several items makes Jira refuse all of it with 400.
- Errors come as `errorMessages`, as `errors` in an object or a list, or as `{"code","message"}`.
- Fetch files with `?redirect=false`, so that the login never goes to another host. A picture in a text needs the media id of a file on the same work item: first the file, then the text.
- Compare documents with `adf::same`, never `==`: Jira adds ids and changes capitals. Unknown nodes keep their JSON.
- **Threads:** a reply needs `parentId` in `POST …/comment`, undocumented, see [ADR 0007](../../../docs/adr/0007-a-reply-in-its-thread.md). It is the first comment of the thread: a reply to a reply, or to a comment that is gone, gives 400. Only `GET …/comment` gives `parentId` back, as a number. `bulkfetch` and search leave it out.
- **Pull requests:** `linkedPullRequests` of an item in GraphQL, at most 50, see [ADR 0006](../../../docs/adr/0006-a-call-from-the-graphql-schema.md).
- **Layout of a work item:** `issueContainersByType` in GraphQL, see [ADR 0006](../../../docs/adr/0006-a-call-from-the-graphql-schema.md). `PRIMARY` and `CONTEXT` (groups, in a service space) always show, `SECONDARY` only with a value, `CONTENT` is below the description, and a field in none of them is hidden. Each request type has its own. It has no pages: compare `totalCount`.
- `renderedFields` leaves out everything inside a macro (`bodiedExtension`), also its pictures.
- `POST /rest/api/3/issue/{id}/comment` on a service request is **visible to the customer**. An internal note goes only through `POST /rest/servicedeskapi/request/{key}/comment` with `public: false`.
- GraphQL (`/gateway/api/graphql`) gives its errors with 200, as `errors` or as `success: false` in the data. Name every query. Ask one `__type` per request.
- Limits per second, paid / free: `GET` and `POST` 100 / 25, `PUT` and `DELETE` 50 / 12, and 20 writes in 2 seconds per work item. Atlassian forbids testing them. `Retry-After` is seconds in REST and a moment in GraphQL.

- **Agents:** a session is in a field of type `agent-sessions`, as `null` or a list. JQL finds it with `AgentSessions[lastStateChangeAt] >= -2m`, also `[state]`, `[stateCategory]`, `[agent]`, `[owner]`, `[startTime]` and `[invocationType]`. The name of the field is translated and its first `clauseNames` isn't. A property of a field that doesn't exist finds nothing and gives no error. Assigning, mentioning and moving to a column of the agent each start a session. The agent can write its comments with another account of the same name. The rest is in "What Jira really does" of [the design](../../../docs/superpowers/specs/2026-12-28-agents-design.md).

**The API can't:** read swimlanes, card colours or card layout of a board; write quick filters; star a dashboard or change its columns; read Jira's notifications; give `lastViewed` or `issueHistory()`; rename a file; list archived work items; read scenarios or views of a plan; remove the `driver` of a version. The answer is then, in this order: work it out locally, make it a setting of Jirst, open the browser. If something seems impossible, first watch in the T3 browser what Jira's own page sends, and look for that in the documentation.

## The test site

`scripts/test-jira.sh GET '/rest/api/3/myself' '' .displayName` calls it. The last argument is a filter for `jq`.

```bash
scripts/test-jira.sh find 'project = BFIB and labels = B230' key,status    # one line per work item
scripts/test-jira.sh make BFIB Task 'A summary' B230                       # prints its key; the label is your block
scripts/test-jira.sh dead GET '/rest/api/3/myself'                         # the same request with a wrong login
```

- A free plan, one person, Dutch, Amsterdam time. It has Jira Software, Confluence, Service Management, Goals and Projects. It lacks a second person, a customer, security levels, restriction by role, classification, development data, plans and profile pictures: use the fake Jira for those, and say so.
- Make throwaway work items in the team-managed spaces BFOB, BFIB or BSVA. The account can't delete them in company-managed ones.
- Spaces: BTHR (workflow with forms), BFOA and BFOB (editing), BFIA, BFIB, BFIK, BFIT (sprints, versions), BRPA and BRPB (reports), BSVA, BSVB, BSVC (views), BSDA (service). Confluence: B37, and C01 with pages of every kind, 60 long ones below "C01 many", comments, files, a database and a whiteboard. C19 has a small tree with labels, stars, posts and odd titles for the macros: recordings depend on it, so don't change it. Tests against Jira use BTWO, BTWS, BTWT, BTWK and BELV: only look at those. The board of BTWO has epics; the one of BFOA can be empty.
- Write one after the other. Four at once gave a 429.
- Making a space can take over a minute, so the script times out while it is made. Look before you try again.
- "Add app" in the administration starts a trial that becomes paid. Leave it.
