# Confluence

## Measured (block B37)

- The same host and login as Jira, below `/wiki`. `scripts/test-jira.sh` allows it.
- `GET /wiki/api/v2/spaces?limit=1` tells sync whether this person has Confluence. A 401, 403 or 404 there means they don't. **A 401 from `/wiki` must not sign them out:** ask Jira's `myself` first.
- `GET /wiki/api/v2/pages/{id}` has an empty `body` unless you ask for a format. The version is `version.number`. A page that is gone gives 404 with `errors` as a list. `GET /wiki/api/v2/pages?id=1&id=2` leaves out ids that don't exist, without an error.
- `POST /wiki/api/v2/spaces` with `key` and `name` makes a space at once, with a `homepageId`. `POST /wiki/api/v2/pages` with `spaceId`, `status`, `title` and `body: {"representation": "storage", "value": "<p>..</p>"}` makes a page, below the home page without a `parentId`.
- Searching is only in the old API: `GET /wiki/rest/api/search?cql=type = page and title ~ "quote*"`. `content.title` is plain text, the outer `title` is HTML. The space is in `resultGlobalContainer.title`. What a person typed goes into CQL as letters and digits only, one `title ~` per word.
- `_links.webui` starts at `/spaces/..`: put the site and `/wiki` before it. `crates/core/src/permalink.rs` reads page addresses. `/wiki/x/..` needs a request to resolve.

## Not measured: do this in the planning block

- `body-format=atlas_doc_format`: which nodes come that Jira never has (macros, layouts, inline comments), and whether a page comes back the way it was sent.
- `PUT /wiki/api/v2/pages/{id}`: version conflicts, drafts, live docs.
- What a dead login gets from each address you use. An empty list with 200 was the most dangerous fact about Jira.
- How far CQL lags behind an edit, the time zone and precision of `lastmodified`, and whether a deleted or moved page or a new comment counts as a change.
- Files and media ids, comments, mentions, restrictions, labels, page sizes, limits.

## Reuse

`Client`, the round of sync, `check_sign_in`, `adf`, `editor`, files and the rules for pending edits. `WorkItem`, `Subject`, `facts`, the search and `compare_ids` are made for work items. A page has a version number to send along, so a conflict can also come from Atlassian itself.
