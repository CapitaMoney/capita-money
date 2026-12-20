# Texts the app shows from content packages (ADR 0041)

`<book>/<lang>/NN-<page>.md`: one Markdown file per page, `NN` gives the order, `<page>` is the page's name
(lower case, digits, `-`). The first heading is the page's title (the screen shows it above the page). Write {app}, {unit} and {units} for the names
(`core/words.js`); never HTML – the app shows `<b>` as the letters `<b>`. Links: `https://…` or `#<page>` for
another page of the same book.

After a change: `npm run content` (in `app/`) packs and signs every changed book with the publisher key
(`content.publishers` in `rules/alpha.toml`; the secret stays with the publisher, default
`~/.config/capita/content-publisher.pem`, or `CAPITA_CONTENT_KEY=<file>`). It writes `app/content/`:
`<book>.<lang>.json` (the signed package) and each page under its SHA-256. Commit both. `npm test` fails while a
text and its package differ. Any web space, node or laptop serving `app/content/` (or `www/content/`) as it is
is one more mirror.
