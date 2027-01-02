# Usable for everybody

`npm run access` (from `app/`, with Chrome or Chromium on the computer) builds `www/` and opens every screen of the app and looks at it as people do who read with a screen reader, use only the keyboard, need large letters or strong contrast, read from right to left, have a long name, or sit at a tablet, a computer or a slow phone. It ends with 1 if anything is in the way and says where. `npm run access -- shots` also keeps pictures in `shots/`; `only=home,send` looks at a few screens.

It walks as four people: the demo in English, on the play network (`tests/play-network.mjs`) in English and in German, each with a name of 40 letters without a break, and somebody who only looks around, without an account and all in grey. Beside them `rooms.mjs` clicks through the shell, `joining.mjs` from looking around to an account, with an e-mail code and years that arrive, and `market.mjs` through the market: closed as it is delivered, then on a page of its own whose demo lets people buy and sell; `quick.mjs` sells with a photo and a barcode, in a browser of its own with a film as the camera, and counts taps and seconds; `cases.mjs` lets others decide a quarrel: helping to decide, saying the own side, and a complaint that becomes a case; `library.mjs` opens the made-up works of the library: a sound that plays and goes on where one stopped, a drawing, a text, a film with subtitles, a listening ticket.

| looks at | how |
|---|---|
| screen reader | Chrome's own accessibility tree: every button, link, field and picture has a name; every screen has a heading; what can be clicked is a button |
| keyboard | Tab from the top to the end reaches everything, shows where it is, and nothing covers it |
| contrast | the letters against the picture behind them, light and dark: 4.5, large letters 3 (WCAG AA) |
| layout | nothing sticks out, is cut off, lies on something else or is smaller than 24 pixels: small phone, smallest phone with the largest letters, on its side, tablet, computer (the list beside the open item), right to left, words a third longer |
| slow phone, slow network | 400 ms for every answer, four times slower: when there is something to read and when the first screen is there; a part that never arrives; the network goes away while the app is open |

Screens that lead elsewhere without what they need (paying without a person to pay) are looked at as they stand in the page, without their content.

What it cannot say: whether the words are easy to understand, how a real screen reader sounds, whether real people find their way. That needs people (task 2.20, field checks). The scan screen needs a camera.
