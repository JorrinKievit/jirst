# Tabs in the window

Someone has a board and a few work items open and goes through them. In a browser that is Ctrl+click three times and then one tab after the other. Jirst had one screen and one panel, so each step lost the last one. Tabs make this as quick as in a browser, for Jira and Confluence.

Goals: switch within 50 ms, with the scroll position, selection, filters, panel and keyboard as they were. A tab in the background costs nothing. No draft is ever lost.

Not in this design: windows next to each other, two tabs side by side, groups of tabs and selecting several tabs.

## What it does

- Ctrl+click (Cmd on a Mac), Ctrl+Enter or a middle click opens something in a tab behind the current one, after the others that came from there. With Shift it comes in front. A plain click does what it did.
- What is open already isn't opened twice. Its tab lights up, or comes in front with Shift.
- A work item in a tab has the whole width.
- Closing a tab goes to the one after it, or the one before it at the end. The last tab stays. Ctrl+Shift+T brings back the last 20.
- Ctrl+T opens the palette, and what someone chooses there gets a tab. An empty tab would be one more thing to close.
- Tabs come back after a restart, without the panels that were open in them.
- Pinned tabs stay at the start, without a cross. Closing others, those before or after, or all leaves them. Ctrl+W and a middle click still close one.
- A right click on a tab has what a browser has there: duplicate, pin, copy the link, open in the browser, close this one, the others, those before it, those after it or all, and open the last closed one again. A link is only there for what the site has at an address of its own.
- "Close all tabs" with nothing pinned leaves one tab with "For you", because the window has to show something. Ctrl+Shift+T brings the others back one by one.
- Ctrl+Shift+A finds an open or a closed tab. The one that was in front before comes first, so Ctrl+Shift+A and Enter goes back and forth.
- Ctrl+Shift+Page Up and Page Down move the tab in front. The palette has "Duplicate tab", "Pin tab", "Close other tabs" and "Close all tabs".

## Approaches

**Where the tabs are.** Four places were tried in a mockup, and all four are a personal setting.

| Place | Good | Bad |
|---|---|---|
| Title bar (default) | Nothing moves when the first tab opens, and it takes no room from the board | Jirst has to draw the bar on each system |
| Next to "Search" | No extra row, also without a title bar | The least room for tabs |
| Own row | Room for many | The board moves 37 pixels when the second tab opens |
| Sidebar | Long names fit, and the list can be long | Far from the pointer, and gone with the sidebar |

**What a tab is.** The other way was a `Shell` per tab. Everything in it would stay alive by itself, but 20 tabs would hold 20 panels and boards that all listen to sync, and two editors could write one draft. So there is one `Shell`, and a tab in the background is only a description of where someone was. Switching puts away what is on the screen and brings back the other. A work item in a tab is a `Spot` with an `item`, drawn by the panel that was there already.

## Consequences

- Two tabs with the same board share its filters and scroll position, because a board keeps those once.
- "All work" runs its search again when another tab searched for something else in between.
- Ctrl+click added a card to the selection. That is Alt+click now.
- In Confluence, Ctrl+click opened behind the side panel. That is only in menus now.
