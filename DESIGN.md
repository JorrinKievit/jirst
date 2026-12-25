# Design

How Jirst looks. Jira decides the layout, words and behaviour, see [docs/ui.md](docs/ui.md). This file decides the rest.

See it all with `scripts/win.sh run -p jirst -- gallery`: every colour, text style and component, and a sample board, in light and dark. A new shared component gets a place there.

## The idea

A board is a row of troughs with cards in them, and a card looks like something you can pick up. Everything around the cards is quiet, so that colour can mean something: a status, a work type, a priority, or "this is the one you have open".

People look at this all day, so it is calm and dense: 14 pixel text, few lines, no decoration.

## Colours

The values are in [theme.rs](crates/app/src/theme.rs), and screens get them with `cx.roles()`. Never write a colour in a screen, and don't use `cx.theme()` for colours: that one is for GPUI Kit's own components, and is filled from these roles. Tests check that this list equals the code, that text has at least 4.5:1 on every surface (on `pressed` only `text` does), and that screens have no colours of their own.

Values are OKLCH: lightness, chroma, hue. To repair contrast, change only the lightness. Changing a colour means changing it here and in `theme.rs`.

### Surfaces, from low to high

| Role | Light | Dark | Job |
|---|---|---|---|
| `page` | 0.985 0.002 215 | 0.215 0.008 215 | Behind everything: the board, the sign-in screen |
| `chrome` | 0.965 0.004 215 | 0.185 0.008 215 | The frame around the work: sidebar, status bar |
| `sunken` | 0.95 0.005 215 | 0.18 0.008 215 | Something that holds other things: a column, a code block |
| `raised` | 1 0 0 | 0.265 0.01 215 | Something you can pick up or that lies on top: a card, the work item panel |
| `raised_hover` | 0.98 0.004 215 | 0.31 0.012 215 | A card under the pointer. `hover` would make it darker than its column in light |
| `menu` | 1 0 0 | 0.3 0.012 215 | What floats: menus, dialogs, tooltips, the command palette |
| `hover` | 0.93 0.007 215 | 0.335 0.013 215 | A button or row under the pointer |
| `pressed` | 0.9 0.009 215 | 0.37 0.014 215 | While pressed. Also behind the empty person |
| `selected` | 0.925 0.035 205 | 0.32 0.05 205 | Chosen or open: the current board, the open card, a filter that is on |
| `flagged` | 0.955 0.065 95 | 0.31 0.055 90 | A card with a flag. It wins from everything but `selected` |
| `flagged_hover` | 0.935 0.08 95 | 0.34 0.06 90 | That card under the pointer |

### Text and lines

| Role | Light | Dark | Job |
|---|---|---|---|
| `text` | 0.24 0.015 215 | 0.94 0.005 215 | All text to read |
| `text_muted` | 0.48 0.018 215 | 0.755 0.012 215 | Text next to the main thing: keys, counts, times, field names |
| `line` | 0.9 0.006 215 | 0.32 0.011 215 | Between two areas. Decoration, so it may be faint |
| `line_input` | 0.61 0.015 215 | 0.615 0.014 215 | The edge of something you type in or press, an empty star, and a switch that is off. At least 3:1 |

### Accent

| Role | Light | Dark | Job |
|---|---|---|---|
| `accent` | 0.46 0.078 205 | 0.52 0.088 205 | The one main button of a screen, a checked box |
| `accent_hover` | 0.41 0.07 205 | 0.55 0.092 205 | That button under the pointer |
| `accent_pressed` | 0.36 0.061 205 | 0.48 0.081 205 | That button while pressed |
| `on_accent` | 1 0 0 | 1 0 0 | Text on `accent` and `danger_fill` |
| `accent_text` | 0.46 0.078 205 | 0.76 0.105 205 | Links, the focus ring, progress, the text of a button that is on |

### Messages

| Role | Light | Dark | Job |
|---|---|---|---|
| `danger` | 0.52 0.19 25 | 0.73 0.15 22 | Text and icon of an error, high priority |
| `danger_fill` | 0.52 0.19 25 | 0.55 0.19 25 | A button that deletes something |
| `danger_hover` | 0.48 0.18 25 | 0.51 0.18 25 | That button under the pointer |
| `danger_pressed` | 0.44 0.18 25 | 0.47 0.17 25 | That button while pressed |
| `warning` | 0.52 0.11 70 | 0.8 0.13 78 | Needs attention, nothing is lost: offline, a column over its limit |
| `star` | 0.62 0.13 75 | 0.8 0.13 78 | A filled star |
| `danger_tint` | 0.945 0.025 20 | 0.295 0.05 22 | Behind text: an error panel or a red label that someone wrote in Jira |
| `warning_tint` | 0.95 0.04 85 | 0.3 0.04 78 | The same for a warning panel or a yellow label |
| `info` | 0.44 0.14 255 | 0.83 0.08 250 | The icon of an info panel, the text of a blue label, a function in a query |
| `info_tint` | 0.945 0.025 250 | 0.29 0.05 255 | Behind it |
| `note` | 0.46 0.17 305 | 0.83 0.1 305 | The icon of a note panel, the text of a purple label, a word such as `AND` in a query |
| `note_tint` | 0.945 0.028 305 | 0.29 0.055 305 | Behind it |
| `success` | 0.42 0.1 152 | 0.84 0.12 155 | The icon of a tip panel, a success panel or a decision, the text of a green label, a value in a query |
| `success_tint` | 0.945 0.035 152 | 0.285 0.045 155 | Behind it |

### Statuses. Jira gives every status one of these three

| Role | Light | Dark | Job |
|---|---|---|---|
| `todo` | 0.42 0.02 215 | 0.86 0.01 215 | Text of a status in "To do" |
| `todo_tint` | 0.91 0.008 215 | 0.35 0.012 215 | Behind it |
| `in_progress` | 0.44 0.14 255 | 0.83 0.08 250 | Text of a status in "In progress" |
| `in_progress_tint` | 0.92 0.035 250 | 0.35 0.08 255 | Behind it |
| `done` | 0.42 0.1 152 | 0.84 0.12 155 | Text of a status in "Done" |
| `done_tint` | 0.92 0.06 152 | 0.34 0.065 155 | Behind it |

### Work types. Only for icons

| Role | Light | Dark | Job |
|---|---|---|---|
| `epic` | 0.55 0.19 305 | 0.72 0.15 305 | Epic |
| `story` | 0.56 0.13 150 | 0.74 0.14 152 | Story |
| `task` | 0.56 0.15 250 | 0.72 0.13 250 | Task and Sub-task |
| `bug` | 0.57 0.19 25 | 0.7 0.17 25 | Bug |

### Card colours. Someone chooses what they mean, in "View settings"

| Role | Light | Dark | Job |
|---|---|---|---|
| `card_red` | 0.58 0.2 25 | 0.68 0.18 25 | Red |
| `card_orange` | 0.61 0.16 50 | 0.75 0.15 55 | Orange |
| `card_yellow` | 0.61 0.12 90 | 0.84 0.15 95 | Yellow |
| `card_green` | 0.56 0.14 150 | 0.74 0.15 150 | Green |
| `card_teal` | 0.56 0.095 190 | 0.76 0.11 190 | Teal |
| `card_blue` | 0.5 0.17 258 | 0.64 0.17 258 | Blue |
| `card_light_blue` | 0.61 0.12 235 | 0.81 0.1 232 | Light blue |
| `card_purple` | 0.52 0.2 305 | 0.68 0.17 305 | Purple |
| `card_grey` | 0.58 0.01 215 | 0.66 0.01 215 | Grey, for cards that match nothing |

Only for the strip on a card, a cover, the square that explains it, the square in front of a classification level, and the line under the title of a gadget. A white gadget has `line` there. At least 3:1 on a card.

### Colours of epics. Someone chooses one in Jira or here, and everyone sees it

| Role | Light | Dark | Job |
|---|---|---|---|
| `on_epic` | 0.24 0.015 215 | 0.24 0.015 215 | Text on the first seven. The other seven have `on_accent` |
| `epic_purple` | 0.8 0.1 305 | 0.74 0.12 305 | Purple |
| `epic_blue` | 0.8 0.09 250 | 0.74 0.11 250 | Blue |
| `epic_green` | 0.82 0.13 150 | 0.76 0.13 150 | Green |
| `epic_teal` | 0.82 0.09 195 | 0.76 0.1 195 | Teal |
| `epic_yellow` | 0.87 0.14 95 | 0.82 0.14 95 | Yellow |
| `epic_orange` | 0.8 0.12 60 | 0.76 0.13 60 | Orange |
| `epic_grey` | 0.82 0.008 215 | 0.7 0.01 215 | Grey |
| `epic_dark_purple` | 0.46 0.18 305 | 0.52 0.18 305 | Dark purple |
| `epic_dark_blue` | 0.46 0.15 255 | 0.52 0.15 255 | Dark blue |
| `epic_dark_green` | 0.46 0.1 150 | 0.52 0.115 150 | Dark green |
| `epic_dark_teal` | 0.46 0.078 195 | 0.52 0.088 195 | Dark teal |
| `epic_dark_yellow` | 0.5 0.1 85 | 0.54 0.11 85 | Dark yellow |
| `epic_dark_orange` | 0.5 0.14 45 | 0.54 0.15 45 | Dark orange |
| `epic_dark_grey` | 0.46 0.015 215 | 0.52 0.014 215 | Dark grey |

`epic_colour` in [ui.rs](crates/app/src/ui.rs) gives each of Jira's 14 names its colour, its text and what to call it. For the square in front of an epic, and for `EpicLozenge`, the name of a parent on a card and on a row of the backlog. The text on them has at least 4.5:1. An epic without a colour is purple, as in Jira. The square needs no contrast of its own, because the name of the epic is always beside it. `bar_colour` makes a bar of the timeline of it: the edge is the other one of its pair, pale or dark.

### Charts

| Role | Light | Dark | Job |
|---|---|---|---|
| `day_off` | 0.955 0.005 215 | 0.23 0.009 215 | Behind days nobody works, in a chart on `raised` in the calendar, and days of another month in the calendar of a dashboard |
| `chart_1` | 0.5 0.15 255 | 0.62 0.16 255 | The first series, or the only one |
| `chart_2` | 0.53 0.13 50 | 0.62 0.15 50 | The second |
| `chart_3` | 0.63 0.105 185 | 0.8 0.13 185 | The third |
| `chart_4` | 0.5 0.18 300 | 0.62 0.17 300 | The fourth |
| `chart_5` | 0.62 0.16 148 | 0.8 0.16 148 | The fifth |
| `chart_6` | 0.5 0.17 355 | 0.62 0.18 355 | The sixth |
| `chart_7` | 0.64 0.13 90 | 0.82 0.15 90 | The seventh. Also the scope of a sprint, epic or version |
| `chart_8` | 0.5 0.18 25 | 0.62 0.18 25 | The eighth |

Always in this order, and never a ninth: put the rest together as "Other". Dark and light take turns, so neighbours also differ for people who can't tell red from green, and a test measures that. At least 3:1 on `raised`.

A chart names a colour with `ChartColour`. What has a meaning keeps it: `Done` is `done`, `Remaining` is `in_progress`, `Scope` is `chart_7`
and `Quiet`, for a guideline, a commitment or a forecast, is `line_input`.
An area is filled with `chart_wash` and has its own colour as edge. A band behind dots has `band_wash`, because the dots matter more.

## Text

The font of the system: Segoe UI on Windows. It has every script Jira users write in, costs no start-up time, and its digits have one width, so numbers line up. Only two weights, normal and semibold. Medium doesn't exist in Segoe UI and would look like one of the other two.

| Style | In code | For |
|---|---|---|
| Title | `text_xl`, semibold | The work item's summary in the panel, the title of a screen |
| Heading | `text_base`, semibold | The name of the board |
| Body | `text_sm` | Everything else. `READING` line height for paragraphs, `TIGHT` on cards |
| Small | `text_xs` | Keys, counts, times, statuses, column names |
| Headings in rich text | `text_style` in [rich_text.rs](crates/app/src/panel/rich_text.rs) | Level 1 to 6: 18, 16, 14, 14 muted, 12 and 12 muted, all semibold. Never larger than the summary above it |
| Code | The same function | 14 in the font for code, in a line of text too |

Text that is cut off gets a tooltip with all of it. The exception is the summary, parent and sub-tasks on a card, because opening it shows the rest.

## Space and shape

- Spacing uses GPUI's steps of 4 pixels (`gap_1`, `p_2`), with half steps inside a card. Things that belong together sit closer than things that don't: a heading has more room above it than below.
- Buttons and inputs are 32 pixels high, `small` ones in the sidebar 24 and `xsmall` ones in the status bar 20, rows in the sidebar 28, a space heading 38 with its extra room above it.
- Corners: 3 for labels (`radius_tokens().sm`), 6 for buttons, inputs and cards (`radius`), 10 for columns and dialogs (`radius_lg`). A column has 4 of padding, so its cards follow its corner: 10 - 4 = 6.
- A line separates areas, a shadow lifts. Never both on one thing, except what floats: there GPUI Kit uses both. `raised_shadow` is for a card, `lifted_shadow` for a card in the hand. In dark a shadow is a thin light ring.

## Motion

GPUI Kit's speeds, from `theme.motion_tokens()`: fast (120 ms) for tooltips, normal (180 ms) for dialogs, slow (280 ms) for a card that lands. What happens hundreds of times a day has none: switching boards, opening a work item or a menu, search, and everything from the keyboard, also a dialog that a key opens.

## Components

Shared ones are in [ui.rs](crates/app/src/ui.rs). For the rest, use GPUI Kit.

- **Button**: one `primary` per screen. Next to it the default one. `ghost` for tools and filters, with `chosen()` for one that can be on, `danger` only to confirm deleting. An icon alone gets a tooltip. Not for opening a web page, because it looks like something will change: use GPUI Kit's `Link`.
- **Input**: always a label above it, or `aria_label` in a toolbar. Wrong: `wrong()` for the edge, and a sentence that says how to fix it. Off: `sunken` background, `line` edge and `text_muted`, because GPUI Kit's own looks like another kind of input.
- **Card**: in [card.rs](crates/app/src/board/card.rs). The summary first, at most 4 lines, then the parent, the sub-tasks behind "1 of 3 done", and work type, key, priority and assignee, as in Jira. The key is a link to Jira, without the colour of a link, because every card has one. `Open` is the one in the panel, `Lifted` is in the hand, and `focused` is the keyboard, which can be on an open card too. Not for things outside a board, because it looks like something you can drag: use a row, as for child items.
- **The strip on a card**: 2 pixels, inside its left edge, in the colour someone chose in "View settings". A screen reader gets "Card colour: Red".
- **What a card shows**: from top to bottom the cover, the summary, the fields that someone chose, the parent, the sub-tasks, and the row with the key. That row has, always in this order, the dots for days, the estimate, links, development, the flag, the mark, the priority and the person. What doesn't fit next to the key goes to a second line, on the right, so the key can always be read. A chosen field is one line: its name in `text_muted`, at most 45% of the width, and its value. A list shows three and "+9". This is where a card does have tooltips, because opening it to read a label is a detour.
- **Dots for days in a column**: 4 pixels each, one to seven, as in Jira. No dots on the first day. They say nothing by themselves, so the tooltip has the number.
- **Estimate on a card**: a number on `sunken`, so it isn't read as a count. On a flagged card `pressed`, because `sunken` can't be seen there.
- **Linked work items on a card**: the link icon with a number opens a list below that row, inside the card, by relation. It shows ten, and the panel has the rest. "Unlink" asks first. One that Jirst has no copy of opens in the browser.
- **Development on a card**: the icon of the furthest step, or a cross in `danger` when a build failed. A button and not a `Link`, although it opens the browser, because GPUI Kit's `Link` can't be reached with Tab. Its tooltip ends in "Open in browser".
- **Flagged card**: `flagged` behind it and a flag in `warning`. The strip stays. The one that is open is `selected`, and keeps its flag.
- **Cover**: up to the edges of the card, 24 pixels for a colour and 120 for a picture. That room is there before the picture is, and when it can't be had there is a small icon in it. You choose one in a list of 280 pixels, where the first colour has the keyboard.
- **Swimlane**: a chevron, the icon of what it is about, its title and "3 work items", with a link to the work item if it's about one. The titles of the columns stay above the lanes. Each lane has troughs of its own.
- **Filter bar**: search first, then people, lists, custom filters and "Clear filters". A list says how many are chosen: "Label: 2". It stays open while you choose, and a filter that is on has the look of `chosen()`. Someone who is chosen gets a ring. "Clear filters" has its own room on the right, so the first filter doesn't move the board. The search is 200 pixels wide, a custom filter at most 240, and a list 280 by at most 320.
- **Filter panel**: every field to filter on, in [filter_bar](crates/app/src/filter_bar.rs). It is 320 pixels wide, in the place of "View settings", and only one of the two is open. The title and "Add field" stay in view while the fields scroll. At the top are three filters that people use every day, as buttons that are on or off. A field is a small heading with its control below it, and "..." has "Move up", "Move down", "Pin to the bar" and "Remove field". A handle in the margin drags it, and a line of 2 pixels in `accent_text` shows the place. Near the top or bottom the panel scrolls along. A field without a filter says "Any" in `text_muted`. A list opens over the panel, with "Is" and "Is not" above it, and how many cards have each choice at the right. A date, a number and a text start with a button that says what kind of filter it is, such as "Between" or "The last". A choice counts at once. Only words in a long text wait until someone stops typing, because Jira has to look for them. A filter on a field that isn't in the panel shows below the others, so none is hidden.
- **FilterBar**: a button per field, that says its filter in words: "Status: Not Done". On the board it is last in the bar, with the pinned fields and every filter that the other buttons can't say. While a button is open its words stay as they were, so nothing moves with each choice. While the panel is open it isn't there, because the panel says the same. "More" adds a field, for a screen that has no panel, and such a field has "Remove field" at the bottom of its popup. It holds no filters itself: the screen gives them, and gets what someone changes.
- **Sidebar**: the list of boards is one tab stop. The row that the keyboard is on gets a ring of 2 pixels in `accent_text`, around the name and the star. The button that hides the sidebar is left of the name of the board, so it's in the same place when the sidebar is gone.
- **Tabs of a board**: a row of 32 pixels between the name of the board and its filters, in [screens.rs](crates/app/src/screens.rs). The one that is open has `accent_text` and a line of 2 pixels below it, the others `text_muted`. It isn't beside the name, because a space can have nine tabs. A board with one tab has no row. When they don't fit, the row scrolls sideways and shows a scrollbar. It is one tab stop, and the line doesn't slide, because people switch all day.
- **Screens in the sidebar**: rows with an icon above "Starred", for screens that belong to no board. They look and work as the rows of boards.
- **Keyboard on the board**: the cards together are one tab stop. After it come the buttons above the columns and those in the selected card. A selected card has a thin edge and a fill; when the keyboard is there, the edge is 2 pixels. A sub-task has the ring itself while you see it. While no card is selected, the ring is around the whole board. Rings show only after a key, not after a click.
- **Keyboard shortcuts**: a dialog with a line per shortcut, the name on the left and the keys on the right. Turned off, a key that types a character isn't in the list any more, because it doesn't work.
- **Stand-up**: a panel of 280 pixels left of the columns, where Jira has it. It starts and ends in "…" at the end of the filter bar. The timer is a ring of 64 pixels in `accent_text` that empties once a second, with the time in it. When time is up it says so in `warning`, and nothing moves on. The next person gets two minutes at once while time runs or is up, and after a pause or stop it waits for "Play". A tick in `done` is for who had their turn. "Remove" is always there, small and muted, so the keyboard finds it too. When nobody is left, "End stand-up" is the primary button. Escape doesn't end a stand-up. The panel of a work item leaves the columns their 280 pixels next to it, or takes the place of both. With less motion the ring stays full.
- **Full screen**: the board or the backlog without the sidebar, the name above it and its tabs. The status bar stays, because it says when an edit needs someone. The button is at the end of the filter bar, and stays there on a board without cards. It opens without motion. Escape first closes what is open, and a selected card isn't open.
- **View settings**: a panel on the right, 320 pixels, beside the columns so you see what a choice does. A choice is a button with a menu, because a board can have six of them. What belongs to a choice, such as its queries, is 8 pixels below it, and the next choice 16. A colour that can be changed has a small arrow. Something wrong in a query is said below that query, when you leave it, and goes as soon as it is right.
- **JqlEditor**: a query, in [jql_editor.rs](crates/app/src/jql_editor.rs). It looks like an input, in the normal font because a panel is narrow, and grows from one line to six. "Expand" gives it line numbers and a grip to make it higher. Every part has a shape of its own too: a field is semibold, a word such as `AND` semibold and slanted, a function slanted, a value has a thin line under it, and an operator is plain and muted. A person is one piece with their name. What is wrong has a wavy line in `danger`, and the screen says why below the field. The list of suggestions stands under the word it completes, without animation. Not for one word to search for: use an input.
- **All work**: in [all_work.rs](crates/app/src/all_work.rs). Left the list of filters, 200 pixels, that can be hidden, and that goes away by itself when the screen is narrower than 640 pixels. Then the search, the number of work items with "Refresh (3 new, 1 gone)" beside it, and the table. What there is to say about the answer is below the table, as below a board. While Jira answers, the old rows stay, in `text_muted`.
- **WorkTable**: work items as rows of 36 pixels, in [table.rs](crates/app/src/all_work/table.rs). Use it for every list where someone changes fields or sorts. The boxes and the first column stay in view. A click on a header sorts up, then down, then as before, and Shift adds a second field. The menu of a header sorts and does what dragging does: move, make wider, hide. Alt+Down opens it for the cell where the keyboard is. A cell looks as in the panel, on one line, and opens its `FieldEditor` in its place. Status and assignee open their own list, and a long text opens the panel, because a row has no room for it. A click on the key opens the work item. Rows keep their place after an edit and after sync, because a row must not move away from someone who works in it.
- **Boxes in a table**: apart from the cell where the keyboard is. The bar for several cards shows from the first box. Space ticks, Shift+click takes everything up to a row, and the box in the header takes all.
- **Rows with children and groups**: a WorkTable after `show_rows`, in [tree.rs](crates/app/src/all_work/tree.rs). The first column is "Work", with the arrow, type, key and summary, and stays first. A child is 20 pixels further to the right. A row that is only there for its child is in `text_muted`. A group is its name in semibold with the count in `text_muted`. "+" to make a child shows on the row under the pointer and the one the keyboard is at, and is "Create child item" in its menu. The new row starts at the level it gets, and "+ Create" is a row of its own at the end. While you drag, a line of 2 pixels in `accent_text` shows the place. It starts at the icons of the level where the row ends up, so you see its new parent. `selected` marks the row that becomes the parent, and a row that can't be one stays as it is.
- **Summary of a space**: in [summary.rs](crates/app/src/space/summary.rs). The filters, four numbers, and below them two columns of parts on `raised`. From 760 pixels wide; below that the numbers are two by two and the parts below each other. Everything with a number opens the list with exactly those work items, so all of it reacts to the pointer and the keyboard. A zero doesn't, and is muted. Each part is one tab stop: the arrow keys go through its rows, and what has the keyboard scrolls into view. Statuses are a pie, because they are shares of a whole, and priorities bars, because they have an order. Types of work and people are rows with a bar in `chart_1`, because their names are long. A part shows eight rows and then "Show all 23". The numbers have no icons or arrows: Jirst doesn't know if more is better.
- **List of a space**: in [list.rs](crates/app/src/space/list.rs). First the search and filters, then the count with "Refresh", and at the right "Group", "Add column", the saved views and "…". In a narrow window those go to a second line. What someone changes there shows at once. What Jira or a changed cell would move waits for "Refresh", so a row never goes away from under the pointer.
- **Timeline**: `Timeline` in [timeline.rs](crates/app/src/timeline.rs), beside the WorkTable of a list, with one scroll position for both. The line between them can be dragged. A bar is 24 pixels high in a row of 36, with the summary on it, and the assignee when it is wider than 120 pixels. Work with one date is a dot in the colours of a bar, and its name has the background of the row. A bar whose dates come from its children has stripes, lighter under dark words and darker under light ones, and it fades and has no edge at a side where a child has no date. A bar narrower than 24 pixels can only be moved, not stretched. A release that is out has a check, and one that is late a triangle. Out of view it leaves an arrow at that edge. Above the bars are the sprints, the releases, and two lines with days. Today is a line of 2 pixels in `accent_text`, with "Today" in `accent` above it, and behind the bars. The bars keep at least 300 pixels, so the tools fit. The zooms are at the bottom right, as in Jira, with "Legend" beside them. In a pane narrower than 640 pixels they are one menu.
- **Dragging a bar**: it moves by whole days, right under the pointer, with its two dates beside it. Children move along at the same time. When work goes by sprints, the open sprints get an outline, the one below the bar is in `selected`, and its name shows. Nothing animates, also not when zooming or scrolling: the day under the pointer stays where it is. Escape puts the bar back.
- **"+" between two rows**: only on a timeline, on the line below the row under the pointer, as in Jira. In a list it would be one control too many.
- **Saved views**: `Views` in [views.rs](crates/app/src/space/views.rs), one button for every list, timeline and plan. Its label is the open view, with ", changed" when the screen isn't as it was saved. Deleting doesn't ask, because "Undo" stays until the list closes.
- **Basic and JQL**: two buttons at the right of the search. A query that Basic can't show opens in JQL by itself. Someone who asks for Basic then reads "This query is too complex for Basic".
- **"…" on a card**: top right, over the card, while the pointer is on it, or on the selected card after a key. It opens the same menu as a right click and Shift+F10: see "Actions of a work item". It has no room of its own, because summaries need it more.
- **Dragging a card**: the card in the hand follows the pointer without delay and doesn't tilt. The one on the board stays in its place at 40% (`LEFT_BEHIND`), and nothing else moves. The column under the pointer gets an edge of 2 pixels in `accent_text`, and a line of 2 pixels shows the place. It has round ends beside the column, because the card in the hand covers the rest. A column that doesn't take the card fades behind `page` at 60% (`veil`). The column under the pointer says why it is special in a small text at its top: "Not allowed from here", "Asking Jira…", "Jirst doesn't know if it can go here", "Ordered by the board's filter" or "Stays in its own swimlane". One with several statuses shows a part per status over its cards, below its name. The part under the pointer has the edge in `accent_text` on `selected`, the others `line` on `sunken`, and one that doesn't take the card has muted text. When dropped, the card flies to its place in 280 ms. That is only a picture: the card is there at once, and can be taken again. A sub-task doesn't fly, because it stays in the card of its parent.
- **Several cards**: Ctrl+click adds one, Shift+click takes everything up to it, and Shift+J and Shift+K do that from the keyboard. Each of them has the fill and thin edge of a selected card. The panel shows the last one. Escape goes back to that one first.
- **Bar for several cards**: below the columns while more than one is selected, so no card moves. "4 selected", then "Change status", "Edit fields", "Assign to" and "Comment", and the rest behind "More actions", with "Clear selection" at the end. What a button opens stands above it, so the bar stays in sight. The menu of one of those cards, its shortcuts and the palette are about all of them too. A card outside the selection keeps a menu of its own.
- **Dragging several cards**: the one that was taken is on top, with the edge of a second card below it and the number in `accent` at its corner. The others stay at 40%, as the one in the hand does. A column that takes only some says "3 of 4 can go here". Those that can't go stay, and a message says which. "Move to top" and "Move to bottom" are for one card, and say so.
- **Mark on a card**: an amber triangle beside the assignee, when an edit needs someone. It says what is wrong in a tooltip and to a screen reader: "Someone else changed this". The menu of that card then starts with "Show pending edit". On a parent it can be about a sub-task, and then it starts with the key of that one. An edit that only waits gets no mark, because the status bar counts those.
- **Status menu**: the status that Jira has is first. The check mark and the keyboard start at what shows now, so Enter alone changes nothing. While an edit waits, those two differ, and the first one says "Undo your change". Then "Move to", with the name of the transition and the status it leads to if that differs. What keeps the status is apart, below "Keeps the status".
- **Status menu for several**: one row per status, in the order of the board. "2 of 3 can go there" is beside a status that not all of them reach. Two statuses with the same name have the key of their space beside them.
- **People menu**: a search field with "Unassigned" and yourself first, then who has work in the space, then Jira's answer. While someone searches, people come before "Unassigned", because Enter takes the first one. Jira's people come at the end of the list, so nothing moves under the pointer. Someone's email shows only when two people have the same name.
- **Command palette**: 640 pixels wide, from a fixed height, so the field stays in place while the list changes. There is no shade behind it and it opens without motion, because people use it all day. A row has an icon, a name and small muted text about it. The keys of an action are on the right, and a chevron means that it asks something more in the palette. The best match is selected, whatever group it is in. The selected row has a bar of 2 pixels in `accent_text`, because the fill alone is too faint in dark. Before typing, the work item that is open isn't in the list, because someone is there already. Escape takes back what was typed, then the page, and then closes. A page has its title and a way back above the field, and no heading in the list.
- **Create dialog**: 640 pixels, "Space" and "Work type" side by side on top, then the summary, the description and what is required, then the chosen fields. The keyboard starts in the summary. "Configure fields" and "Create another" are left in the bottom row, "Discard", "Minimize" and "Create" on the right. What doesn't fit another space or work type is named in one line and comes back when you switch back. A field that is wrong gets Jira's own words below it.
- **The bar of a new work item**: 320 pixels, bottom right, 40 above the bottom so the status bar stays free. It has the summary and a cross. Put away with the mouse, it comes up 8 pixels in 180 ms, so you see where the dialog went. With a key it is there at once. There is one: `C` opens it again.
- **"+ Create" on the board**: below the last card of a column, 32 pixels, muted. In a swimlane every cell keeps that room, and the button shows while the pointer is in the cell. Between two cards a line of 2 pixels with a round "+" of 20 comes after the pointer rests there for 300 ms, because it passes there all the time. It isn't there when a filter decides the order. The field that opens looks like a card, with the summary, the work type and, on a board with several spaces, the space. Enter makes the card and leaves the field open. A message comes only when the card isn't where you made it.
- **Backlog**: the lists of a board below each other on `page`, with one scrollbar for all. The name of the list you are in stays on top, 40 pixels high. A list has its name, "Active" as a status on a sprint that runs, its dates and how much work is in it, and on the right three sums of the estimates in the colours of the status categories. A sum of 0 has no colour. Below 560 pixels the dates and sums go, because the name matters more. The goal of a sprint is on a line of its own below that.
- **Row in the backlog**: 36 pixels, or 28 with "Compact", on `raised` with a `line` below it. From left to right a box to select it, a chevron when it has sub-tasks, the work type, the key and the summary, and then the version, parent, due date, status, priority, estimate and assignee. "View settings" hides each of them but the summary. The estimate and priority have a fixed place, so the values are below each other. A click on a value opens its editor over that value, so nothing around it moves. The rest of the row opens the panel. Tab stops only at the values of the selected row.
- **Dragging rows**: as on the board, the row in the hand follows the pointer and the one in the list stays in its place at 40%. The list under the pointer gets an edge of 2 pixels in `accent_text`, and a line of 2 pixels shows the place. On the name of a list the work goes to its top, and in a folded list to its bottom. Near the top and bottom the page scrolls. Rows don't fly to their place, because the place is where the pointer is.
- **Line between two lists**: the edge between a sprint and the next list can be dragged, to take rows into the sprint or out of it. It shows when the pointer is on it. While you drag it says "3 work items, 8 points to Sprint 12", and the rows move only when you let go. With the keyboard, Up and Down choose, Enter moves them, and Escape or anything else stops. Escape works while dragging too.
- **"+ Create" in the backlog**: below each list, and a "+" between two rows, as on the board.
- **Epics and versions next to the backlog**: in [groups.rs](crates/app/src/board/backlog/groups.rs), a panel of 280 pixels on the left, where a stand-up is on the board. It shows one of the two. A row is 48 pixels: the square with the colour of an epic, its name, how many work items it has, and the progress bar of Releases. A click on it filters, and Ctrl+click filters on several. The chevron opens the dates, the numbers per status category and two buttons, so filtering and reading are apart. While rows are in the hand, the one under the pointer gets `selected`, and one that takes none of them fades behind `veil`. "No epic" and "No version" are last and take something away. Epics can be dragged to another place, with the line of 2 pixels that rows have, and "Move to top" does it without a mouse. The colour, "Mark as done" and the order are in "…", because people need them once per epic. The backlog keeps at least 280 pixels: in a narrower window the panel waits until there is room. While the versions show, rows have theirs from 560 pixels.
- **EpicLozenge**: the name of a parent that is an epic, in the colour of that epic, on a card and in a row of the backlog. Another parent stays an icon with a name.
- **"New" for a key**: where the key of a work item will be until Jira gives one. No links to Jira there, because there is nothing to open yet.
- **Pending edits**: "1 edit pending" on the right in the status bar, from two seconds after a change. A triangle is there when one needs someone. It opens a list above it: what changes on which work item, how it is going, and the buttons that solve it. An edit that went well says nothing, because the change is already on the screen.
- **Edits of several work items**: one row in that list, which opens to a row for each. It says how many are still to go, and "Discard the rest" stops those that Jira doesn't have yet. The status bar says "Saving 84 of 100". When Jira refuses some, one message comes at the end, with each reason once and the keys it is about.
- **Form of a move**: a dialog named after the transition, which is also the text on its button. Required fields have a mark. Its fields are `FieldEditor`s, so it can fill in the same kinds as the panel. If Jirst can't fill in a required field, there is a link to Jira instead of that button. If the form can't be saved, it stays open with what was typed. Escape asks first when something was filled in; Cancel doesn't.
- **Form of a move for several**: one form for each transition, with "For 12 work items" below its title. Cancel puts only those back. A field starts filled in when all of them have the same value, and says so when they differ. The next form waits until this one is closed.
- **Clone, Move and Delete**: dialogs of 520 pixels, without an entrance. What stays behind, moves along or can get lost is a line above the buttons, outside the part that scrolls. A button that can't do anything now isn't there: while Jira is asked, after a failure, and when Jirst can't fill in a required field, which has a link to Jira instead. Escape asks first when something was chosen or filled in. In "Clone", the boxes that can add lines come first, so nothing moves under the pointer. "Move" asks only for what the new space needs. "Delete" names each sub-task that goes too and has you type the word, and Page Up and Page Down scroll its list while the keyboard is in that field. When something was added meanwhile, it empties the field and asks again.
- **A work item that can't change**: a line on `sunken` at the top of the panel says that it is moving or archived, with "Stop" or "Restore". Everything that changes it is gone meanwhile, and the menu only has what shares it. The message after archiving stays until someone closes it, because no list has archived work items. It isn't there when the panel shows this line.
- **Work type**: the icon at the top of the panel is a button with the work types. One with "…" needs more than that and opens "Move".
- **Edit fields**: a dialog with the fields that all selected work items have. Each starts at "Keep as it is", in a button of 152 pixels before the place for the value, so the values line up. A list has "Add", "Remove" and "Replace with", another field "Change to". "Clear" is a choice of its own, and a field left empty is wrong, so nobody empties a field by accident. "Add" and "Change to" open the field at once. `L` starts at the labels. "Save" scrolls to the first field that is wrong. The list ends halfway a row, so it shows that there is more. Above the buttons it says what will happen: "Change priority and labels of 12 work items".
- **Comment on several, and a flag**: a dialog with the comment field. For a flag the comment is optional. Work items in a service space get none, and a line above the buttons says how many.
- **Dialog that waits**: in [waiting_dialog.rs](crates/app/src/waiting_dialog.rs), for a change to a sprint, version, filter or board. While Jira answers, the button turns and "Cancel" is "Close", because closing doesn't stop it any more. Then the answer comes as a message. What is wrong with a field is said at that field, and the rest above the buttons: with the icon of `problem` when Jira said no, and with `TriangleAlert` in `warning` when trying again can still work. When someone else changed the same thing, both values are there, with "Use theirs" and "Keep mine" in the place of the main button. The fields are off until someone chooses, and no button has the keyboard, so a second Enter replaces nothing. "Use theirs" also fills in the fields. Escape asks before it throws away what someone filled in. When the dialog is closed already, a message about something that went wrong stays until someone closes it.
- **Releases**: in [releases.rs](crates/app/src/releases.rs), rows of 48 pixels, because progress needs a bar and a line of words. The name is the link to the page of the version. When it gets narrow, first the description leaves, then the start date, then the driver. Below 590 pixels the state goes below the name, and only when more than one state shows; "Create version" is a plus there. Dragging works as in the lists of the sidebar: the row stays at 40%, and a line of 2 pixels in `accent_text` says where it goes. It stands in its new place before Jira answers. After releasing and archiving, a message has "Undo". The bar has done in `done` and in progress in `in_progress`, on `todo` at 20%, and is never without its numbers in words.
- **Page of a version**: in [page.rs](crates/app/src/releases/page.rs). The name and its state, then dates and driver on one line, then work items, related work and approvers below each other. The buttons "All", "To do", "In progress" and "Done" carry the numbers, so there is no legend.
- **Calendar**: in [calendar.rs](crates/app/src/space/calendar.rs). A month of days that fill the window, and bars of 20 pixels. A work item is filled with the tint of its status, and is red with a clock when it is overdue. The triangle keeps its one meaning: this change needs someone. Sprints and versions only have an outline, so they read as the frame around the work. What doesn't fit in a week is behind "+3 more" on the last line of a day. Dragging moves a bar by whole days, its edges stretch it, and the days where it lands turn `selected`. Within 24 pixels of the left or right edge the month turns every 600 ms, and that edge turns `selected` too. At the top and bottom the weeks scroll. A drag that starts on an empty day makes a new work item over those days. Nothing here moves by itself, also not the month. "Unscheduled work" and "View settings" share one place at the right. When a day would get narrower than 64 pixels, that panel goes over the days. What someone types for a new work item stays when something else opens, and is there on the next day they choose.
- **Dashboards**: in [list.rs](crates/app/src/dashboards/list.rs), rows of 40 pixels under "Starred", "Yours" and "Shared with you". One search field looks in the name, the owner, and the spaces and groups that can see it. A click on a star leaves the row where it is until the list opens again. Below 640 pixels the viewers leave, and below 480 the owner. "Dashboards" in the sidebar opens the last one, and from a dashboard it opens the list.
- **Dashboard**: in [page.rs](crates/app/src/dashboards/page.rs), the columns that Jira has with 16 pixels between them, and one column in reading order below 900 pixels. Every gadget has its height before its content is there, so nothing moves. The first time that is what its kind usually needs. After that it is what the content needed the last time, between 96 and 480 pixels, and the rest scrolls inside, with a scrollbar that always shows. The wheel scrolls the gadget first and the dashboard after that. The keyboard brings what it goes to into view. Gadgets more than a screen away aren't drawn.
- **Gadget**: in [gadget.rs](crates/app/src/dashboards/gadget.rs), a card on `raised` with a title of 42 pixels, which has "Fold", the menu and a line of 2 pixels in the colour of the gadget. No text is on that colour. A gadget with a problem says in one sentence what is wrong and in a second one what to do, and has "Open in browser" when that helps. The other gadgets go on. A name opens what it names, and a number opens those work items in "All work". A day of the calendar has numbers for work items, and names from 860 pixels. Below 440 pixels a space has only the picture of its lead.
- **Line about a release**: above the board and its other screens, while a new version is on its way: "Releasing 2.1…". It is there and not in a message, because it can still need an answer after a restart.
- **Refused edit**: a message that says what didn't happen, with Jira's reason, "Open work item" and "Close". It stays until someone closes it.
- **Wrong**: `wrong()` for an input and `wrong_control()` for a list, date or person, with the reason below it and in the name for a screen reader.
- **Work item panel**: on the right, 400 pixels until someone drags its edge, on `raised`. It leaves the board at least 280 pixels. In a window below 900 pixels, when there is no room for both, and with "Full width" it takes the place of the board. From 760 pixels the details are a column of 320 on the right, so the text keeps a width that reads well. The key, "Back" and the tools stay at the top, and everything below scrolls as one. Parts are 24 pixels apart. Their heading is `text_sm`, semibold, with a count or a choice at its right end. Rows in it use `raised_hover`.
- **ItemTable**: child items and linked work items, in [table.rs](crates/app/src/table.rs). Rows of 32 pixels below a header of 28, without a line around it. It shows five rows and then "Show all 12". From 16 rows it scrolls itself, so its header stays in view. The column "Work" takes the room that the others leave. A priority or a person is only an icon until its column is wider than 72 pixels, which it is by itself in a table wider than 600, with the name in a tooltip, also of the column. The key and summary open the work item. Another cell that can be changed gets `hover` under the pointer, and its editor or menu opens over it, so no row moves. The whole table is one tab stop: the arrow keys go from cell to cell, and Enter does what a click does. That cell has an edge in `accent_text`, only while the keyboard is there. The button beside the heading has the columns and the order in a menu, for who doesn't use a mouse. The relation stays the first column of links.
- **ItemPicker**: a list to choose a work item from, in [item_picker.rs](crates/app/src/item_picker.rs), by key, words or a pasted link. It offers only what can be chosen. When it's for more than one, it stays open after a choice, and what was chosen is gone from it.
- **Link dialog**: 520 pixels, the relation first and the list below it. The list has a fixed height, so the buttons stay in place. Each choice links at once and is named below the list, so the button says "Done".
- **What can be added**: a row of small outline buttons below the status, "Child item", "Link" and "Web link". The menu for one opens below them.
- **Parents**: every level in front of the key, with a chevron between them. The small arrow after the nearest one changes it. Without a parent it says "Add parent".
- **Attachment**: a preview of 48 by 36, the name, and below it size and date. How opening or saving goes is said in that same small line, so nothing moves. "Try again" and "Show in folder" are to the right of it.
- **Comment**: the person, the time, and what is special about it: "Edited", "Internal note" or who can see it. A reply is 32 pixels to the right. Times are "3 days ago" for a week, then a date. A tooltip has the exact time.
- **Activity**: in [panel/activity.rs](crates/app/src/panel/activity.rs), the last part of the panel. It has the tabs "All", "Comments", "History" and "Work log", in the row that a board uses. Comments are first, and after that the tab someone used last. The order is at the right end of the heading, one for the comments and one for the other tabs. The first 20 lines show, with "Show older activity" below them. After a change of tab it stays at least as high as the panel, so the tabs stay under the pointer. "Asking Jira…" is below the list, so nothing moves when the answer comes. On "All", logging time is one line, and only "History" has the fields that changed with it.
- **A line in the activity**: a person, what they did and when, on one line if it fits: "Kim changed the status". What changed is below it, the old value first, in the form it has in the fields, with a lozenge for a status. A status that the site no longer has is plain text, because grey means "To do". A long text shows only what is around the change, with removed words crossed out on `danger_tint` and new ones on `success_tint`. When it is long, "Show all" opens it in place. A comment or entry that a link goes to lies on `selected`.
- **Replying**: "Reply" puts a mention in the field for a new comment. Lines below that field say who it is to, and that it will be a comment of its own, with "Reply in browser" beside it.
- **Logged time**: a bar with what is logged and what is left below it, and "Log time" beside it. The bar goes up to the estimate, or to all time together when that is more. More than the estimate with nothing left is said in `warning`. Without an estimate and time that is left there is no bar, because a full one looks finished. It moves at once. It is on top of the work log and in the dialog, where it moves along while someone types.
- **Log time**: in [log_time.rs](crates/app/src/edit/log_time.rs). A dialog, because it has four fields. "Time remaining" is worked out from "Time spent" until someone changes it. One hint is below the first two fields, and "Saves as 1h 30m" or what is wrong takes its place. Deleting an entry says whose it is and when it was, asks what happens to the time remaining, and says what each choice makes of it. For an entry that Jira doesn't have yet there is nothing to ask, so it only confirms. The number of the last choice has its own room, so the buttons stay where they are.
- **Writing a comment**: in [comment.rs](crates/app/src/edit/comment.rs), with the editor. "Add a comment…" is one line above the comments, in every order. It opens to three lines with the toolbar and "Save" when someone goes there, grows with its text up to half the window, and stays open until it is saved or left empty with Escape. Escape gives the keyboard back to the panel and keeps the text. "Cancel" throws it away, and asks first. The editor to change a comment takes the place of its text, and Escape asks first when something changed. "Edit" and "Delete" are small and muted below the comments you may change, without a hover, so the keyboard finds them too.
- **Description**: in [description.rs](crates/app/src/panel/description.rs), with the same editor. A click on the text opens it, and so do `E` and the pencil beside the heading. A click on a link, a picture or the box of a task does its own thing, and selecting text opens nothing. Escape and "Cancel" ask first when something changed. What someone didn't save stays, and "You have unsaved changes" is above the text with "Keep editing" and "Discard". Someone who may not change it any more gets "Copy text" instead of "Keep editing". When someone else changes the description in the meantime, a line with an amber triangle below the editor says so, so the text doesn't move while someone types. "Show theirs" puts their text there, with a line at its left.
- **Summary**: a click opens it in place as one box without a toolbar. The letters and everything below them stay where they are. Enter, Tab and a click elsewhere save, Escape doesn't. From 230 characters on, "232/255" is at the bottom right, in `danger` when it is too long.
- **The box of a task**: in the description and your own comments, a press ticks it at once. It is `line_input`, and `accent_text` when it is done. Where nobody can tick it, it is `text_muted` and doesn't react.
- **A comment that Jira doesn't have yet**: it is in its place in the list, with "Sending…" or "Waiting for a connection" next to the name, so nothing moves when it is done. When it is refused, the reason is there with "Try again", "Copy text" and "Discard", and not also at the top of the panel.
- **Large picture**: a dialog nearly as large as the window. The arrow keys go to the other pictures, and the buttons for that stay in the same place.
- **Filters**: in [filters.rs](crates/app/src/filters.rs). A page with a row of 40 pixels per filter. The arrow keys go through the rows, and Tab only through the star, name and "..." of one row. In a narrow window the columns leave one by one, and the name stays. The sidebar has the starred ones below "Filters". When one of those is open, only its row is chosen, and not "All work" too.
- **The open filter**: one line of 32 pixels above the search in "All work", with its star, name and "...". "Edited" comes with "Save", "Save as" and "Discard changes" in the same line, so nothing below it moves. A long name gives way to them. "Save" shows that it is busy, and a dialog opens only when Jira says something. When someone else changed the filter, what is on screen stays until you press "Show it".
- **Who can see and change it**: in [share.rs](crates/app/src/filters/share.rs), for everything that can be shared. A list with an icon per kind and "Add" below it. A sentence says who gets to see it, before anything is saved, also when Jira shares new things by itself. What Jirst can't change has a reason and "Change sharing in browser" in the place of "Add".
- **ColumnHeader**: name and count: "7", or "3 of 7" while a filter hides some. The limit only shows when it is broken, with an icon: "5, max 4". Not for other headings: use `section`.
- **A line about the board**: small muted text with an icon, below the columns. What differs from Jira gets `Info`, what is wrong gets `TriangleAlert` in `warning`. A tooltip explains, and a link button at the end solves it. Below, because lines come and go while you work, and a card must not move under the pointer.
- **Nothing to show**: a title that says what is going on, one sentence about what happens next, and a button only if it helps.
- **name**: a name on one line, with a tooltip when it may be cut off.
- **Lozenge**: a status. Not for labels or counts, because its colours mean "To do", "In progress" and "Done": use small muted text.
- **Fields in the panel**: in [panel/fields.rs](crates/app/src/panel/fields.rs). A value that can be changed reacts to the pointer over its whole row width and opens its `FieldEditor` in the same place, with the same height, so nothing around it moves. The pointer gives it `hover`, because `raised_hover` is hard to see. Only a long text grows: it goes below its name, over the whole width. What can't be changed is plain text and doesn't react. A long text, a link and the parent open with the pencil beside them, because a click on the value already does something else. What Jirst has no editor for has "Edit in browser". Empty fields are behind "Show 6 more fields", which opens in place and stays open for that work item. A field keeps its place when it is filled in or emptied.
- **Pinned fields**: on top of the details, also when they are empty. They have no heading, because a list of their own would push the rest down. The "..." at the right end of a row and Shift+F10 have "Pin", "Move up", "Move down", "Remove pin" and "Reset pinned fields". A pinned field has a handle in the margin of the panel. Both show under the pointer only and take no room. While dragging, the name is in the hand, the row stays at 40% and a line of 2 pixels in `accent_text` shows the place. Nothing else moves. Up to a row above and below the pinned fields still counts, and the panel scrolls near its top and bottom. After "Reset pinned fields" a message has "Undo".
- **Personal settings**: a dialog of 440 pixels with one group per place that keeps them: Jira, and Jirst on this computer. A change counts at once, so there is no "Save". What is special about a switch is said beside it: "Your site decides" or "Needs a connection". Until Jira answers there is a grey shape instead of the switch, because on and off would both be a guess, and after a failure "Try again" is beside it. Only a refused change adds a line below it, and the switch goes back.
- **Lock**: the button at the top of the panel that says who can see the work item. It is only there when the form of the work item has a security level or roles. Closed is `text`, open is `text_muted`, and its label says it in words. A security level says its name, and roles say who can see it. Its list floats over the fields.
- **Actions of a work item**: in [panel/menu.rs](crates/app/src/panel/menu.rs). The "..." of the panel, the menu of a card and the palette show the same list, in the same order: change, order, share, and the work item as a whole. What someone isn't allowed to do is left out, and a shortcut shows at the right. Add a new action there.
- **RichText**: a description, comment or field from Jira, in [rich_text.rs](crates/app/src/panel/rich_text.rs). The screen gives it the pictures and opens what is pressed. A picture keeps its room in every state, one without a size gets a tile of 160 by 120. Code and tables that are too wide scroll sideways by themselves, also with the arrow keys. Colours people chose in Jira go through `chosen_text` and `chosen_background`, which keep the hue and make them readable in both themes. The editor uses its functions for sizes and boxes, so nothing moves when you start to edit.
- **The editor**: in [editor.rs](crates/app/src/editor.rs), also called `RichText`. It is one box with a toolbar above the text, and the whole box gets the focus ring. What you can insert is behind `/`, `@` and `:` first. The "+" of the toolbar has only what no other button has. A date, status or link opens a small popup right under it. A cell of a table has one button, in the corner of the cell you are in, for its row and column. That button hides while you type. A block that Jirst can't edit, such as a picture or columns, looks as in RichText and is selected as one. What RichText can't draw either is `sunken` with the name of what it is. The list under `@` has the people Jirst knows first and those of Jira below them, so nothing moves under the pointer. An email address shows only when two people have the same name. A line below the list says when Jira can't be reached.
- **FieldEditor**: in [fields.rs](crates/app/src/fields.rs), one for every kind of field. In the panel it takes the place of the value and opens at once. What opens floats, and so does the sentence about what is wrong, so nothing around it moves. In a form the control stays, and that sentence is below it. While a list is open, the sentence is inside it. Enter, Tab and a click elsewhere save, Escape doesn't, and in a long text that changed it asks first. A list for one value opens at that value, and Tab takes the selected row. A list for several keeps what is chosen on top, and nothing is selected at first: Enter on a row turns it on or off, and Enter again is done. Tab can add the selected row, but never takes one away. For labels, Tab and a click elsewhere keep what was typed, unless someone went to another row and pressed Tab. Someone who typed "1,5h" sees "Saves as 1h 30m" first, and with "1.000" in a number "Saves as 1". A date can be typed, in the order of the system's language, and the down arrow goes to the calendar. "Create label" is below the labels Jirst knows and above those of Jira, so it doesn't move.
- **WorkType, Priority**: icons from Lucide, 2 pixel lines. Show the parent with its own work type, because a Sub-task has a Story above it. A work type we don't know gets a grey square, never a wrong icon.
- **person**: a round avatar with initials, and an empty person for nobody.
- **problem**: an error that belongs to no field. When one field is wrong, use the wrong state of that input, so people see where to fix it.

- **Charts**: in [charts.rs](crates/app/src/charts.rs), always on `raised`. `TimeChart` for lines, steps and areas over time, `BarChart` per sprint or week, `DotChart` for one dot per thing, `PieChart` for shares, at most eight. A line is 2 pixels, one that wasn't measured (a guideline, an average, today) is 1.5 and dashed. The legend is above the chart,
and one thing has none, because the title says what it is. The names of a pie are next to it, or below it in a narrow place. Pointing anywhere in a chart marks the nearest moment, with every number of it in a tooltip that stays inside. The arrow keys do the same, and Enter is a click. The `ChartState` says which point it is, so the table below marks the same row. Nothing grows or fades in.
Without numbers it says why, in the same room. Page Up and Page Down go a tenth further.
- **A report**: in [frame.rs](crates/app/src/reports/frame.rs), the same page for every report. From top to bottom: back to the list, the name with its choices and "...", notes about what is missing, the chart in one `raised` tile, and the table under it. Chart and table scroll together, and the head stays. A row goes where a click on its point in the chart goes, and pointing at the chart gives that row `selected`. The tooltip of a point also says what happened there, because its row can be off the screen. The note about history that is still coming is next to "Reports", so the chart doesn't move when it goes. Below 720 pixels a table leaves out its extra columns. A new report implements `ReportView` and adds nothing to this page.
- **The list of reports**: names with one sentence each, in groups, at most 640 pixels wide. What was opened last is on top of its group. A report that can't work on this board stays, disabled, and its sentence says what it needs.

## The icon

A J made of cards on a board. The light card is the one being moved. The source is [logo.svg](crates/app/assets/logo.svg). `logo.ico` is made from it, at 16 to 256 pixels. At 16 the cards are moved 2 units up and left, so their edges fall on whole pixels.

## Decided

- **Board, 2026-12-24**: three versions, compared on screenshots with the same made-up board.
  - Chosen: cards in troughs, with petrol as accent.
  - Rejected: no cards, only lines between work items, with rust as accent. It read as a list, nothing looked draggable, and rust next to red bugs and high priorities looked like an error.
  - Rejected: the key first, no parent, black as accent. It fits a third more on the screen, but Jira puts the summary first, and the open card was hard to find.
- **Collapsed column**: 104 pixels wide with its name on up to 4 lines. Jira turns the name on its side, which GPUI can't draw and which is hard to read.
- **Sideways scrollbars**: always visible. Nothing else says that there are more columns. The same for code and tables in rich text, and for the tabs of a board. Every other scrollbar only shows while scrolling.
- **Areas in a chart**: a light wash with an edge in the full colour, so the grid shows through. Filled areas were too loud next to each other, and thin ones disappeared.
- **Dates below a chart** are at the start of their day, week or month, because work happens after midnight.
- **Reports, 2026-12-25**: one column with the chart above its table. Jira hides the table behind a link or leaves it out. Here it is always in view, so anyone can check a number and see which work item is behind it. Jira's list of reports has small pictures of charts. Ours has a sentence instead, because those pictures look alike.
- **Petrol**: the only hue that stays away from all colours with a meaning: red, amber, green, blue and purple. It is also not Jira's blue.
- **Native title bar**: windows behave as people expect. The app starts below it.
