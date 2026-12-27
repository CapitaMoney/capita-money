# ADR 0041 – Texts as signed Markdown packages, fetched from any mirror

Status: accepted (2026-12-20). Built: `app/core/content.js`, `app/core/md.js`, `app/scripts/content-pack.mjs`, the `help` feature, the first book `app/texts/help/en/`; rule values `content.*` in `rules/alpha.toml`.

## Context
- The owner, 2026-12-08 (rules diary 43, O117): content only as `.md` files, loaded peer to peer, „truly independent from any centralism“; a web space at most one more mirror. Claude's reading (C118, no objection): signed, versioned `.md` packages, rendered without HTML or scripts; addressed by hash; only public content, never personal data; nodes drop hashes flagged by law or bans (diary 27/28). Owner O119: content loads on demand and peer to peer from the start; code stays one app (ADR 0034, App size).
- Master rule p2p (2026-12-17): fewest servers, best none. Rule 43: the community does the work, the project survives its founder.
- The app has no HTML from outside today; every text sits in a feature's screens. Help, rule explanations and translations will grow faster than code and should change without a new release.

## Options
- **Texts in the code (as now).** Every change is a release; translations multiply the shell.
- **A content server with an API.** One more server, the opposite of rule 43.
- **IPFS.** Content addressing as wanted, but a large node or a gateway (a server again) for a browser app; its hash format (CID) for a few kilobytes of text.
- **Hash-named files on any static place, a signed manifest per book.** Any web space, chain node or laptop serving one folder is a mirror; the device checks every byte itself.

Naive second opinions (Haiku, Sonnet; root `CLAUDE.md` Work 9) both proposed the last one: a signed JSON manifest with a rising version and the SHA-256 of each file, files stored by hash, the highest version kept, an own small Markdown subset built with `textContent`. It is what was built. Sonnet also proposed a `valid-until` date against a mirror that freezes an old version; not taken: content that expires dies with its publisher (rule 43), and a device that once saw a version never goes below it (below).

## Decision
1. **A book in one language is a package.** `<book>.<lang>.json` holds `{ manifest, key, sig }`: `manifest` is the JSON text `{ v: 1, book, lang, version, pages: [{ id, title, sha256, bytes }] }`, `key` an Ed25519 key, `sig` its signature over `"capita/content/v1\n"` followed by the manifest's bytes as sent (no re-encoding, so nothing to canonicalise). A page is its Markdown bytes, served under its SHA-256 (lower-case hex, no extension). The package's own id is the SHA-256 of its manifest. Web views older than Chrome 137 do not know Ed25519: `app/chain/ed25519.js` reckons the check out there (the front desk of ADR 0056 uses it too; it signs only with the one-time secret of reserved kudos, ADR 0048).
2. **Who may publish:** keys in `content.publishers` (rule file, ADR 0034 point 1). Alpha: one key, held by the owner (`~/.config/capita/content-publisher.pem`, outside the repository; `npm run content` signs with it). Replacing or adding a key is a rule change; spreading publisher keys belongs to task 2.33 (roles beyond the founder).
3. **Where from:** `content.mirrors`, asked in order: `content/` (the app's own origin: what the app ships, so the first start needs no network) and `https://capitamoney.github.io/capita-money/content/` (GitHub Pages, renewed after every merge; `systr.app` was the second mirror until that address became a website, 2026-12-22). For a book the app asks all mirrors at once and keeps the highest version with a valid signature; for a page it takes the first mirror whose bytes have the hash. A device never goes back to a lower version than it keeps (`core.content.<book>.<lang>`), so a stale or hostile mirror can only withhold, never fake or roll back. Pages are kept by hash in the browser's cache `capita-content` (the offline shell keeps it across releases); they never go stale.
4. **Only text.** `core/md.js` knows headings, paragraphs, lists, quotes, code, strong, emphasis and links, builds a tree and puts it on the screen with `createElement` and `textContent` only. HTML in a page stays letters. Links go to `https://` addresses (new tab, `noopener`) or to another page of the same book (`#<page>`); anything else keeps its words and loses the link. No images yet (a picture would be one more format to check).
5. **Only public content; flagged content dropped.** `content.blocked` lists hashes of pages or packages that no mirror of ours serves and the app never shows (law, bans by rules 27/28). Personal data never goes into a package: packages are for texts anyone may read.
6. **Size:** `content.page_bytes` (64 KiB): a mirror's bigger answer is dropped. Help pages are a few hundred bytes.
7. **Writing:** `app/texts/<book>/<lang>/NN-<page>.md`; the first heading is the title; `{app}`, `{unit}`, `{units}` for the names (`core/words.js`). `npm run content` packs every book, raises the version of a changed one and signs it; unchanged books keep their signature. `npm test` fails while a text and its package differ, while a shipped page has another hash, or while a text writes a name instead of its placeholder.
8. **The core serves it** (`content.book`, `content.page`, `content.render`): texts are the core's (ADR 0034 point 5); any feature may show a book. The first is `help` (a Help screen, from Settings and from the welcome screen, also before an account).

## Peer to peer: what is built, what comes next
- **Built:** the format makes every place equal. A node operator or a member serves the folder `content/` (from `www/content/` or the repository) with any web server and is a mirror; the device trusts none of them. The web space is one mirror among others, as the owner asked.
- **Built (task 2.65, [ADR 0055](0055-content-peer-to-peer.md)):** hosts and devices give packages and pages over the chat network (iroh, ADR 0039), the same check decides. The app itself asks peers once the chat runs in it (task 2.12). Listing further mirrors in `content.mirrors` needs no code.
- **Later:** the newest package per book named on the chain (a hash per book, set by vote), so that the publisher key matters less; rule explanations as their own book; translations as more `<lang>` folders.

## Consequences
- Texts change without a release: edit, `npm run content`, commit, deploy (or any mirror copies the folder). Old devices fetch the new version when Help opens.
- The shell grows by two small modules (about 14 KB before compression); books do not count, they load when opened.
- Each book costs one small request per mirror when Help opens; nothing polls (battery).
- **A mirror that does not answer holds nobody up** (2026-12-27, found by the walk on the simulated iPhone: Help stood on „Loading …“ until the web answered, with the app's own copy at hand). With a copy to read, two seconds; with none, fifteen (`PATIENCE` in `app/core/content.js`). What comes later is kept for the next look.
- A lost publisher key: new key in the rule file, books signed again; devices keep what they have until a new app reads the new rule. A stolen key: remove it from the rule file; its packages stop counting at the next app release (and with the chain-held hash, at once).
