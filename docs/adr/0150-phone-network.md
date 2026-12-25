# ADR 0150 – The network part inside the phone app: straight from phone to phone

Status: built 2026-12-25 (task 2.87: `crates/capita-phone-net`, `capita-chat-net::bridge`, plugin `CapitaNet` for Android and iPhone), test data only, **switched off** until the owner of a phone wants it. Not tried on a real phone yet. Extends [ADR 0039](0039-chat-network.md) (the network), [ADR 0070](0070-chat-in-the-app.md) (chat in the app) and [ADR 0130](0130-large-files.md) (passing files on). Design: Claude's.

## Context
The app is a web page inside a web view, also on phones. A web view cannot send UDP, so everything a phone sends goes through a relay, even to a phone in the same room. That costs time and the relay's line, and it kept phones from passing files on: ADR 0130 counts only direct ways.

## Decision
1. **Only the lowest layer goes native.** `capita-chat-net` has one swappable interface (`Transport`). The native library runs iroh with UDP; the page keeps everything else: letters, encryption, keys, contacts, storage. Between them lies `BridgeTransport`, one more `Transport`. So protocols and formats are unchanged, and a phone app, a browser and a computer talk to each other as before.
2. **The bridge** (`bridge/mod.rs`) carries frames in batches of bytes: network and streams by number, credit for each stream so that neither side piles up memory, fixed limits for sizes and counts, in total and for each person (4 connections, 32 streams on each; half of all places stay the page's own). Whatever does not hold ends the line. Java and Swift only pass the batches on and never look inside. They know a line by a number, not by a pointer; a wrong or old number does nothing.
3. **One door in the app:** `app/native/net.js`. Is the native part missing, does it not start or not answer within five seconds, does it die or say nonsense, the page goes on over relays as before and tries again after ten minutes. The browser never sees any of it.
4. **Direct connections are off by default.** The switch stands on the screen with one's own chat code and is there only where the native part is. It says who learns the internet address, and that a VPN may not hide it.
5. **With it on, the phone is called only by the people it chats with** (`IrohConfig::known_only`). It calls them, its own mailbox, and the mailbox somebody named to whom it writes or whom it asks – that one only for the errand; then the connection ends and the phone forgets it. The reason is iroh's: right after the handshake it sends the other side every address the device has, and that cannot be switched off for one connection. So strangers are turned away before the handshake; the relay names who calls. Their first letter goes to the mailbox instead, the phone hears the knock and fetches it, about three seconds later. Dialing somebody unknown is refused inside the phone.
6. **Kept private as before:** no address in the reach card, callers bring no names that the phone would look up in the DNS, no request to the home router to open a port. The network key comes from the page's store at each start and stays in memory; the bridge is kept out of the shell's log (`loggingBehavior: none`). Texts and the market stay in the page, over relays and with one-use keys.
7. **Passing files on** (`share::Switch`) hears from the phone now whether it is on Wi-Fi that costs nothing by the byte and on power. It stays off by default and needs all of: switched on, Wi-Fi, power, the page there. It has a network key of its own, new each time, so files and chat are not put together. A folder of at most 1 GB, outside the phone's backups. No screen uses it yet (tasks 2.78, 2.82).
8. **The page must be there.** After 90 seconds without a word of it the native part leaves the network and stops loading files. Nothing runs in the background after the app is closed.

## What a direct connection shows
| who | learns with it on | with it off |
|---|---|---|
| a contact | this phone's internet address, those in its home network too, and when it is on | that the phone is on, and its relay |
| a computer that keeps letters, one's own or that of somebody one writes to or asks | the same, for as long as it is needed | the network key, not the address |
| a stranger who has the code | nothing new; is turned away | that the phone is on |
| the relay | address, who with whom, how much until the direct way stands | address, who with whom, how much, all the time |

An internet address gives the provider and roughly the town. What is written stays encrypted end to end either way.

## Measured
Two phones behind two simulated home routers (50 Mbit/s and 8 ms to the provider each, 15 ms more to the relay in a data centre), on this project's laptop (`tests/lab.rs`, debug build):

| | through the relay | from phone to phone |
|---|---|---|
| there and back | 95 ms | 35 ms |
| 12 MB in one go | 34 Mbit/s | 43 Mbit/s |
| connected after | 98 ms, a network that is up already | 152 ms, straight after 294 ms |

The page's end is in these figures, but as a program and not as WebAssembly in a web view. The gain grows with the distance to the relay, and with a relay that limits its users.

Letters: a stranger's letter lies in the mailbox after 20 ms where the relay is near. After half a second without network a connection goes on by itself.

What it costs a phone: the native part of a chatting app as a program on the laptop takes 11 to 16 MB of memory and less than one second of computing in a minute. The Android library is 7.0 MB (64-bit) and 4.9 MB (32-bit); the alpha's single APK holds both and grows from 16.0 to 27.9 MB, a store sends each phone only its own. Without use nothing runs. In the emulator (Android 15) the library starts, answers the page and knows Wi-Fi and power. Battery was not measured.

## Limits
- **Simulated only.** Two phones in one test are programs on a computer, or browsers with the native part beside them; the Android emulator shows one phone alone; the iPhone build is made and linked, not run. No real phone was used: not for battery, not for mobile networks, not for how long iOS leaves the app its sockets. The test on two real phones is an owner step (P04 `2do.md`).
- **People choose their own mailbox.** A contact, somebody in a room, or whoever shows a code may name a computer of their own as the place for their letters, even their phone. Who writes to them or asks them with direct connections on shows that computer an address, once for each errand.
- **A lying relay** can name a wrong caller. The handshake then fails, because the caller lacks the key; the relay knows the phone's address anyway.
- **Somebody who already knows address and port** can come to the handshake without a relay. They are turned away after it, and may have been sent the phone's other addresses. The port is a new one at each start. Whoever tries the ports of an address, or sits in the same Wi-Fi, also sees the phone's network key there and can tell that this address uses the chat.
- **People in the same room, and those only asked for a chat, are not friends** in this sense; their letters go through the mailbox.
- **Two mobile networks** with strict address translation find no direct way; there the relay goes on.
- **iPhones ask** for access to the local network when the first direct way is tried in one's own Wi-Fi. Whoever says no still gets ways over the internet.
- **32-bit and very old phones** get the library too (Android 7 and newer, iOS 15 and newer).

## Attack tests
`crates/capita-chat-net` (bridge), `crates/capita-phone-net/tests/doors.rs` and `phone.rs`: bytes from `tools/hostile` and cut, swapped or doubled frames in both directions; streams nobody opened, credit nobody gave, more data than credit; batches above the limit; wrong, old and double line numbers; a page that freezes; a stranger who calls; a friend who is none any more; a friend who wants all places; a mailbox that calls; a file that is asked for from nowhere, a page that goes while it loads. `app/tests/net.test.mjs`: a shell that says nonsense, says nothing, dies. `app/tests/phones/chat.mjs apps`: two phone apps with a real relay and mailbox, one of whose native parts is killed in the middle of the talk. `crates/capita-phone-net/tests/lab.rs`: two phones behind two home routers.

## Review
A fresh-context security review (2026-12-25, reading only) found no fault in memory handling, in the bridge's reading, or in the library's doors (`door.rs`), and these faults, repaired before the merge: switched off while the phone was just connecting, direct connections could stay on, and hiding or leaving the app at that moment left the native network running; somebody's mailbox stayed on the list of those the phone speaks with for good, so that ending a chat did not cut off a person who had named an own computer (or phone) there, and mailboxes could call; one contact could take all places for streams; streams the page had given up stayed in the native part; loading a file went on without the page; on Android the news of battery and Wi-Fi could overwrite each other; a shell that never answers kept the chat from the relays; a stranger knocking again and again made the phone ask its mailbox every three seconds. Each has a test, except the two in Java, the one about knocking, and leaving or hiding the app while it connects. A second pass found the repairs sound, and two small faults, repaired too: a friend's device named as somebody's mailbox lost its connection, and one late answer of the shell put the native part aside until the next start.

## Alternatives
- *The whole chat native:* two copies of encryption and storage, one for browsers and one for phones, which have to stay the same. More speed nobody would notice.
- *Two networks with the same key, relay in the page and direct in the shell:* a relay sends to one of two devices with the same key, now this, now that.
- *A second key for direct ways only:* contacts would have to learn it first; one more thing on the reach card, and it does not hide the address either.
- *Changing iroh so that it asks before it sends addresses:* the right place, but a fork of a security library to look after. Worth a request to its makers.
- *On by default:* faster for everybody, but addresses would go to all contacts without anybody having said yes.
- *WebRTC data channels, which the page has already for calls:* a second network with its own handshake and no relay of ours; and it, too, shows addresses.
