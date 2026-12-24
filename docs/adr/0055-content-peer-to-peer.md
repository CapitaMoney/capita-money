# ADR 0055 – Texts from device to device over the chat network

Status: built 2026-12-22 (task 2.65): the network part – hosts and devices give and copy content packages (`crates/capita-chat-net/src/content.rs`, `services/chat-mailbox`). The app asks peers since the chat is in it (`app/features/chat/texts.js`). Extends [ADR 0041](0041-content-packages.md) and [0039](0039-chat-network.md). Large files (music, video, books): [ADR 0130](0130-large-files.md).

## Context
- Rule 43 (owner O117, O119): texts load peer to peer, „truly independent from any centralism“; a web space is at most one more mirror.
- ADR 0041 made the place unimportant: a publisher's signature and a page's hash decide. What was missing is a way to get the bytes without a web server.
- Who reads help is often no member yet. The chat lets only members in (ADR 0039).

## Decision
1. **A protocol of its own on the same network** (`capita/content/1`): the texts are public, so nobody shows a Capita identity, and a reader's connection carries nothing of the chat. A device that gives no texts closes it at once.
2. **Three questions, one per stream:** which books, a book's package, a page by its hash. There is no question that writes. A name is a book and a language or it is nothing, so no question reaches another file.
3. **Both sides check.** Who gives sends only what holds (signature, hash, `content.blocked`, `content.page_bytes`); who takes checks the same again. The checks are those of `app/core/content.js`; a test reads the app's own signed books with them.
4. **Copying:** a shelf brings itself up to date from a peer – every book in a higher version, pages first, then the package, never back to a lower version. A host with an empty folder becomes a full mirror by itself.
5. **The mailbox host keeps texts** when its configuration has a `[content]` section: the same folder as every mirror (ADR 0041), so a web server can serve it at the same time; `copy_from` names hosts to copy from, every 6 hours. The relay stays a relay: it has no storage and no identity, and whoever runs one can run a mailbox beside it.
6. **The app asks last.** Web mirrors first; the hosts the chat knows (`[chat]` of the identity service) when none answers, a page when no mirror has it. Somebody with a copy to read does not wait. The chat module (a few MB) loads only then.
7. **Limits:** 64 readers at a time, 1 024 questions per connection, 20 seconds per question. They guard the chat on the same machine; nothing about them is a rule of the money.

## Limits
- A peer sees which key and address asks for which page. The network key is not the account, but the same device uses it for the chat. So the app reads with a key of its own, made for this and never kept, and leaves the network after a minute without a question. The internet address stays the same: a relay that carries both, or a host of the same operator, can still guess that they belong together.
- Somebody can take all 64 places and keep others from reading there; the chat goes on, and readers ask another mirror. Counting per address comes when it is needed.
- The publisher's key stays the one point that decides (ADR 0041, „Later“: the newest package named on the chain).

## Alternatives
- *iroh-blobs:* made for large files, BLAKE3 instead of our SHA-256; a second name for each page and one more dependency for a few kilobytes of text.
- *Over the chat's own streams, after the hello:* only members could read, and a reader would show who they are.
- *Gossip of new versions:* faster, but texts change rarely; copying every few hours is enough.
