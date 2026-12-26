---
name: swarm-final-check
description: Use when a block asks for a final check of a part or of the whole app, or for another pass of one.
---

# The final check

A pass tries every feature the way a person would, and compares it with the original. The check is done when a full pass finds nothing. What a pass finds becomes a fix here if it is small, or a new block.

**Start when everything is on `main` and nothing else runs.** The two passes of this project that did took 22 and 43 minutes. The first, on seven branches in review, took five hours.

## 1. Compare with the help pages (no build needed, so first)

One delegate per area, five at once. Each reads the help page of every feature row sentence by sentence next to the code, and reports: sentence, there or not, where. This found the most of all passes, in three minutes per area.

## 2. Try everything

1. Build once and give each tester a copy with its own data folder (`docs/swarm.md` names the skill for running the app). Then no build folder stays busy.
2. Make test data through the API, labelled with the block id.
3. Up to four testers, each with a list of rows. Their brief:

> Try each of these rows in the app: \<rows>. Program and data: \<name>. For each row: the main path, the same with only the keyboard, with a long name, at 720 pixels wide, in light and dark, without a connection, and in each kind of space. Report per problem: steps, what you saw, what the original does, a screenshot, and the cause as file:line. End with a table of every row: fine, partly, or not tried and why.

4. Look yourself at what crosses areas: starting for the first time, signing out, moving between screens, words and dates that differ per screen, and how you find each feature.

## 3. Handle what they found

Check each finding in the code, because a picture that was taken too early looks like a bug. Fix the small ones together, with a test each. Make blocks of the rest, and put them in the Needs of the final check, so the next pass waits for them. They don't need the final check themselves: that would lock both.

Then offer and land as in `swarm-build`. In the note of the block: what was tried, what wasn't and why, so that the next pass only does the rest and what changed since.

Something found? Then there is another pass: after landing, `scripts/swarm/mark.sh <block> todo`, before you wake the orchestrator.
