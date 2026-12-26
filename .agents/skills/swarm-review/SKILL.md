---
name: swarm-review
description: Use when asked to review a block, a design, a plan or the fixes of a block in a swarm, as a fresh reviewer that did not build it.
---

# Reviewing a block

You find what is wrong before it reaches `main`. You report, the builder fixes. Your task gives the block, its commit and its base. You have **10 minutes**: start with what loses data, and end by naming what you didn't get to.

## How

1. Read the block (`scripts/swarm/queue.py show B07`), its task in the plan (without one, the row is the task), and the diff: `git diff <base>..<commit>`.
2. You share the builder's folder, and they go on working. So read everything from the commit: `git show <commit>:path`, `git grep -n <pattern> <commit>`. Change nothing.
3. Read around the diff: every caller of what changed, and the function that all of them pass through.
4. Go through the lists below, serious first.
5. Then once more, because the first round takes only a few minutes: list everything the diff stores, sends or clears, and for each every **other** place that does the same, also in code that didn't change. What happens when both act, or the other one goes first?

Read only, and run no builds, tests or app. 44 reviewers of this project wrote a test that never finished building. For each finding give the test instead: the builder has everything compiled and runs it in a minute.

## What to look for

**Code**
- Each line of the plan and each named test: is it there, and does the test fail without the code? Weak tests were the most frequent finding of all.
- Each sentence of the help pages of its rows: built, or left out with a reason in the plan?
- The checklist of this project, which `docs/swarm.md` names.
- Fixed questions: what if this read fails and then we save? What if the other side refuses, or its answer never comes? If the app closes halfway? Is this setting mine, this object's or everyone's?

- Without a design reviewer in your task, screens are yours too.

**Design** (screens): the design review in the screen skill that `docs/swarm.md` names, with screenshots in light and dark next to the code. Look at each picture's date: old ones show what is already fixed.

**Plan**
- Every row in scope is covered, and every sentence of its help page has an answer.
- What it says about the outside world was measured, with the request and the answer. Name each assumption.
- Walk through the sequences the tests don't name: a change during a wait, a lost answer, a refusal, a restart.
- Needs name only blocks whose code is used, and no list or file that many blocks extend is left as one file.

**Fixes** (second review): only the diff of the fixes and the findings they answer. For each: which other ways lead to the same state, and are they closed too? What worked before, does it still? Every second review here found one of these two.

## Report

```
Verdict: ready | fix first
SERIOUS  file:line  what goes wrong, for whom, after which steps. Test: <the case that shows it>. Fix: <where all routes pass>
SMALL    file:line  the same in one line
Not checked: ...
```

- **Serious:** lost, doubled, wrong or leaked data, a crash, a part of the plan that is missing, or something nobody can do or reach. Also when it's rare.
- Say per finding whether you read it in the code or suppose it.
- Leave out: the status in the queue and the feature map (landing sets those), offsets under 4 pixels, taste, and what the plan or design document chose on purpose.
