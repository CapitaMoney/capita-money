# ADR 0130 – Large files: checked pieces from hosts, later from device to device

Status: built 2026-12-24 (task 2.81), test data only; nothing is deployed, the market stays closed (`market.open = false`), no screens yet (tasks 2.78, 2.82). Extends [ADR 0039](0039-chat-network.md) (the network), [ADR 0055](0055-content-peer-to-peer.md) (small texts) and [ADR 0090](0090-market-offers.md) (offers name files now: version 2 of the offer). Source: owner's decision of 2026-12-24 for a shop for digital goods; the design is Claude's. Streaming tickets (2.76) and downloads build on it. Phones have the direct ways that passing on needs since [ADR 0150](0150-phone-network.md) (switched off by default).

## Decision
1. **A file is named by its content.** It is cut into pieces of 256 KiB. The *piece list* says how large the file is and what the SHA-256 of each piece is; the SHA-256 of the list is the file's name. Whoever knows the name can check the list, and with the list every single piece, before using it. So it does not matter who hands a file on: a changed piece is thrown away and asked of somebody else. At most 16 384 pieces (4 GiB).
2. **A transfer goes on where it stopped.** Pieces are stored one by one, with a note which of them are there. After a break, a restart or a change of host only the missing ones are asked for. A piece that spoils on the disk is noticed when it is read, counts as missing and is fetched again, if the host copies from others or somebody brings it (a file of the operator's own is mended by `keep`). A player asks for just the pieces it needs next. A reader begins with one host; the next one comes in when the first breaks off or brings less than 2 Mbit/s, so a slow or hostile host stops nobody. (On a line that is slow itself this happens ever more seldom, and nothing is asked twice before 20 seconds, 5 at the end of a file.)
3. **Hosts** (`services/chat-mailbox`, section `[files]`) keep the files the market's offers name, and files of their owner (`capita-chat-mailbox <config> keep <file>`, `drop <name>`). They give them to everybody, without asking who it is. The owner sets the space, the speed for all readers together, and how many read at once; one device key has at most 4 connections. Each connection gets one piece at a time in turn, so a fast reader does not push out a slow one; with a small speed fewer readers get a place, so that nobody waits longer than 30 seconds for a piece. Hosts copy files from each other.
   What the host notes beside each file – which offers ever named it – decides how long it stays: 30 days after the last offer ended (an expired list counts as standing for 30 days more), because buyers may still want to fetch it. Files of ended offers count as their seller's: when a seller brings new ones and `seller_file_bytes` is full, the oldest of these go first. A file that was never whole and got no piece for a day goes, too. What the team takes down is given to nobody from that moment and deleted within a minute, also if the offer ended before; and the same seller does not bring it back with another offer, because the note stays. Another seller whose offer with the same file stands keeps it on the host. The blocklist (`content.blocked`) is read when the host starts.
4. **Paid works lie on hosts locked.** The seller's phone locks the work with a random key made for this file (ChaCha20-Poly1305, each piece by itself, so that a player can open any piece alone). Anybody may load the locked file; without the key it is noise. The seller sends the key inside the sealed answer to a paid order (ADR 0090). So **no host has to ask for a proof of purchase**, and giving out files tells it no more about buyers than the ledger shows everybody anyway (who paid whom for which work, ADR 0057). The buyer's phone checks that the key belongs to the file of the offer it paid for, sees at the first piece whether it opens, and at the end whether the work is the one the registry names (`WorkKey::open`: its SHA-256 is the offer's subject).
5. **Free samples lie open**: one file per offer, anybody can listen or look.
6. **Devices pass files on** if their owner switched it on, and only on Wi-Fi and on power (`share::Switch`); it is off; since [ADR 0188](0188-books-and-another-phone.md) there is a screen that explains it, with the switch locked. A device tells the hosts it loads from which files it has; hosts name up to 8 such devices to the next reader for 10 minutes. A reader tries them only over relays it or its hosts use anyway, never at an address somebody named. The reader begins with both; once the devices bring 4 Mbit/s together, it leaves the host alone and comes back to it when they slow down or go. Switched off, the device tells the hosts, and gives nothing from that moment. Only direct ways count: through a relay a device would save nobody anything, so both sides refuse it.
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
On this project's laptop (Intel i7-1260P, 16 threads, other work running beside), host and readers as two programs on one machine over real iroh connections (`cargo run --release -p capita-chat-net --example files_load`):

| | |
|---|---|
| hashing alone, one core | 1 070 MB/s |
| one reader, 200 MB | 105 MB/s (0.8 Gbit/s) |
| 10 readers at once | 595 MB/s together |
| 50 readers at once, 10 GB | 718 MB/s together (5.7 Gbit/s); host at most 173 MB of memory |
| 1 000 listeners at the same moment, 128 kbit/s each, a minute | all served, the slowest piece after 0.4 s; host 55 MB of memory, two thirds of one core |

These figures leave out the internet, relays and disks slower than this one. They show that program and processor carry far more than a home line.

## What 1 000 listeners mean
Music at 128 kbit/s is 58 MB an hour.

| | traffic | needs |
|---|---|---|
| one listener, one hour a day, for a month | 1.7 GB | |
| 1 000 listeners, one hour a day, for a month | 1.7 TB | 5 Mbit/s on average, about 20 in the evening |
| 1 000 listeners at the same moment | 128 Mbit/s | a line of 200 Mbit/s, `max_mbit = 200`, `max_readers = 1000` |
| 1 000 people load an album of 100 MB once | 100 GB | |
| `max_mbit = 100`, busy day and night | 32 TB a month | the most readers can take; what the host copies from others comes on top |

The computer is not the limit, the line and the two settings are.

## Limits
- **Phones come through relays as long as direct connections are off** (the default, ADR 0150), and browsers always: a web view cannot open direct connections. So whatever a phone loads passes a relay as well as the host, and a relay limits each client: with the example's 2 MiB/s a host behind a foreign relay serves about 130 listeners. Whoever keeps files should run the relay on the same machine and raise its limit. For the same reason only computers and phone apps pass files on, never browsers.
- **More than one line can carry:** the folder can be given out by any web server (HTTPS, ranges), and a reader checks the pieces the same way. Not built.
- **The key comes when the seller's phone is on.** Until then the buyer waits, as with every order. A *key keeper* could answer at once: the buyer signs with the key of this one purchase, whose hash is the order's number on the ledger; the keeper looks the payment up on the ledger and seals the work's key to the buyer. It would learn no more than the ledger shows, but the seller has to trust it with the key. Designed, not built: owner's decision (P04 `2do.md`).
- **Who has the key can pass it on,** as they can pass on the opened work. No lock prevents that. Everybody gets the same locked file, so there is no personal mark in it; the marked copies of `capita-marks` need a file for each buyer or a later version of the format with some pieces in two variants.
- **A host cannot look into a locked work.** A seller could lock something else than what the registry checked. The buyer's phone notices by the hash and the buyer can complain; a report takes the offer down and the file goes with it. Later the works service, which sees the work anyway, could lock it itself.
- A host sees the network address and which file somebody loads, not a person. If a phone sends its order letters to the same host with the same network key, the host could put the two together; the app should load files with a key made for that alone (to be done with the screens, 2.78).
- Somebody with many keys and lines can take all places of a host, as with ADR 0055; there are other hosts, and space and speed of the owner stay within the limits set.
- A device that passes files on shows its network address and the files it has to hosts and to those who load them: close to a list of what its owner bought. Hence a network key for this alone, no names, and a clear word where it is switched on. Only locked works and samples may lie in the folder it passes on, never an opened work.
- Somebody with many keys can fill the board of devices a host names. Then the host gives the files itself, as before.
- Each connection can hold up to 2 MiB to send and 2 MiB received in the host's memory: 1 GB if all 256 places are taken by somebody who does it on purpose; far less in ordinary use (see Measured).
- Whoever names somebody else's file in an own offer counts as one of its sellers after both offers ended: with much effort (own files up to the limit) that person can make one host drop it before the 30 days are over.
- A host that never kept a file does not know which ended offers named it; there a takedown has to name each offer that stands.
- Offers of version 1 are not read any more. The market never opened, so there are none.

## Attack tests
`capita-chat-net/tests/files.rs`, `capita-market/tests/files.rs`, `services/chat-mailbox/tests/files.rs`: givers that send wrong pieces, wrong lists, a list of another size, too much, too little, nothing; names that do not fit; bytes from `tools/hostile` into every new reader, for questions, answers, lists, notes of held pieces, keys and offers; a spoilt piece on the disk; a break in the middle, a restart; too many readers; a host or device that is slow on purpose, or goes in the middle; two programs that change the same folder; pieces of a locked file swapped, shortened, opened with another key; a file larger than its offer says; a blocked and a taken down file; a seller above the limit, or one who changes offers again and again; a key for another file, a work other than the registered one; a device reached only through a relay.

## Review
A fresh-context security review (2026-12-24) found no way to slip in a false piece, to leave the folder, or to open a locked work without its key, and these faults, repaired before the merge: a seller could fill a host by changing offers, almost without sending anything; bytes nobody had asked for could pile up in memory without limit, for every use of the network, not only files; a slow first host kept the good ones from being asked; a host was lost while devices delivered for long, and one slow device held a fast host back; a file taken down after its offer had ended stayed for up to 30 days, or for good when the seller named it twice; copying from an absent host held up deletion; the running host and the operator's `keep` could undo each other's work; nothing checked that a key belongs to the offer paid for; uploads could be blocked by promising pieces and not sending them; with a small speed a full house got nothing. A second look at the repairs found that a reader without the list of a file tried the addresses other devices had named, so a stranger's relay could learn who wants what; that a taken down file could come back with the seller's second offer; that slow lines loaded pieces twice; and that one spoilt piece could cost a whole file of an ended offer. Repaired, with tests.

## Alternatives
- *Hosts ask for a proof of purchase:* every host would learn who loads what, and one careless host gives the work to all. A lock needs no honest host.
- *BitTorrent:* works in no browser without extra servers, shows everybody's address to everybody, and has no limits per host.
- *A paid storage service:* cheapest to start, but one company decides what lies there (rule 43).
- *Smaller pieces:* 64 KiB would start four times faster on slow lines but make lists four times longer; a player starts with two pieces either way.
