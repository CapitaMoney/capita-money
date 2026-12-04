# ADR 0039 – Chat network: iroh behind one interface, reach cards, sealed letters, mailboxes, forum gossip

Status: built 2026-12-04 (`crates/capita-chat-net`, `services/chat-mailbox`, `services/chat-relay`), test data only. Tested with many devices in one process, on real iroh endpoints with a local relay, end to end with the service binaries, and behind real NATs in network namespaces (CI job `chat`). Alpha test services on the owner's mini server (runbook `P04.7_technical-building-details/mini-server-test.md` of the project). Not built: the app module (WebAssembly bindings and screens), the mailbox reading the chain itself (it reads an accounts file of test data, P04 task 2.12), wake-ups for sleeping phones, a native plugin. Stage 3 of the concept `P04.7_technical-building-details/verified-chat.md`.

## Why a new ADR and not an amendment of 0032
ADR 0032 decides who may chat and how messages are encrypted: identity from the chain, OpenMLS. This ADR decides how the bytes travel. They change for different reasons: the network may be swapped (libp2p, rule diary 31 direction) without touching identity or encryption, and ADR 0034 point 3 asks for an outside service behind one interface. One ADR per layer keeps 0032 readable and lets a later network decision supersede this one alone. ADR 0032's status line points here.

## Context
- Rule 24: data with the member, a serverless P2P network that cannot be shut down. Rule 31: alpha on the owner's mini server with test data; direction: always-on member devices take over. Rule 32: no fees, a free quota per person. Rule 43: the community does the work – servers only where no device can do it; a relay or mailbox is a program any member runs.
- ADR 0032 left out: transport (iroh first, libp2p fallback), mailboxes, the device store, sanctions on the chain, screens.
- A phone is often offline or asleep, behind NAT, in a browser without UDP.

## Options
- **Transport.** *iroh* (1.x stable, QUIC with raw public keys, dials by key, hole punching with relay fallback, own relay server, gossip crate, compiles to WebAssembly for browsers) – *libp2p* (in the Substrate node already; Noise, yamux, DCUtR, circuit relay v2, gossipsub, WebRTC/WebTransport for browsers; heavier, more moving parts) – *own protocol* (no: reviewed parts only, ADR 0032).
- **Offline delivery.** *Mailboxes holding per-device sealed letters* (the mailbox cannot read, deletes after fetch) – *store MLS messages per group on a server* (Matrix-like: a server knows the groups) – *only deliver when both are online* (phones would miss most messages).
- **The app.** *WebAssembly in the browser and the WebView, relay path only* – *native plugin* (Rust core via JNI/Swift: UDP, hole punching, but one build per platform) – *WebRTC data channels* (needs signalling servers anyway).

## Decision

### 1. One swappable interface (`transport.rs`)
Everything above the trait `Transport` / `Connection` – who a peer is, letters, mailboxes, forums – does not know the network. A network must give: a device = an Ed25519 key, dialing a key with the handshake proving it, many byte streams per connection, a way through NAT, relays members can run, gossip topics, a browser path. **iroh** is built (`iroh_net.rs`); **libp2p stays the fallback** (rules file register `chat-transport`): the table in `transport.rs` maps each need to its libp2p part (PeerId from the same Ed25519 key, Noise XX, yamux, DCUtR + circuit relay v2, gossipsub, WebRTC/WebTransport). Switching = one new implementation of the trait; formats, checks and protocols stay. A memory network (`memory.rs`) runs many devices in one test process.

No n0 services by default: the address book is filled from reach cards, the relays are our own (`capita-chat-relay`), nothing is published to n0's DNS.

### 2. Keys and the reach card (`capita-chat/src/reach.rs`)
Three keys per device, each for one job: the **Capita key** (money, signs the chat certificate, ADR 0032), the **chat key** (MLS, signs messages and posts), the **network key** (the iroh endpoint id; proves the QUIC end). Plus a **box key** (X25519) letters are sealed to. The chat key signs a **reach card**: `"capita/chat-reach/v1" ‖ chat key ‖ device hop (network key, ≤ 4 relay URLs, ≤ 4 direct addresses) ‖ box key ‖ mailbox hop (optional) ‖ first day ‖ last day`, valid at most `chat.cert_days`. A leaked network key moves no money and reads no message; it can be rotated with a new card. Phones put no IP address in their card (it says where somebody is; hole punching finds the direct path through the relay anyway); always-on hosts do.

### 3. Hello: every connection shows who it is (`hello.rs`)
The first stream of each connection carries a hello. A member's device sends its identity (chat certificate + name card, ADR 0032) and its reach card; the other side checks the identity against the chain as for an MLS member, the card's signature and days, and that the card's network key is the key QUIC just proved. A host (mailbox, keeper) shows only its role and is accepted where the device trusts it: named in a checked reach card or followed as a forum keeper. Refusals carry a reason code (`Refusal`) the app shows greyed out, never as a code. A device without a Capita account gets nowhere.

### 4. Letters (`capita-chat/src/seal.rs`, `node.rs`)
What travels between devices is a **letter**: an MLS message, an MLS welcome, a reach card, a key package. It is **sealed to the receiving device's box key** (HPKE: DHKEM-X25519, HKDF-SHA256, AES-128-GCM, info `"capita/chat-seal/v1"`) – on top of MLS, so that a mailbox sees not even which group a message belongs to – and padded to steps of 256 bytes. Its id is the MLS message id (ADR 0032) or a BLAKE2b hash. A sender tries the device directly (5 s); if it is not reached and its card names a mailbox, the letter goes there; one letter to a group goes to every device at once, the rest grouped per mailbox in one deposit. Delivery is at least once; the receiver drops ids it has seen (last 20 000). A receiver checks the sender's right to write today and `chat.messages_per_day` before it takes a letter directly (a letter it took before costs nothing again); a letter from the mailbox was checked there, and its sender is checked again inside it by MLS (ADR 0032).

### 5. Mailboxes (`host.rs`, `store_fs.rs`, `services/chat-mailbox`)
An always-on **host** keeps a box per device (by chat key): **register** – the reach card must name this mailbox and the device's key, the account must be allowed to receive (a posting ban still receives, a ban from social interaction does not, rule 27 ladder); **deposit** – the sender must be allowed to write, the quota counts each letter once per sender and day however many boxes it goes to, so one sender may fill at most a quarter of any box a day (else a few letters to every box would fill a host); too large letters and full boxes are refused per item, a repeated deposit is harmless; **fetch** – the device takes its letters, acknowledges them, and they are deleted from the disk at once (one file per letter); unread letters go after `chat.mailbox_keep_days`, the box with its reach card's last day; **lookup** – where a device waits, by chat key, for members who lost its card. New rule values (Claude's defaults, status `default`): `chat.mailbox_keep_days` 14, `chat.mailbox_item_bytes` 256 KiB, `chat.mailbox_box_bytes` 16 MiB, `chat.forum_keep_days` 30. Ports, store and how many boxes are the operator's own configuration. Any always-on device can run the same program (rule 31 direction, rule 43).

### 6. Forums over gossip (`forum.rs`)
One gossip topic per forum (`BLAKE2b-256("capita/forum-topic/v1" ‖ forum id)`, iroh-gossip: HyParView + PlumTree). Posts are signed, not encrypted (ADR 0032). **Only keys that showed a Capita identity take part in gossip**: an endpoint hook asks the hello before dialing a gossip neighbour and closes incoming gossip connections of keys that never showed one. Every device checks every post (identity, signature, right to write, day, `chat.posts_per_day` for live posts) and drops what fails; a neighbour that itself sends posts that cannot hold three times is not let in again and loses its gossip connections. **Keepers** (the mailbox hosts) join the topics they are asked to keep and keep posts `chat.forum_keep_days`; a device that was offline catches up from them.

### 7. Relays (`services/chat-relay`)
The upstream iroh relay server with a configuration file in the style of our services: a certificate of its own (on the mini server from the alpha's own CA) or Let's Encrypt, QUIC address discovery, per-client rate limits, and optionally a file of network keys allowed to use it (re-read every minute). A relay sees which keys talk, when and how much – never what. Devices outside a browser look relay host names up through the operating system's resolver, like every other program (`/etc/hosts`, mDNS names of a home network such as `talerserver.local`, VPNs); iroh's own resolver asks only the name servers and missed the mini server.

### 8. The app side
**WebAssembly first, for every platform.** `capita-chat-net` compiles to `wasm32-unknown-unknown` (CI checks it); in a browser iroh has only the relay path (WebSocket), no UDP. The web app runs it directly; the Android and iOS shells run the same module in their WebView – one code path for all platforms (the owner: everything for everyone), no native code per platform, works today. What it costs: all traffic of a browser or shell goes through a relay (more relay bandwidth, a little more delay); mailboxes cover the offline case either way. **Later, a native plugin** (the same Rust crate through JNI/Swift, as a Capacitor plugin) where direct paths matter – battery, latency, relay load – without changing the protocol: a native device and a WebAssembly device talk to each other through the relay already. Next steps (not built here): a `capita-chat-wasm` binding crate like `capita-ballot-wasm` and the chat feature module (`app/features/chat/`, ADR 0034 point 5), with stage 4's screens.

### 9. Alpha on the mini server
`capita-chat-relay` and `capita-chat-mailbox` run as test services next to the node, the identity service, the door and the Taler stand-in, which stay untouched. Until the mailbox reads the chain itself (task 2.12), who is a member comes from an accounts file of test data, read again when it changes. `capita-chat-try` makes test members and runs test devices for trials between machines. Two-device test 2026-12-04, laptop ↔ mini server: a letter to an offline device went to the mailbox and was fetched and deleted; online, letters went directly on a direct path (19–25 ms) and, with UDP switched off as in a browser, through the relay (20 ms).

## Tests
- `capita-chat-net/tests/memory.rs`: many devices in memory – direct letters, offline devices and their mailboxes, delete after fetch, one letter to a group by different ways, dedup, quota directly and at the mailbox, full boxes, expiry, who may keep a box, strangers, unreadable letters, lookups, forums with keepers, the post quota, strikes, a disk store over a restart.
- `capita-chat-net/tests/iroh.rs`: real endpoints with a local relay – relay-only devices, a LAN without relay, an offline phone over a restart, five devices at once, gossip only among members.
- `services/chat-relay/tests/relay.rs`: our relay with an own-CA certificate, a device that does not trust the CA stays out, the allow list.
- `services/chat-mailbox/tests/mailbox.rs`: relay, mailbox from its configuration file and two test devices run as binaries.
- `services/chat-mailbox/tests/nat.rs`: network namespaces (patchbay) – home routers find the direct path by hole punching, symmetric carrier NAT stays on the relay, a phone whose link goes down gets its letter from the mailbox, a forum post crosses every kind of NAT.

## Consequences
- The chat needs no server of ours beyond relays and mailboxes, and both are programs any member can run; the alpha's are on the mini server.
- Metadata stays visible as ADR 0032 says: a relay sees which network keys talk; a mailbox sees which box receives how much when, and the sender's account (it must check the right to write). Hiding it is later research.
- A device that runs only in a browser depends on a relay being up; members' relays in the reach cards spread that.
- New outside code: iroh, iroh-gossip, iroh-relay (MIT/Apache-2.0, n0), patchbay for tests. Their updates are followed like OpenMLS's.
- Register entries: `chat-transport` (built), new `chat-mailbox`, `chat-forum-gossip`.

## Offene Fragen
- Offene Frage: may every key use our relays (rate-limited), or only keys of registered devices (allow file)? Default: every key, with limits – reversible by one line in the relay's configuration.
- Offene Frage: waking sleeping phones. Default: the app fetches its box when opened and in the background as the platform allows; a push service (UnifiedPush/ntfy on Android, Apple's push on iOS) would make letters arrive at once but adds a third party that sees when somebody gets mail.
- Offene Frage: the mailbox values (14 days, 256 KiB, 16 MiB, 30 days for forum posts) are Claude's defaults in the rules file.
- Vermutung (Claude, ungeprüft): relay traffic of browser devices stays small at alpha size (text letters of a few KiB); measure on the mini server before public beta.
