# A reply in its thread

Jira shows replies in a thread, and its REST API has no documentation for writing one. `POST /rest/api/3/issue/{key}/comment` is documented, and it accepts a `parentId` that the documentation leaves out. `GET` on the same address gives the same field back.

Jirst sends `parentId` with a reply, because a reply outside its thread isn't what someone meant by "Reply". This adds to [ADR 0002](0002-official-jira-apis-only.md), which still counts for everything else.

## Consequences

- It is the only undocumented field that Jirst writes. Another one needs its own line here.
- When the first comment of the thread is gone, Jirst sends the reply as a separate comment, so the text isn't lost.
- Jira has no threads for internal notes through the API. Jirst says so before someone sends one.
- Atlassian can change it without notice. Test it again on the test site when replies stop landing in their thread.
