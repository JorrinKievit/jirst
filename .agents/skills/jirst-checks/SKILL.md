---
name: jirst-checks
description: Use when code in Jirst is finished and about to be offered for review, when reviewing it, when fixing review findings, or when writing its tests.
---

# What goes wrong in Jirst

313 review reports on some 120 blocks, sorted by how often each kind came back. Go through it with your diff next to it. Each line is a question about **this** diff: answer it with a place in the code or a test, not with "should be fine".

## Tests (the most frequent finding, in nearly every block)

- Break the code once: does the test fail? If not, it tests nothing.
- Does the data reach the hard case? Two items instead of one, not already in order, someone else's value, a long list, a filter that hides the item.
- Does it drive the real event (the key, the blur, the sync event) and check the end result, instead of calling the handler or counting?
- Is each case there where it breaks: late answer, refusal, no connection, restart, keyboard only?
- Does it pass the time in, instead of waiting or reading the clock?

## Fixes (every second review found one)

- Which other ways lead to the same state: menu, key, drag, palette, paste, "Try again", several at once, restart, both directions? One guard in the function that all of them pass.
- What worked before that this changes? Test one of those too.
- Search for every use of the old call, and fix or name each one.

## Data and edits (the most serious)

- **Unknown isn't empty.** A failed read, an unreadable row, or a list that isn't loaded yet: does it stay apart from "none" and "0", up to the screen? No `unwrap_or_default()` or `.ok()` on a read that is shown or saved over.
- **Lost answer.** Every write: answer lost but done, lost and not done, refused, and then the person changes it again or restarts. Sent twice? Dropped? "Done" before it is?
- **Overlap.** A second change while the first waits, is sent, or was refused. Which edits must wait for which?
- **Someone else's change.** Only the changed fields are sent, with the value the person saw.
- **Late answer.** It is dropped if its target, a newer choice or the focus has moved on. Fix target and old value when an action starts.
- **Identity.** An id everywhere, never a name, a text or a position in a list. The temporary id of new work is replaced in every place that holds one: dialogs, drafts, drags, filters, settings.
- **Reach.** An edit touches only what the person chose: not hidden or filtered items, other spaces, or sub-tasks nobody named.
- **Retries** wait longer each time, end, and start again when the connection is back. One bad item stops only itself.
- **Limits** on what comes from outside: size, depth, date ranges, type of file.
- **Public or internal:** can this ever show an internal note to a customer?

## Words on the screen

- Is each sentence true in every state that leads to it? Offline, refused, slow, not loaded, no permission, filtered out and gone each have their own, with a next step.
- Does every action that does nothing say why? Look at each early `return`, `filter_map` and `.ok()` in an action.
- Words come from GLOSSARY.md; dates, keys, colours and errors from the shared helpers. No raw API error, `new:` key or raw date.
- Does a number equal the count of what it opens? Try 0, one, an item in two groups, and no estimate.

## Typed text

- List every way a field ends: click elsewhere, Tab, Escape, close, another item, a sync, a restart. Each saves, keeps or asks. Escape never saves, and asks before text is lost.

## Speed

- Nothing in `render` reads the store, parses, sorts a whole list or searches per row. Work it out once when something changes, or in the background.
- Counted with 10,000 work items. A time limit is measured in a release build on a quiet computer.

## Documents

- The plan and DESIGN.md say what the code does, in the same commit. What isn't done or measured is written down as open.

On screen? Also the list in `jirst-screens`.
