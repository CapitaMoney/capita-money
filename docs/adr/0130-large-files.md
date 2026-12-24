# ADR 0130 – Large files: checked pieces from hosts, later from device to device

Status: built 2026-12-24 (task 2.81), test data only; nothing is deployed, the market stays closed (`market.open = false`), no screens yet (tasks 2.78, 2.82). Extends [ADR 0039](0039-chat-network.md) (the network), [ADR 0055](0055-content-peer-to-peer.md) (small texts) and [ADR 0090](0090-market-offers.md) (offers name files now: version 2 of the offer). Source: owner's decision of 2026-12-24 for a shop for digital goods; the design is Claude's. Streaming tickets (2.76) and downloads build on it.

## Decision
1. **A file is named by its content.** It is cut into pieces of 256 KiB. The *piece list* says how large the file is and what the SHA-256 of each piece is; the SHA-256 of the list is the file's name. Whoever knows the name can check the list, and with the list every single piece, before using it. So it does not matter who hands a file on: a changed piece is thrown away and asked of somebody else. At most 16 384 pieces (4 GiB).
2. **A transfer goes on where it stopped.** Pieces are stored one by one, with a note which of them are there. After a break, a restart or a change of host only the missing ones are asked for. A piece that spoils on the disk is noticed when it is read, counts as missing and is fetched again. A player asks for just the pieces it needs next.
3. **Hosts** (`services/chat-mailbox`, section `[files]`) keep the files the market's offers name, and files of their owner (`capita-chat-mailbox <config> keep <file>`, `drop <name>`). They give them to everybody, without asking who it is. The owner sets the space, the speed for all readers together, and how many read at once; one device key has at most 4 connections. Each connection gets one piece at a time in turn, so a fast reader does not push out a slow one. Hosts copy files from each other. A file no offer names any more is kept 30 days, then deleted; what the team took down, or the host's blocklist names, goes at once.
4. **Paid works lie on hosts locked.** The seller's phone locks the work with a random key made for this file (ChaCha20-Poly1305, each piece by itself, so that a player can open any piece alone). Anybody may load the locked file; without the key it is noise. The seller sends the key inside the sealed answer to a paid order (ADR 0090). So **no host has to ask for a proof of purchase, and none learns who bought what.** The buyer's phone sees at the first piece whether the key is right, and at the end whether the work is the one the registry of works names (its SHA-256 is the offer's subject).
5. **Free samples lie open**: one file per offer, anybody can listen or look.
6. **Devices pass files on** if their owner switched it on, and only on Wi-Fi and on power (`share::Switch`); it is off until there is a screen for it. A device tells the hosts it loads from which files it has; hosts name up to 8 such devices to the next reader for 10 minutes. The reader asks them first and the host for what is missing. Only direct ways count: through a relay a device would save nobody anything, so both sides refuse it.
7. **What may be put there**, as rule values:

| value | start | status |
|---|---|---|
| `market.offers.file_bytes` (largest work) | 105 000 000 | default |
| `market.offers.sample_bytes` (largest free sample) | 5 000 000 | default |
| `market.offers.seller_file_bytes` (all files of a seller) | 2 000 000 000 | default |

## Why own pieces and not `iroh-blobs`
ADR 0055 put `iroh-blobs` aside for small texts; for large files the question was open again. It does nearly the same (0.105, November 2026), checks in steps of 16 KiB instead of 256, and is well tested. Against it:
- It speaks only iroh. Our files go through the one swappable interface of ADR 0039: the same code runs over iroh, over a fallback, and in tests over a network in memory.
- It names files by BLAKE3. Works, texts and offers are named by SHA-256 here; every file would have two names, and somebody has to vouch that they belong together.
- It brings a database and about 30 more dependencies; in a browser it can keep files in memory only.
- Space, speed, turns and who may have what would still be ours to write, inside its hooks.
- Our folder is plain: the file, and beside it its list. A web server can give out the same folder to thousands (see below).

What we pay: a piece has to arrive whole before it is checked (256 KiB are 16 seconds of music at 128 kbit/s; at 1 Mbit/s it takes 2 seconds). If `iroh-blobs` becomes 1.0 and the relays of iroh change, the choice can be made again: file names and offers would need a new version, nothing else.

## Measured
@@MEASURED@@

## What 1 000 listeners mean
Music at 128 kbit/s is 58 MB an hour.

| | traffic | needs |
|---|---|---|
| one listener, one hour a day, for a month | 1.7 GB | |
| 1 000 listeners, one hour a day, for a month | 1.7 TB | 5 Mbit/s on average, about 20 in the evening |
| 1 000 listeners at the same moment | 128 Mbit/s | a line of 200 Mbit/s |
| 1 000 people load an album of 100 MB once | 100 GB | |
| `max_mbit = 100`, busy day and night | 32 TB a month | the most a host can be made to pay for |

The computer is not the limit, the line is.

## Limits
- **Phones come through relays today.** The app's network runs inside a web view, which cannot open direct connections (ADR 0039: native plugin not built). So whatever a phone loads passes a relay as well as the host, and a relay limits each client: with the example's 2 MiB/s a host behind a foreign relay serves about 130 listeners. Whoever keeps files should run the relay on the same machine and raise its limit. For the same reason passing on works between computers, but not between phones yet: it needs the native network part first.
- **More than one line can carry:** the folder can be given out by any web server (HTTPS, ranges), and a reader checks the pieces the same way. Not built.
- **The key comes when the seller's phone is on.** Until then the buyer waits, as with every order. A *key keeper* could answer at once: the buyer signs with the key of this one purchase, whose hash is the order's number on the ledger; the keeper looks the payment up on the ledger and seals the work's key to the buyer. It would learn no more than the ledger shows, but the seller has to trust it with the key. Designed, not built: owner's decision (P04 `2do.md`).
- **Who has the key can pass it on,** as they can pass on the opened work. No lock prevents that. Everybody gets the same locked file, so there is no personal mark in it; the marked copies of `capita-marks` need a file for each buyer or a later version of the format with some pieces in two variants.
- **A host cannot look into a locked work.** A seller could lock something else than what the registry checked. The buyer's phone notices by the hash and the buyer can complain; a report takes the offer down and the file goes with it. Later the works service, which sees the work anyway, could lock it itself.
- A host sees the address and which file somebody loads, under a throwaway network key, not a person. Whoever minds uses a relay.
- Somebody with many keys and lines can take all places of a host, as with ADR 0055; there are other hosts, and the space, speed and memory of the owner stay within the limits set.
- A device that passes files on shows its network address and the files it has to those who load them. That is said where it is switched on.

## Attack tests
`capita-chat-net/tests/files.rs`, `capita-market/tests/files.rs`, `services/chat-mailbox/tests/files.rs`: givers that send wrong pieces, wrong lists, a list of another size, too much, too little, nothing; names that do not fit; bytes from `tools/hostile` into every new reader, for questions, answers, lists, notes of held pieces, keys and offers; a spoilt piece on the disk; a break in the middle, a restart; too many readers; a reader that leaves while it waits; pieces of a locked file swapped, shortened, opened with another key; a file larger than its offer says; a blocked and a taken down file; a seller above the limit; a device reached only through a relay.

## Alternatives
- *Hosts ask for a proof of purchase:* every host would learn who loads what, and one careless host gives the work to all. A lock needs no honest host.
- *BitTorrent:* works in no browser without extra servers, shows everybody's address to everybody, and has no limits per host.
- *A paid storage service:* cheapest to start, but one company decides what lies there (rule 43).
- *Smaller pieces:* 64 KiB would start four times faster on slow lines but make lists four times longer; a player starts with two pieces either way.
