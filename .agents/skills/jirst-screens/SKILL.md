---
name: jirst-screens
description: Use when building, changing, polishing, testing or reviewing anything on screen in Jirst, or when GPUI or gpui-kit behaves unexpectedly (focus, keys, menus, popups, lists, layout, panics while drawing, app tests).
---

# Screens

The owner wants Jirst to be pretty, built with Emil Kowalski's design skills. Jira decides the layout, words, shortcuts and behaviour. How it looks and feels is ours.

- [DESIGN.md](../../../DESIGN.md) holds the colours, type, spacing, radii, shadows and motion. Screens use its names, never loose values. Something missing: add it there first, with the job it does.
- Look in Jirst and in gpui-kit for a component before you make one.
- Speed comes first. Switching boards, opening a work item, search and everything done from the keyboard happen at once, without animation. Motion is for what the hand moves, and for showing where something came from or went. Follow the system's setting for reduced motion.

**Before you write GPUI code, read [gpui.md](gpui.md).** It holds what GPUI does against expectation.

## Which design skill

They are paid course material, so they are in your own skills folder and never in this repo. Without them, DESIGN.md and this page are enough. Read one at the moment you need it. Some can only be started by a person: read their `SKILL.md`. They are written for the web, so apply the idea: theme values for CSS variables, `Animation` and `SpringAnimation` for transitions, `virtual_list` for virtualization. Where a skill says to ask the user, decide yourself and write the choice and reason in DESIGN.md. When the owner corrects something, `emil-learn-taste` records it there.

| When | Skills |
|---|---|
| Something other apps solved well (palette, inline editing, undo, date picker) | `emil-ui-research` |
| Unsure between directions | `emil-prototype`: build them, compare screenshots, pick one yourself |
| Structure, empty and error states, buttons, short texts | `emil-design-foundations` |
| Anything you type in or press | `emil-forms-and-inputs` |
| Cards, menus, dialogs, panels | `emil-surfaces` |
| Text and colour | `emil-typography`, `emil-color` |
| A component others will reuse | `emil-component-design` |
| Dragging, resizing | `emil-gestures`, `emil-interaction-details` |
| Motion | `emil-animate`, `emil-choreograph`, `emil-apple-design` for springs |
| Long lists | `emil-performance` |
| The screen works | `emil-ui-polish`, `emil-touch-and-accessibility` |
| Try to break it | `emil-break-ui`, `emil-interrupt-ui`, `emil-fix-layout-shift` |
| It looks generic | `emil-unslop-design` |
| None of these | `emil-ask-emil` picks one, `emil-design-eng` is the broad one |

## Before you offer it

Polish belongs in the block that builds the screen. In the running app (`jirst-windows-app`), with screenshots of the last commit in light and dark:

1. **Small window.** 720, 900 and 1280 pixels wide with the sidebar and a panel open, 640 high. The name shrinks, buttons stay. A long name everywhere.
2. **Cut text** has a tooltip: `ui::name` with an id per row.
3. **Only the keyboard,** the whole task. One Tab stop per list, with arrows, Home, End, Enter and Shift+F10 inside. The ring is visible, and what gets the focus scrolls into view.
4. **Focus** after closing, deleting, sorting and undoing: name the next place in the same handler, before the focused thing goes away. Press one more key to see where it went.
5. **Nothing moves** when a note, error, spinner or button appears: keep room for it. A list keeps its order while it's open.
6. **Contrast** of each state on each surface it can be on, in both themes: text 4.5:1, icons and rings 3:1. Chosen, focused, open and hovered each look different, and a faint fill is never the only sign.
7. **Screen reader:** each control has a name with its subject ("Remove group Front end"), a role and a state. Changes and errors are announced through `message.rs`.
8. **States:** loading, empty, failed, offline, partial and no permission each look different.
9. **Sync during** a drag, an open dialog and typing. A drop does what the preview showed.
10. **Findable:** someone who knows Jira sees it where Jira has it, and it is in the palette.

## Design review

You get a commit and screenshots. Go through the ten points, with `emil-ui-review` next to it. Skip `emil-review-animations` unless the diff has motion: 60 design reviews found next to nothing about it.
