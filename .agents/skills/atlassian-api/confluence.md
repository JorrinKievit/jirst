# Confluence

Measured on the test site on 2026-12-26 (blocks B37 and C01) through `scripts/test-jira.sh`, unless it says otherwise. `~` stands for `/wiki/rest/api`, the old API. Everything else is below `/wiki/api/v2`.

Requests with their whole answers are in `crates/core/src/fake_wiki/recorded` (block C09, 2026-12-27). `scripts/record-wiki.py <file>` plays one again on the test site. Tests use `FakeWiki`, which has to answer the same. It fails a test that sends an address or a question that isn't in Atlassian's documentation. When you measure something new, add a recording and put it in the fake.

## What goes wrong most

1. **A dead login gives 404 in the new API and 403 in the old one, never 401.** So before anything is removed or reported as gone because of a 403 or 404: `check_sign_in`. A 401 or 403 from `/wiki` must not sign anyone out either: ask Jira's `myself` first.
2. **Saving a page needs exactly the current version plus one.** Anything else is 409. Saving the same body gives 200 and the version stays as it was, so read the version from the answer and never count it yourself.
3. **Moving, labelling, commenting, liking, starring and trashing don't change a page's version or its place in `sort=-modified-date`.** Only comparing whole lists finds a move or a removal.
4. **Confluence drops what it doesn't know from a mark or an attribute without saying so, and refuses the whole page for an unknown node.** Compare what comes back with what you sent.
5. **CQL lags 5 to 27 seconds,** compares times in whole minutes, and reads dates in the time zone of the account. The lists of the new API are right directly after a write.
6. **The page body holds the places of inline comments** as `annotation` marks. Saving a text without them leaves those comments without a place.

## Finding out who may what

- `GET /spaces?limit=1` tells sync whether this person has Confluence. A 401, 403 or 404 there means they don't, once `check_sign_in` says the login is alive.
- `include-operations=true` on a page or space gives what this person may do with it.
- On the free plan these are refused, so test them against the fake Confluence: setting restrictions (`PUT /pages/{id}/restriction-state` gives 404 "User must have permissions to update restrictions", reading works), archiving (400 "This tenant is not entitled to archiving"), a page with `private=true` (404). Classification levels are an empty list.
- Entries of a database can only be written on sites that take part in an early access (403 `FEATURE_NOT_ENABLED` here).

## Pages

- List: `GET /pages?sort=-modified-date&limit=250`, next page through `Link` or `_links.next`. Without a body each has id, title, status, version, parentId, parentType, position and spaceId: 80 pages are 52 KB in 0.14 s. With `body-format=atlas_doc_format`, 100 pages of 24 KB are 1.6 MB in 0.2 s. `GET /pages?id=1&id=2` leaves out ids that don't exist.
- A cursor has the order, the time and the id of the last one in it, and `next` leaves `sort` out. So a list goes on behind that one: nothing comes twice, and what moves to the front of `-modified-date` in between is missing from the rest.
- Ids don't go up with time: a new page can have a lower id than an old one. So with `sort=id` a page made while you read can be missing too.
- `GET /pages?id=…` with 100 ids and `body-format` gives 100 texts at once. With `status=trashed` next to the other two it also has what is in the trash, without a parent and position.
- `GET /pages?status=current&status=archived` takes both. `/blogposts` refuses `archived` with 400, because a blog post can't be archived. `include-labels` does nothing on a list.
- **Labels, emoji, likes, stars and restrictions of many pages at once:** `GET ~/content/search?cql=type=page&limit=200&expand=metadata.labels,metadata.properties.emoji_title_published,metadata.properties.content_state_published,metadata.likes,metadata.currentuser.favourited,metadata.currentuser.lastcontributed,restrictions.read.restrictions.user,restrictions.read.restrictions.group`, with `type in (page, blogpost, folder)` for all of them, next page through `_links.next`. The key of a property has underscores there and hyphens in the answer. Who may edit is in `restrictions.update` in the same way. 200 is the most it gives, whatever `limit` says. 79 pages with all of it took 1.5 s, with only labels 0.4 s.
- One page with everything around it: `include-labels`, `-properties`, `-operations`, `-likes`, `-versions`, `-collaborators`, `-direct-children`, `-favorited-by-current-user-status`.
- `body.atlas_doc_format.value` is ADF in a string. Creating also takes `storage`.
- Creating without `parentId` puts the page below the home page of the space. A title is unique in a space, whatever its capitals: 400 "A page with this title already exists". Blog posts too, but a page and a blog post can share one, and so can drafts. `?title=` finds it whatever its capitals. Spaces around it go. Without a title: 400 "Could not create content with type page". `POST` ignores `version.message`; the first `PUT` that publishes a draft keeps it.
- `PUT /pages/{id}` needs id, status, title, body and version, and takes `version.message`, `ownerId` and `parentId`. There is no way to say that watchers shouldn't hear of it. `PUT /pages/{id}/title` renames without looking at the version, and makes one. Its answer has `null` for the parent, the owner and the body, and so has the parent in the answer to bringing a page back from the trash and in an old version. The next `GET` has them.
- `GET /pages/{id}` directly after a `PUT` gave the version before it, twice in eight times. The answer to the `PUT` has the right number.
- Right after a `PUT`, `GET /pages/{id}?version={number}` and the list of versions had the new version in four of four tries, with the same `createdAt` as in the answer (block C15). So read what you just saved by its number.
- A `parentId` that isn't there gives 404 "Cannot find content with id [..]", and nothing changes. Moving before, after or below a page that is in the trash or gone gives 404 "The target content provided does not exist."
- Of a page that is gone, `footer-comments` and `inline-comments` give **400 "Invalid input"**. Attachments, labels and an upload give 404.
- `/pages/{id}` with the id of a blog post, and `/blogposts/{id}` with that of a page, answer as if it is gone, also for everything below it. Only `POST .../properties` takes it.
- A page in the trash can't get a comment or a file (404). Its comments and labels can still be read.
- Below a page in the trash: `POST /pages`, `PUT` with `parentId`, `POST /folders` and copying with children give 404. **`POST ~/content/{id}/copy` does it**, and that copy keeps the parent after the parent is gone for good. A page in the trash can be copied too.
- `version.message` is `null` in the answer to a `PUT` without one, and empty in the next `GET`.
- Moving: `PUT ~/content/{id}/move/{before|after|append}/{target}`, also to another space and for folders, whiteboards, databases, smart links and pages that were never published. A draft of a blog post gives 404. `parentId` of another space in a `PUT` gives 400. What is below goes along. A title that exists in the other space gives 400 with the names in it, also for a page that is below, and then nothing moves. `after` the home page puts it at the top, without a parent.
- Trash: `DELETE /pages/{id}`. The page leaves the lists, `status=trashed` has it, and `GET` still gives 200 with that status. Its children move up. `PUT` with `status: current` and the version plus one brings it back below the home page with the text and version from before. A `parentId` in that request is ignored. When something else has its title by now it gives 409 "Unable to restore content", also with another title in the request, and `PUT .../title` refuses a page in the trash. So only a copy can have another title. A second `DELETE` gives 404. **Folders, smart links and the like can't be brought back or deleted for good:** they have no `PUT`, and `?purge=true` gives 404 on a folder. `restriction-state` and `permissions` can be read of a page in the trash. `GET /pages?status=trashed&space-id=` lists the trash of a space. A page that was brought back, moved and thrown away again looks the same as before: no parent, no ancestors, the same version. When its old parent moves to another space, the page in the trash goes along.
- For good: `DELETE /pages/{id}?purge=true`, only for a page in the trash. For another page it gives 404.
- `sort=id` gives a list that doesn't shift when something changes while you read it.
- Copy: `POST ~/content/{id}/copy`, with children `POST ~/content/{id}/pagehierarchy/copy`, which gives a task for `~/longtask/{id}`. Copying a page twice under one title gives "… (2)" behind the second. With children, the second time gives 400 about titles that exist. Labels, files, properties and restrictions only go along with `copyLabels`, `copyAttachments`, `copyProperties` and `copyPermissions`. Nothing copies comments. A page can be copied with its children to below itself. A blog post can't be copied: 404 "Source hierarchical not found". `GET ~/longtask` lists the tasks, the newest first, and that of a copy has the id of its top in `additionalDetails.destinationId`.
- Archiving: `POST ~/content/archive` with at most 300 ids, also a task (documented). There is no note in that request. No request brings a page back from the archive.
- A page body can be 5 MB (documented, not tried).

## What changes in a text

Layouts of 1 to 5 columns, panels, expands, the `breakout` mark, placeholders, `bodiedSyncBlock`, the chart extension, cards, decisions and code come back as they were sent. Confluence changes this on saving, and `adf::same` has to know it:

| Part | What it does |
|---|---|
| Macros | `parameters.macroMetadata` comes in or changes: `macroId`, `schemaVersion` and a translated `title`, and its `placeholder` goes. An anchor gets the parameter `legacyAnchorId`. A macro sent without `macroMetadata` gets `_parentId`. Empty parameters can become `""`. Of two macros with the same `macroId` the second gets another one, but two with the same `localId` both keep it |
| Status | gets a `localId`, and `style: "bold"` when it had none |
| Mention | its text becomes the person's real name |
| Tables | get `layout: "default"`, and `isNumberColumnEnabled: false` goes. Cells get `colspan: 1` and `rowspan: 1`. **Only the first row says how wide the columns are:** every other row gets those widths. When a cell in the first row has none, the others move to the left and the last columns get `[0.0]`. Without any in the first row, no cell has a `colwidth` |
| Numbers | whole numbers become fractions |
| Pictures | `mediaSingle` gets `widthType: "pixel"`. A percentage becomes pixels, 6.8 for each percent and rounded down. Without a width it gets 680 for `wide`, 960 for `full-width`, and otherwise that of the `media`. Without a `layout` it gets `align-start`. A `media` of a file gets `__fileName`, `__fileSize` and `__fileMimeType`, and when it had no size that of the picture itself (C58), or 224 by 320 when there is none. `mediaInline` loses `type: "file"` |
| Links to the site itself | get `__confluenceMetadata`. The title behind the id of a page goes, or comes in when there is a `#` behind it. `/overview` behind a space goes |
| Marks | **come back in the opposite order, with every save,** and once each. `strong, em` comes back as `em, strong`, and that sent again as `strong, em`. So saving a text unchanged makes a version when some words have two marks, and `adf::same` may not look at the order. The mark of a new inline comment comes first. `textColor` and `backgroundColor` become lower case, `panelColor` upper case |
| Texts next to each other | become one when their marks are the same |
| Dates | go to midnight UTC |
| Macros of an app | `extensionType` becomes `com.atlassian.confluence.macro.core` when the site doesn't know the macro |
| A file that isn't a picture | its `mediaSingle` becomes a `mediaGroup` without width and height. The id of an older version becomes that of the newest |
| `localId` | stays on paragraphs |

**These become something else, and `adf::same` calls that different:** a panel of the kind `tip` becomes `info`. The macros `noformat`, `panel` and `expand` become a heading with a code block, a panel, and an expand. The old `chart` macro with a plain text gets an empty body instead.

An alignment and an indentation on one paragraph give 500, and nothing is saved. In the parameters of a macro only text stays: numbers and booleans are dropped.

Dropped without a word: unknown marks, unknown attributes, the `title` of a link, and `fontSize` as a mark on text (on a paragraph it stays). An unknown node gives 400 "Error converting ADF to storage format".

## Drafts, live docs and versions

- Draft of a published page: `PUT` with `status: draft` and version 1, always 1. No request lists it, and none throws it away. **`GET /pages/{id}?get-draft=true` reads it,** with the status `draft` also when nobody changed anything: then its text is the published one. Nothing says which version a draft started from.
- What publishing does to someone's unpublished changes: after a small change they were merged into the new text. After a wholly different text they stayed as they were, on the old text, so publishing them in the browser puts the old text back. A `PUT` with `status: draft`, version 1 and the published text replaces them. **Publishing exactly what the draft has doesn't clear it either:** from "both" with the draft "both more", the draft became "both more more". With `get-draft=true`, `version` is ignored and the `include-` questions work.
- One unfinished `POST` with `status: draft` can't be found again: lists refuse that status with 400, and CQL gives nothing.
- `get-draft=true` gives 404 "Draft for page with id [..] not found" for a page that was made and published through the API and that nobody opened in an editor.
- Two saves of a live doc within a second: the second got 409 with an error of the database in it (once in three tries). So a 409 doesn't always mean that someone else was first.
- Page that was never published: `POST /pages` with `status: draft`, no title needed. Its text is then one empty paragraph. Pages can be made below it. **With `subtype: "live"` it is published at once,** as "Untitled live doc 2026-12-27". Publish with `PUT`, `status: current`, version 1. That version then gets a new `createdAt`. `DELETE /pages/{id}?draft=true` removes it for good, and what is below it moves up.
- Live doc: what people type in the browser is in `get-draft=true` within seconds. The published text follows about 30 seconds later, with a new version. Before that, the version can go up while the text is still the old one. A `PUT` during that time, based on the published text, was merged into what the other person typed, and both stayed. **So start from the published text, never from the draft.**
- Live doc: `subtype: "live"` when creating. Each `PUT` makes a version. `subtype` in a `PUT` is ignored with 200, so pages and live docs can't be turned into each other.
- Versions: `GET /pages/{id}/versions`, with `body-format` for the texts. One old text: `GET /pages/{id}?version=3`, with status `historical`. Restore: `POST ~/content/{id}/version` with `{"operationKey":"restore","params":{"versionNumber":3,"message":"","restoreTitle":true}}`, which makes a new version. Deleting one gives the others new numbers, **also the current one, which goes down.** `createdAt` stays, so that is what identifies a version.

## Everything around a page

- **Comments:** nothing of your own can be sent along with a new one. `/footer-comments` and `/inline-comments`, site-wide with `sort=-modified-date`. A reply has `parentCommentId`, an edit needs the version plus one. A new inline comment needs `textSelection`, `textSelectionMatchCount` and `textSelectionMatchIndex`, and gives 400 when the text on the site doesn't match. The page then gets an `annotation` mark with the comment's `inlineMarkerRef`, in the same version. When a `PUT` without that mark follows, the comment stays `open` without a place. The mark is still in the text of the old version (`?version=`), and saving a text with it again gives the comment its place back. `PUT /inline-comments/{id}` with `resolved: true` resolves it. That changes `resolutionStatus` and `resolutionLastModifiedAt`, and leaves the version and its place in `sort=-modified-date` alone. So only the whole list shows that someone else resolved, reopened or deleted a comment. A reply has no `resolutionStatus`. After `resolved: false` it is `reopened`, not `open`. A footer comment has `open` too, though not in the answer to making it. Deleting a comment keeps its replies: they become comments of their own, without `parentCommentId`. Those of an inline comment stay inline, with an empty `inlineMarkerRef`. An unknown node in a comment gives 400 "Could not create content with type comment".
- **Words of an inline comment** (block C30, recording `counting`): Confluence puts all text of the page behind each other, with nothing between two blocks, cells or columns, and nothing for a mention, emoji, date, status, card or line break. So "end" and "break" in two paragraphs are `endbreak`. Text in a code block and the title of an expand don't count, a caption and the inside of a macro do. Places can overlap: `aa` is in `aaaa` three times. Capitals count. A hard space on the page counts as a normal one, and in `textSelection` it gives 400. Tabs and other narrow spaces have to be the same. A wrong count, index or word gives 400 "Can not create inline comment". `inlineOriginalSelection` comes back without spaces around it.
- **Changing a comment:** resolving needs the version plus one and doesn't use it up. Without `body` the text stays, and without `resolved` the state stays. A resolved comment can still get replies. Deleting an inline comment leaves its mark in the text. `include-operations` works on one comment. The documentation has it for no list.
- **Likes:** `PUT` or `DELETE ~/relation/like/from/user/current/to/content/{id}` changes the count on pages and comments. The likes of all comments of a page, also replies: `GET ~/content/search?cql=type = comment and container = {page}&limit=200&expand=metadata.likes` has `count` and `currentUser`, right after a change. `cql=id = {id}&expand=metadata.likes.users` has the names. `GET ~/content/{id}` and its `/child/comment` give 410 (C31). No request gives or sets another emoji.
- **Star:** the same with `favourite`, for a space `/to/space/{key}`. Reading: `isFavoritedByCurrentUser`, and `GET /spaces?favorited-by={accountId}`.
- **`POST` to the old API without a body** gives 403 "XSRF check failed". Send `{}` as JSON, or `X-Atlassian-Token: no-check`. `PUT` and `DELETE` don't need it.
- **Watch:** `GET`, `POST`, `DELETE ~/user/watch/content/{id}`, also `space/{key}` and `label/{name}`. A label that nothing has gives 403, and one with a `/` 400 (C26). With `?accountId=` for someone else, which is for administrators of the space. Who watches: `GET ~/content/{id}/notification/child-created`, for the space `~/space/{key}/watch`. No request watches the pages below a page, or only new blog posts. Everything you watch: CQL `watcher = currentUser()`, spaces with `and type = space`.
- **Labels:** `POST ~/content/{id}/label` and `DELETE` with the name. They become lower case, and a space makes two labels. One of `!#&()*,.:;<>?@[]^` in a label gives 400, and then none of the request is added. Taking off one that isn't there gives 404. `/`, `+` and accents are fine (C26).
- **Page status:** `GET ~/content/{id}/state/available`, `PUT ~/content/{id}/state?status=current` with a name and colour. It publishes a version, but not when it is the same as before. A name has at most 20 letters, otherwise 400. `DELETE` takes it away, also with a version. A page that was never published needs `?status=draft`, and 404 without. **Its first publish leaves that status behind** (C26). Names are translated. Reading: `GET ~/content/{id}/state?status=current`, or for many at once the property `content-state-published`, whose value is JSON in a string. CQL doesn't know it.
- **Tasks:** `GET /tasks?assigned-to={id}&status=incomplete`, `PUT /tasks/{id}` with a status, which makes a version of the page, **also when it had that status already**. A second one within a second can give 409 (C26). `dueAt` is local midnight in UTC.
- **Restrictions:** `GET /pages/{id}/restriction-state` (`OPEN`, `EDIT_RESTRICTED`, `VIEW_RESTRICTED`) and `/pages/{id}/permissions`. Documented: `PUT` on both, `POST /pages/{id}/permissions` to add or change some people and keep the rest, and `DELETE` for some. `PUT` replaces the whole list. A person or group has one of `read` and `update`: adding `read` takes `update` away. A request that would take away your own right to edit is refused, unless it has `?allow-self-lockout=true`. So before a page goes to `VIEW_RESTRICTED` or `EDIT_RESTRICTED`, you have to be on its list yourself. What a parent restricts isn't in them. For smart links the documentation has neither address.
- **Files of the whole site:** `GET /attachments?sort=-modified-date&limit=250` with title, page, `fileId`, kind and version.
- **Files:** `POST ~/content/{id}/child/attachment` with `X-Atlassian-Token: no-check`, for a draft with `?status=draft`, and only then: with the wrong one of the two it gives 404. The same name again gives 400. **With other capitals (`Image.PNG` on `image.png`) it gives 200 and becomes a new version of the file that is there,** which keeps its own name. Spaces around a name go, and so does all before a backslash. Other signs and letters stay. `PUT` on the same address makes a new version (documented). In a text a file is `media` with its `fileId` and `collection: "contentId-{page}"`: first the file, then the text. Downloads and thumbnails answer 302 to another host with a token. **Never send the login along.**
- **Downloading** (C23, 2026-12-27): `GET ~/content/{page}/child/attachment/{id}/download` needs the page that has the file, and `?status=draft` for a draft, otherwise 404. `?version=` gives an older one. `GET /attachments/{id}/thumbnail/download` needs neither. **`width` and `height` do nothing for a picture:** it is always the whole file, tried with 12,000 by 9,000 pixels. A film, a PDF and a text give a JPEG of that width, and sound gives itself.
- **Changing files** (C32, 2026-12-27). None of this changes the version of the page.
  - **New version:** `POST ~/content/{page}/child/attachment/{id}/data`. The file gets the name it is uploaded with. The page in the path doesn't count. The comment belongs to a version, so the new one has none. **A file in the trash gives 200 and nothing happens:** compare the version number.
  - **Name, comment, page:** `PUT ~/content/{page}/child/attachment/{id}` with `id`, `type: "attachment"`, `version.number` (the current one or one higher, otherwise 409) and `title`, `metadata.comment` or `container`. What is left out stays, and `""` clears the comment. The number stays the same, but the time changes. **Two files with one name give no error**, also when moving. 264 letters and a page that isn't there give a 500.
  - Both work for a file of a draft without `?status=draft`.
  - **A picture whose file is renamed becomes `UNKNOWN_MEDIA_ID` in the text**, and comes back with the old name. Moving the file and a new version with the same name keep it.
  - **Deleting:** `DELETE /attachments/{id}` gives 204, also twice, and the status `trashed`. `?purge=true` removes it for good. No request puts it back.
  - **Versions:** `GET /attachments/{id}/versions` has number, comment, person and time, without size. An older one downloads with `?version=`, also after a new name or page.
  - **Labels:** `POST` and `DELETE ~/content/{id}/label`. `include-labels` on a list always gives none. `~/content/search?cql=type=attachment and container={page}&expand=metadata.labels` does, but still had a file on its old page 25 s after it moved, and has the logo of the space too.
  - **Limit:** 104,857,600 bytes go through. One more gives a bare 500 after the whole upload. No request tells the limit.
- **Files in a text** (C23): each `media` has `__fileName`, `__fileSize` and `__fileMimeType`, and its `collection` says which page has the file. That can be another page. A file that is deleted comes back with the id `UNKNOWN_MEDIA_ID` and an empty `collection`. **A new version of a file gives it another id in the text, without a new version of the page.**
- **Emoji, width and header image** are page properties. The answer to making one has a made-up id (`emoji-title-published66762`), with which a `PUT` gives 400. The list has the real one a moment later. The keys: `emoji-title-published` (a hex code point), `content-appearance-published` (`full-width` or `default`), `cover-picture-id-published`. A `PUT` needs the version plus one. Making one that is there gives 409, and removing one that is gone 404. They don't make a version of the page. **The editor in the browser has the same with `-draft` at the end.** The picture is JSON in a text: `{"id": "<fileId>", "position": 0}` (C26).
- **Owner:** `ownerId` in the `PUT` of the whole page. The same owner makes no version, and an unknown one gives 400 (C26). A page that was never published can't be liked or starred (404).
- **Classification:** `GET /classification-levels` is an empty list on the free plan, and `GET /pages/{id}/classification-level` 404 "Feature is disabled". The rest is documented: `PUT` with `id` and `status`, and `POST .../reset` for the one of the space.
- **Views** (C25, `views.json`): `GET ~/analytics/content/{id}/views` and `/viewers` give a `count`, all of the time or since `fromDate`, a day or a moment such as `2026-12-20T23:00:00.000Z`. There is no end date, so a week is the difference of two answers. A wrong date gives 400, a page that is gone 404, a dead login 403. The free plan answers too, although the help says it needs Standard. Of 45 pages that were made and read through the API only one had a view, so that doesn't seem to count.
- `GET ~/content/{id}/history` is gone (410). Who changed a page and how often is in `/pages/{id}/versions`, 250 at a time.
- **People:** `POST /users-bulk` by id, `GET ~/search/user?cql=user.fullname~"kim"`.

## Spaces and the tree

- `GET /spaces?limit=250`. With `include-icon=true` each has `icon.path`: `/wiki/aa-avatar/{account id}` for a personal space, and else a file, called `{KEY}-default` when nobody chose one (C22). The key of a personal space is `~` and the account id without its signs (C22). Making and changing one is below, under "Changing a space". Categories are labels: `POST ~/space/{key}/label` with prefix `team`. Only `GET /spaces/{id}?include-labels=true` gives them, so one request per space. `GET ~/space` is gone (410). Roles: `GET /space-roles` and `/spaces/{id}/role-assignments`.
- Folders, whiteboards, databases and smart links (`embeds`) can be made, read, moved and deleted. **None can be renamed.** `~/content/{id}/copy` refuses them, and `pagehierarchy/copy` takes them, also a folder or smart link by itself with `copyDescendants: false`. Two folders in a space can't have the same title (400), two smart links can. The only list for a whole site is CQL `type in (folder, whiteboard, database, embed, slide)`. With `expand=space,ancestors,extensions,version,history,history.createdBy,history.ownedBy` it has everything that a list of pages has: the last of the ancestors is the parent, and `extensions.position` the same number as `position`. Whether slides come along was not seen. Where a smart link goes is only in `GET /api/v2/embeds/{id}`, as `embedUrl`. `createdAt` of a folder and the like is a number of milliseconds, unlike that of a page. `GET /pages/{id}/descendants?depth=5&limit=250` has every type with `childPosition`.
- What is on a whiteboard can't be read. Slides only have their permissions in the API.

- Changing a template that Confluence brings along is refused, and changing one of your own has no version to send along (documentation).

### Changing a space

Measured by C52 on 2026-12-27, in `recorded/spaces.json`, unless it says otherwise.

- `POST /spaces` with key, name and a plain description gives 201 with a `homepageId`, in under a second. A key has only letters and digits, whatever its capitals. One that is taken gives 400 "A space already exists with the provided key", in English on a Dutch account. `GET /spaces?keys=` finds it at once, whatever the capitals and also in the archive.
- `createPrivateSpace: true` gives 404 on the free plan. `POST ~/space/_private` works there, and `POST ~/space` too, although the site has roles. In a private space the roles are this person and the apps.
- `GET /space-role-mode` gives `ROLES` here, and by the documentation `PRE_ROLES` or `ROLES_TRANSITION` elsewhere.
- `GET /spaces/{id}/role-assignments` has people, groups and classes (`all-licensed-users`, `all-product-admins`). **Apps are in it as people, and two of them are administrators of every space.** Only `accountType` of `users-bulk` tells them apart. The role with `manage/space` is the one of the administrators; names are translated.
- `POST /spaces/{id}/role-assignments` changes the ones in it, and takes away a role when `roleId` is left out (documentation). On the free plan it always gives 404.
- **Old permissions:** `POST` and `DELETE ~/space/{key}/permission` give 403 "User isn't authorized to modify permissions because they are using the Free Edition". The documentation says that apps can't use them at all. So Jirst only shows those, from `GET /spaces/{id}/permissions`, and changing them is for the browser.
- `PUT ~/space/{key}` changes only what is in it: `name`, `description.plain`, `homepage.id`, `status`. Also in the archive. A key that isn't there gives 400, not 404.
- `POST ~/space/{key}/label` with a space in the name makes the first word a category and the others an ordinary label. Taking off one that isn't there gives 204.
- `DELETE ~/space/{key}` gives 202 with a task, and a second one gives the same task. It took a second, and then the key is free again: **so look at the id behind the key before deleting.** It doesn't use the trash (documentation), although the help speaks of 60 days. A task has `finished` and `successful`.
- Theme: `GET ~/space/{key}/theme` gives 404 for Confluence's own look, and so does taking away one that isn't there. `GET ~/settings/theme` is an empty list here, so giving one is untried.
- Default classification: `/spaces/{id}/classification-level/default` gives 404 "Feature is disabled" on the free plan.
- A refusal of the old API has its words in `data.errors[].message.translation`.

## CQL

Measured on 2026-12-27 (block C08) with some 400 queries. `crates/core/src/wiki/cql/answers.json` has them. The help pages are wrong about several of these.

- `and` goes before `or`. `not` only works right after `and`: at the start, after `or` or after a bracket it gives 400. `!=`, `!~` and `not in` work anywhere. `is`, `is empty`, `&&` and `||` give 400.
- A word without quotes has only ASCII letters, digits, `_` and `.`, and starts with a letter. A number or `2026-12-27` is fine too. `a-b`, `~key`, `é`, `3a` and `2026/12/27` need quotes.
- `label != x` also finds what has no labels, and comments, files and spaces. A `label` can have `global:` in front. An empty text (`label = ""`) finds everything.
- There is no field `status`. Drafts, the trash and everything in an archived space are never found. It takes some seconds before archiving shows there. The lists of the new API (pages, comments, files, and spaces without `status`) do have an archived space, and so has the address of a folder in it. The free plan can't archive a page, so that is untried.
- Without `type` the answer has comments, files and spaces too. Comments and files have no `parent` or `ancestor` in CQL, and comments no `title`.
- `ancestor` goes through folders. `space` takes a key in any capitals and no id. `id = 123` doesn't find the file `att123`. Values of `type` and `space.type` and the names of functions need the right capitals, names of fields don't.
- A date without a time is a whole day: `created = 2026-12-27` finds everything of that day, and `> 2026-12-27` nothing of it. Anything with a time, also from a function, compares in minutes. `now("-4w")` works, `now("-4")` and `now("-4w 2d")` don't.
- `startOfWeek()` is Monday here, while the same account's week in Jira starts on Sunday.
- `title =` ignores capitals and accents, and nothing else. `text ~` and `title ~` ignore capitals and keep accents: `cafe` doesn't find "café". `siteSearch ~` finds both.
- `~` has all words in any order. It finds other forms of a word by a dictionary, and no rule predicts which: `site` finds "sites" and `stop` finds "stopped", but `dish` doesn't find "dishes", nor `stop` "stopping". Of 19 pairs such as `happy` and "happiness" it found none. `the`, `of` and other small words count as nothing, also in a phrase. `a.b` and an email address are one word, `a-b` and `a/b` are two. `text` looks in the title and the labels too.
- `AND` and `OR` in one text without brackets, or a `NOT` at the start, give answers that no rule explains. `NOT dev` finds pages with "dev".
- `siteSearch ~` joins words by `OR`.
- `order by` takes `created`, `lastmodified`, `title` and `id`. `id` sorts as text, a file by the digits behind `att`, and folders, databases and smart links come after everything else. `created` and `lastmodified` sort by whole seconds. `space` gives 501, `label`, `text` and `parent` 400. `creator`, `type`, `watcher`, `favourite` and `contributor` are taken without a visible order.
- An unknown field, an unknown `type` or a wrong date gives 400. An error text never says where.

## Databases

- 404 `DATABASE_NOT_FOUND` until someone opened it in a browser. `entries` comes within seconds after that, `fields` and `views` about a minute later.
- A view gives its id, name and type, without its filters, sorts or hidden fields.
- Field types: text, aiSummary, number, checkbox, date, select, hyperlink, user, attachment, jiraIssue, pageLink, entryLink, entryDetails, backlink, pageDetails, pageLabels, pageStatus, jiraIssueDetails. A field that looks something up gives `null`.
- Values (block C12): text has `plain` and `rich`, all others `value`. A number is a string, and **5% is `"0.05"`**, with `settings.format.type` `percent` and no suffix. A checkbox that nobody touched is `null`, and Confluence shows and filters it as not ticked. Lists have `id` and `label` (select), `url` and `label` (hyperlink), `accountId`, `mediaId`, `contentId`, `key` with `cloudId`, or `entryId` with `databaseContentId` when it is in another database. A date is a day or a moment with an offset, sometimes without seconds. Measured, except dates and the lists other than select, which are from the documentation.
- Filters in the browser: "is" on tags means exactly these, "contains" at least one of them, and "is not" and "doesn't contain" include empty entries.
- `entries` can be asked per field to filter and sort. An answer has 50, or `limit` up to 250. The cursor is a number of entries, so an entry can come twice or not at all while someone changes the database (documentation).
- One entry: `GET /databases/{id}/entries/{entry}`, 404 `ENTRY_NOT_FOUND` when it is gone. With a dead login everything gives 404 `NOT_FOUND`.
- **Writing** (`POST` and `PATCH .../entries`): 403 `FEATURE_NOT_ENABLED` here, whatever the body is and also for a database that doesn't exist (measured, block C51). The rest is documentation: text, number, checkbox, date and select, 1 to 100 entries, 5 MB, all or nothing. Text is plain, at most 100,000 UTF-16 units, and it leaves out tabs and other control characters except line ends. A number takes no exponent, a tag only its `id`. The answer has `index` and `id`. Someone who may only look gets 404 `DATABASE_NOT_FOUND`. 500 `WRITE_FAILED` saved nothing, 500 `WRITE_OUTCOME_UNKNOWN` and 504 can have. Reading can be behind after a write, and an entry doesn't say who made it.
- The test site has "C12 db" (263298) with a tag, a percentage, a date, a link, a file and a checkbox. It was made with `POST /databases` and opened in the browser once.
- Writable, where it is allowed: text, number, checkbox, date and select, 100 entries per request. No request deletes an entry. The documentation says about adding "An immediate read cannot prove that a write failed" and about changing "Retrying can overwrite intervening edits", and an entry doesn't say who made it.

## Search, templates and conversion

- **Results to show** (C18, measured 2026-12-27): `~/search?cql=…&excerpt=highlight&expand=content.container,content.version&includeArchivedSpaces=true`. Found words stand between `@@@hl@@@` and `@@@endhl@@@` in the HTML of `title` and `excerpt`, but not what a wildcard found. Labels are pasted behind the text in `excerpt`. `entityType` is `content` or `space`, and a space has no `content`. `content.container` of a page is its space, of a comment or file the page it is on, and of the logo of a space that space. `calls::search::look` reads all of it, and checks the login when the answer is empty.
- `siteSearch ~ "alpha beta"` finds either word, `"alpha AND beta"` both, and it takes phrases. It goes together with other conditions and finds comments and the content of files too. `"("` and `"NOT"` alone find nothing, without an error.
- `GET ~/search?cql=…`. `content.title` is plain text, the outer `title` is HTML, the space is in `resultGlobalContainer.title`. What a person typed goes into CQL as letters and digits only, one `title ~` per word. `recentlyViewedContent()` is empty here.
- `GET ~/template/page?spaceKey=&expand=body` and `~/template/blueprint`, more than 200. Their body is storage format with `at:i18n`, `at:var` and `at:declarations`.
- **What is in a template** (C13): instructions are `ac:placeholder`. Someone's own variables are declared as `at:string`, `at:textarea` or `at:list` with `at:option`. A blueprint declares `at:var` without a kind, or nothing, and has `at:rawxhtml="true"` where Confluence puts storage format. 147 of the 286 blueprints are overview pages or need the browser. `labels` was empty on all of them. Accents and dashes are entities of HTML, also in attributes. `template/page` gives the `space` without `expand`.
- The conversion translates `at:i18n` into the language of the account, 500 keys in one request. A key without words comes back as the key, which is so for the 97 descriptions and the one name that are keys. Markup in words comes back as readable text, also with `at:rawxhtml`. A variable without a declaration disappears.
- A character that XML doesn't allow gives 200 with "Corrupted content - please contact Atlassian Support" in the text.
- `POST ~/contentbody/convert/async/{to}`, then `GET ~/contentbody/convert/async/{id}`, takes 1 to 2 seconds. Storage to `atlas_doc_format` works. A template with its `at:declarations` keeps its variables as an `inlineExtension` with key `variable`, and all three kinds come back the same in the other direction. Without the declarations they are lost. ADF to `export_view` with `contentIdContext` gives HTML with **every macro worked out by Confluence**. Only `pagetree` came back empty, and an unknown macro gives a placeholder picture.
- `_links.webui` starts at `/spaces/..`: put the site and `/wiki` before it. `wiki::links` reads and makes addresses.
- **Addresses** (C53, 2026-12-27): `/display/KEY/Title`, `/display/KEY/2026/12/27/Title` and `viewpage.action?spaceKey=&title=` find a page by its title, whatever the capitals, and redirect. A blog post needs its day, and 404 without. `viewpage.action?pageId=` redirects to pages and blog posts, keeps the rest of the query, and gives 403 for a folder or smart link. `/wiki/x/{code}` redirects to `tinyurl.action`, and that to the content. The code is the id: eight bytes in base64, lowest first, without the `A`s at the end, which was right for 100 of 100 pages.

## What macros really do

Measured by C19 on 2026-12-27 in the space C19 of the test site, by converting a macro to `export_view`. All 128 answers are in `crates/core/src/wiki/macros/recorded.json`, and `scripts/record-macros.py` makes that file again. The help pages are wrong about several of these.

- **Never convert two macros with the same key at once.** 7 of 24 then came back with the choices of another one. One after the other was always right, and so were different macros next to each other. Two of the same in one body come out right. One inside another macro next to a loose one was right 5 times out of 5, which is too few to count on.
- A dead login gives 403 on the `POST` and 401 on the `GET`. A page that doesn't exist gives 404. The context, such as the headings for a `toc`, comes from the page as it was saved, not from the text that you send.
- **Sorting:** `sort` in `children`, `contentbylabel` and `blog-posts` goes up, and `reverse=true` down, dates too. `blog-posts` without `sort` has the newest first and ignores `reverse`. `content-report-table` goes down unless `reverse` is `false`.
- **`children`:** `depth` wins over `all`, and `depth=0` is every level. `first` counts only the first level. `excerptType=simple` shows the first paragraph of the excerpt. On a blog post it's an error.
- **`contentbylabel`:** `cql` wins over the old `labels`, `spaces`, `type`, `author` and `operator`. It shows 15 from the whole site. Without `sort` the best match comes first.
- `content-report-table` splits labels at commas only, and `+` and `-` are part of the label. `navmap` takes one label.
- **`blog-posts`:** 15 of the own space, whole texts. A `time` without a unit is minutes. A wrong space key shows every space.
- `recently-updated` has pages, comments, files, folders and the space itself, 15 of them. With `labels` it also shows files that have the label (tried once by hand, not in the recording). `content-by-user` is the same list for one person. `recently-updated-dashboard` can't be converted.
- **`index`** leaves out titles that start with an accent or a sign.
- **`toc`** has the headings in panels, expands and other macros too, but not those in a `toc-zone`. `include` and `exclude` have to match a whole heading. A wrong pattern is an error, and so is `outline` when the first heading is deeper than a later one. A skipped level gets an empty one in between, so `1.1.1`.
- `status` without a title shows the name of its colour, and capitals unless `mixedCase` is on. `loremipsum` gives at most 30 paragraphs, and 3 for `0` or no number.
- In ADF a page is `Title` or `KEY:Title`, a blog post `/2026/12/27/Title`, a person an account id, and spaces are `C19,C01`.
- **What Confluence can't show** still converts with 200 (C20): a macro of an app that is gone gives `<img class="wysiwyg-unknown-macro">`, and a Forge macro with an unknown key a `transform-error` picture. Old content, `extensionType` `com.atlassian.confluence.migration` with key `legacy-content` and its storage format in `cxhtml`, comes back as proper HTML. `global-reports` gives a table with links that start with `/wiki/`, without the site.
- `pagetree`, `livesearch`, `navmap` and others come back as `inlineExtension`, alone in a paragraph. In storage format `@self` as `root` and a bare key as `spaces` give a 500 without a reason: use `ri:page` and `ri:space`, or send ADF.
- **A chart of today** (C24) is an `extension` with `extensionType` `com.atlassian.chart` and `extensionKey` `chart:default`. Its settings are in `parameters` itself, without `macroParams`: `chartType` (`BAR`, `LINE`, `PIE`) and `chartGroup` with `dataTab` (`xAxisIdxField`, `yAxisIdxField`, `aggregateData`) and `customizeTab` (`styleField`, `titlesField`, `legendField`). Numbers can be texts. The table has a mark `{"type": "fragment", "attrs": {"localId": …}}`, and the chart names that id in its mark `dataConsumer` (`attrs.sources`) and in `dataConsumerFallback`. The `localId` in the attributes of the table is another one.
- **The old `chart`** (C24) takes rows as series unless `dataOrientation` is `vertical`. A pie takes the last row, or the first column with numbers. "2.900" is 2.9 and "50%" is 0.5.
- **`jira`** (C24) shows 20 of all work items without `maximumIssues`. A key that this person can't see gives only the key, and an unknown space or filter "no issues found". **`jirachart`** needs `server` with `System Jira`, also on a site with one Jira, or it can't find it. `gadget` and `roadmap` give an error.
- **The list of today** (C24) is a `blockCard` with `attrs.datasource`: `id` `d8b75300-dfda-4519-b6cd-e49abbd50401` for Jira, `parameters` with `cloudId` and `jql`, and `views` with the columns. `export_view` gives its link, not its rows.
- After saving, `info`, `section`, `code`, `status`, `panel`, `noformat` and `expand` are ordinary blocks, not macros.

## No API

Editing together and who is there, scheduled publishing, access links, approvals, Confluence's list of notifications, following people, calendars, Company Hub, Questions, Rovo, page to live doc or blog post, shortcuts of a space.

A synced block can be sent, and the page keeps it, but a copy of it says in the browser that it "isn't available on this site" (tried 2026-12-27). So making one is for Confluence. The parameters of cards, carousels and the roadmap planner aren't documented, and its help page says that the planner can't be made by editing the storage format.

## Not verified

- A second person, and a site that people can read without signing in: there a dead login may get 200 with less.
- What only paid plans have. Its shapes come from the documentation.
- Pages from before the present editor: whether every one comes as ADF.
- Writing entries in a database that takes them, and how far reading is behind after that.
- That `?pageVersion=` in an address shows that version. A redirect keeps it.
- The name of a second heading with the same words, `My-plan.1`. It comes from the code of Atlassian's own viewer.
- What "unique" counts below a tag field of a database, and what "contains" does with several tags.

## Reuse

`Client`, `check_sign_in`, `adf`, `editor`, files and the rules for pending edits. `WorkItem`, `Subject`, `facts`, the search and `compare_ids` are made for work items.
