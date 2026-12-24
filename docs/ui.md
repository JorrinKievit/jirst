# Building screens

The owner wants Jirst to be pretty, built with Emil Kowalski's design skills. Jira decides the layout, words, shortcuts and behaviour. How it looks and feels is ours.

The skills are in `.agents/skills`, also reachable as `.claude/skills`. Some can only be started by a person: read their `SKILL.md` directly. They are paid course material, so before this repo goes public they have to be removed, from its history too.

## Per screen

Read a skill at the moment you need it, one or two at a time.

| When | Skills |
|---|---|
| Before building something other apps solved well (command palette, inline editing, undo, date picker) | `emil-ui-research` |
| Unsure between directions | `emil-prototype`: build them, compare screenshots, pick one yourself |
| Structure of a screen, empty and error states, buttons, short texts | `emil-design-foundations` |
| Anything you type in or press | `emil-forms-and-inputs` |
| Cards, menus, dialogs, panels | `emil-surfaces` |
| Text and colour | `emil-typography`, `emil-color` |
| A component others will reuse | `emil-component-design` |
| Dragging cards, resizing panels | `emil-gestures`, `emil-interaction-details` |
| Motion | `emil-animate`, `emil-choreograph`, `emil-apple-design` for springs |
| Long lists, boards with many cards | `emil-performance` |
| The screen works | `emil-ui-polish`, `emil-interaction-details`, `emil-touch-and-accessibility` |
| Try to break it | `emil-break-ui`, `emil-interrupt-ui`, `emil-fix-layout-shift` |
| It looks generic | `emil-unslop-design` |
| None of these fit | `emil-ask-emil` picks one, `emil-design-eng` is the broad one |

**Review:** every block with a screen gets a second fresh reviewer next to the one in [swarm.md](swarm.md). It uses `emil-ui-review` and `emil-review-animations`, and looks at screenshots in light and dark as well as the code.

## Rules

- [DESIGN.md](../DESIGN.md) holds the colours, type, spacing, radii, shadows and motion. Screens use its names, never loose values. Missing something: add it there first, with the job it does.
- The skills are written for the web. Apply the idea with GPUI: theme values for CSS variables, `Animation` and `SpringAnimation` for transitions, `virtual_list` for virtualization. Look in gpui-kit for a component before making one.
- Speed comes first. Switching boards, opening a work item, search and everything done from the keyboard happen at once, without animation. Motion is for what the hand moves, and for showing where something came from or went.
- Follow the system's setting for reduced motion.
- Where a skill says to ask the user, decide yourself and write the choice and reason in DESIGN.md. When the owner corrects something, use `emil-learn-taste` to record it there.
