# GPUI and gpui-kit against expectation

From gpui-kit 1.1.0 and gpui 0.3.0. "(read)" was seen in the source, not tried.

## Keys and focus

- **The shell's shortcuts win from `on_key_down`:** arrows, Enter, Home and End go to the board behind. A new list, chart, line or tab strip needs `key_context(shortcuts::LIST)`, `CHART`, `LINE` or `TABS`. Letters typed in a popup without a context become shortcuts.
- A key bound in a surrounding context runs before the focused button in it.
- Kit buttons don't take the focus on a mouse press, and an open input keeps it, so it gets no `Blur`. A disabled button keeps the focus it has.
- `track_focus` on a container takes the focus on every click in it.
- A menu can give the focus back after its action ran, and then a dialog opened from it loses the keyboard. Try it with a key: if so, hand back first, then act.
- Nothing scrolls to what gets the focus in a plain `div`: `window.request_autoscroll(bounds)`, as in `board/card.rs`. The kit does it for its own controls, and only after a key.
- `invisible` things are skipped by Tab. For buttons that show on hover, use opacity.
- The kit's `Link` has no Tab stop: use `web_link`.
- `on_focus` also runs when the window becomes active again.
- Clearing your own drag state on Escape doesn't stop GPUI's drag: the next move starts it again.
- `InputState::set_value` sends no `Change`, so errors that depend on it stay.

## Popups

- In a dialog a popup needs `.with_priority(layer_priority(POPUP_PRIORITY) + 1)`. Otherwise it is drawn behind the dialog, unseen.
- A popup inside a popover closes the outer one on a click, unless it holds `GlobalState::register_deferred_popover`.
- `PopupMenu` closes on every click. For several choices use the searchable list or a popover.
- Two popovers with the same id in one parent share their state.
- A `Popover` opens down and is not flipped: near the bottom, set the anchor.
- The click that closes a popup also acts on what is below it.
- A dialog opened with a key: `.entrance(DialogEntrance::None)`.
- Error messages hide after 5 seconds: `.autohide(false)`. `Notification::action()` turns hiding off.

## Lists and layout

- A list doesn't know the height of rows it never drew. Jumping there lands wrong: go to the row, let it draw, correct in the next frames.
- `splice` only the rows that changed. A row that shrank leaves a blank view, because the offset isn't corrected.
- `scroll_to_item` works only when the list draws. `ListState` chooses the first row after every search.
- Scroll offsets are rounded: allow half a pixel when you compare at the end.
- `row_span` wipes `row_start`, and `col_span` wipes `col_start`: set the start last.
- Relative padding goes by the width, also vertically.
- A `Button` has line height 1.25, so `truncate` cuts the tails of 12 px text: set the line height.
- An image is stretched: set `aspect_ratio`. Rounded corners of a parent don't clip its children.
- The focus ring is a shadow. On something without a background it fills the whole shape: draw a border instead.
- `occlude()` on a sticky header swallows a drag that passes below it. `on_drop` fires only in the element's own area.

## Panics and hangs

- `cannot read X while it is already being updated`: a view reads or changes something inside its own update or while drawing. Use `cx.defer_in`.
- `.hover()` twice on one element. A shared helper usually sets it already.
- Two texts with the same id never stop drawing: full processor, no error.
- Two nodes with the same accessibility id panic in debug.
- Painting one line of text with a line break in it stops the app.
- `window.refresh()` does nothing while drawing: `window.on_next_frame(|w, _| w.refresh())`.

## Looks and sound

- An icon that isn't in `assets.rs` draws nothing, without an error. A colour name with a typo gives the kit's default.
- `Role::Alert` and the kit's `Notification` are silent for a screen reader: use `message.rs`. `Button::selected` isn't announced, `.toggled` is.
- Row numbers for Windows: `aria_position_in_set` from 0 on the row, and the size on the container.
- Decoded pictures stay in memory until `remove_asset`. A path with thousands of corners takes 30 ms: draw rectangles.

## Tests

- Tests only see elements with `.test_support()`, after `.id` and before `.track_focus`. Otherwise: `missing ElementId` or `focus binding was not observed`.
- `app.window` draws a frame, so it hides a missing `notify`. `app.peek` doesn't.
- A test window starts inactive: no `on_focus` and no hover until you activate it.
- `run_until_parked` doesn't move the clock: `app.wait(..)` for anything with a delay.
- Text has no real width in tests. Clicking the middle of a row can hit a button in it.
- A new shortcut also goes in the test that lists them, a new icon in the list of `assets.rs`.
- Linux doesn't show what differs on Windows: open files, keyboard layouts, the small stack.
