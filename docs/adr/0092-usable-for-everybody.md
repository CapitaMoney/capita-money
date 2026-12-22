# ADR 0092 – Usable for everybody, checked on every change

Status: built 2026-12-23 (task 2.20, the part without people). The look stays; new screens of the interface concept (task 2.1) are checked by themselves.

## Decision
1. **A check looks at every screen in Chrome** (`app/tests/access/`, `npm run access`, part of the required check `app`): screen reader, keyboard, contrast, large letters, right to left, long names, tablet, computer, slow network. No new package: Node talks to Chrome directly.
2. **What was in the way, solved once for all screens:**
   - Opening a screen puts the focus on its heading and names the browser tab after it. Before, a screen reader read every word of the new screen, and the keyboard started from a button that was gone.
   - Rows of lists that can be pressed are real buttons (`core/ui.js` `row`, service `ui.row`), the whole row as before.
   - Styles say start and end instead of left and right; `core/lang.js` sets the direction of the language.
   - Features load side by side, not one after the other.
   - `opening.js` shows words when the app takes longer than a second, and a button when a part did not arrive. Before: an empty sheet.
3. **The look changed only where letters were too weak**: hints in empty fields and the greyed card are a little stronger; on phones narrower than 340 pixels the buttons in the bar move closer, so that the app's name no longer lies under them.

## Limits
Nobody has used it with a real screen reader yet, and no right-to-left language is translated. Both need people.
