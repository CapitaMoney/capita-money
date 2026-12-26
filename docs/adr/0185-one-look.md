# ADR 0185 – One look over all screens

Status: built 2026-12-26 (task 2.21). Nothing is switched on by it.

## What was

The app has worn the design of the websites ("Kontor") since task 2.37: the colours, the background and the fonts come from `app/design/css/tokens.css`, a copy that is never edited here. Everything else each feature had written for itself, one after the other: about twenty sizes of letters, as many spaces, four corners, three ways to draw a line one can tick. Names of fields stood in capitals. Buttons were stamped into the page like the fields. Remarks stood in the middle of screens whose words begin at the side. An empty list showed an arrow that led nowhere.

## Decision

1. **One file of measures**, `app/design/css/measures.css`: six sizes for reading and two for amounts, five spaces (4, 8, 12, 16, 24 pixels), two corners, two heights for what a finger hits (44 and 54), the widths, the pictures, and the few colours the websites do not need (good, warning, the page of a book, always light, always dark), light and dark. The colours the app shares with the websites stay in `tokens.css`; a second copy of them would drift.
2. **No other style says a colour or a size.** `app/tests/looks.test.mjs` finds strays in the styles, in the pages and in the scripts, tokens that do not exist and measures nobody uses. Allowed are lines up to 3 pixels, shares of the window or of the box, and `em` where something goes with its letters. The width at which a layout changes stands in the style, because CSS takes no variable there; 900 is held to `rules/app.toml` by `rooms.test.mjs`.
3. **The grammar:** what one writes into is stamped into the page; what one presses lies flat on it, as on given.money; what is chosen has a thick edge in the accent colour; what is not open yet is grey with a dashed edge. A remark stands as its screen does. Names of fields are small and bold, not in capitals: capitals are slower to read, and German loses its ß. One way to tick (`.choice`), whose box is as large as the letters and in the colour of the app. Only what leads somewhere has an arrow, and it points the other way in languages from right to left.
4. **Only the calm themes.** The app offers light and dark of the calm design and nothing else. The rivets, the seams and the colours for paper, leather and steel in `app.css` were never seen; they are gone.
5. **Spaces do not grow with the letters.** With large letters on a small phone the words get the room.
6. **The frame of a book** takes no style from the app (ADR 0188). It gets the three colours it needs as values from the same tokens each time it is opened and each time the look changes; none is written in `reader.js`. They are our own colours, never a stranger's; the frame's policy is unchanged.

## Not in it

Humour and drawings (2.22, 2.23) stay with the owner. The textures of the other themes still ship, because `tokens.css` names them and the copy stays whole.
