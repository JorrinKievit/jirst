---
name: swarm-plan
description: Use when a block of a swarm asks to design, plan or split work into blocks, before anything is built, or when an existing plan leaves too few blocks that can start.
---

# Planning blocks

You turn a list of features into a design, plans, and blocks that many threads can build at the same time. The steps around it, such as offering and landing, are in `swarm-build`.

What a plan misses comes back later at many times the price. Measured in this project: a plan review of minutes found 13 mistakes that lost data, and 23 features nobody had noticed cost five extra blocks at the end.

## 1. Know before you design

- **Read the code that is there,** and what other planning threads have pushed.
- **Read the help page of every feature, sentence by sentence.** Each sentence gets a line in the plan: which task builds it, or why not. Three minutes per area.
- **Measure what the outside world does.** Try every request on the test site, also writing, refusing, and with a dead login. Put it in the plan as "What it really does": exact path, status, odd shapes, time. Something that seems impossible: watch in the browser what the original page sends, then look for that in the documentation.
- **Settle what is uncertain** in the feature list from the official documentation. If the source of a feature changes, write down why. Sending someone to the original in a browser is the last resort. A feature that is missing from the list gets a row and a block.
- **List what the test site needs** (apps, accounts, settings) and set it up now, through the browser if needed. Found late, this held up two blocks for hours.

## 2. Design

Behave like the original: where its behaviour answers a question, that is the answer. Write down "Different from the original" with the reason, and "Not verified".

Also design what no feature row asks for, because these came too late: how someone finds the feature, what a screen reader says, thousands of items, edits without a connection, and every kind of place it can be used in.

## 3. Write the plans

Per task: files, public types, behaviour, and named tests with an example ("a sprint closes, next week someone reopens one item"). End with five cases that must not go wrong. Leave private signatures and layout to the builder: nearly every block changed those. A speed target names the amount of data, the computer and that it is quiet.

## 4. Cut it into blocks

Each block is one thread's work: about an hour until its offer.

- **Needs** name only blocks whose code this one uses. Changing the same file is no reason to wait.
- A small part that needs another block becomes a line `**With B46:** ...` in the task, and that block stays out of Needs.
- Split a block when a part can start earlier: the half without a screen, or a component on its own.
- **First block: split the shared lists.** Files where every block adds a line (shell, shortcuts, icons, settings, storage layout) gave 76 of 127 threads a conflict. One file per feature.
- **Polish belongs in each screen block.** Polish per whole part took 6 to 14 hours, and everything after it waited. At most one short polish block per group of screens.
- The final check needs all blocks. Nothing else may need a polish block.

Add them to the queue, one row each: what to build, the task in the plan, its rows, Needs, and the skills it needs.

Done when `scripts/swarm/queue.py waits` shows a longest chain of at most six, `scripts/swarm/queue.py` shows at least eight that can start (or all, if there are fewer), and every feature row is in a block.

## 5. Review

`Follow .claude/agents/plan-reviewer.md` with the design, the plans and the queue. Unlike code, repeat it until a round finds nothing serious: each round took minutes and found more.
