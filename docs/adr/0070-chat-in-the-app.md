# ADR 0070 – The chat in the app: one Rust book, thin doors, members from the chain

Status: built 2026-12-22 (task 2.12, stages 2 + 4 of `P04.7_technical-building-details/verified-chat.md`), test data only; nothing is deployed. Completes [ADR 0032](0032-verified-chat.md) (who may chat, encryption) and [ADR 0039](0039-chat-network.md) (network). The screens are plain and wait for the interface concept (task 2.1).

## Decision
1. **What decides is Rust, what shows is JavaScript.** `crates/capita-chat-app` holds everything a phone knows about its chats: whom it asked, who asked it, open chats, letters not sent yet, the daily quota. `crates/capita-chat-wasm` gives it doors for JavaScript, `app/features/chat/` screens. The same crate runs in tests with a network in memory, in the browser, and later in a native shell.
2. **One step, one write.** Each step hands the app one bundle – entries to write, entries to drop, messages to show – and goes on only when the app says it is on the disk (one IndexedDB transaction). Only then is a letter confirmed to its sender or mailbox. A phone that dies in between has taken the letter or has not; it never loses one, and never uses a key of the encryption twice.
3. **Chats of two** are MLS groups of two that nobody else can join (`capita_chat::group::create_pair`, `join_pair`): the partner must be the account that was asked, checked against the chain.
4. **Meeting by code.** A person shows a code (account, chat key, mailbox, name); the other scans it and *asks*. Without a yes nobody can write. A no is not reported. A request is signed for the one phone it asks: whoever got it cannot hand it on in the asker's name. One request per account waits at a time, at most 50 in all. There is no list of members and no search: finding strangers is an open question.
5. **Signing in** = one confirmation with the money key (fingerprint, face, PIN), good for `chat.cert_days`; the app asks again in the last three days.
6. **Members come from the chain.** `capita_chat_net::live::LiveChain` reads an account – keys, verified, active, the person's first account – before it checks it, through whatever gives raw storage: the mailbox asks its node, the app its light client or test network. New values: `chat.chain_fresh_secs` 60 (read again after this), `chat.chain_stale_secs` 3600 (go on this long while the chain cannot be asked). An account that could not be read is refused with *not now*, never with *no*, and the sender tries again. Whose signatures count – identity services, passkey sites – is read the same way (`ChainView::trusted`): a new service counts and a withdrawn one stops counting while mailbox and app run. A name card of a service that does not count is no name; the person is still who the account says.
7. **Names.** The identity service signs a name card with the claim (`services/issuer/src/names.rs`): first given name and family name of the document. It goes to the phone, and from there only into sealed letters to people one chats with: what a phone shows of itself to a mailbox or an unknown phone carries no name. The service does not keep it, the chain never sees it. A child gets none. Through the front desk (ADR 0056) it travels inside the sealed answer, whose length stays the same; where the chat is stands in the word the identity service signs, so a desk cannot send phones to a chat of its own.
8. **Where the chat is** the apps learn from the identity service (`chat` of `GET /v1/info`). Neither relay nor mailbox can read or fake a letter. What a mailbox does see: which account leaves letters for which phone, when, how big, and the network address – so whoever names the mailbox decides who sees that. The same goes for a code: scanning it shows the mailbox in it the own account and address.
9. **On the phone** all is sealed with a key the browser does not give out (AES-GCM, IndexedDB), one store per account; it is deleted when the device leaves its account, or when another account opens the chat. One window at a time (Web Locks): two would use the same keys. The app is out of backups on Android and iPhone: a restored copy would be the phone's twin.
10. **Battery.** The module (4 MB, 1.6 MB zipped) loads only for people who chat. While the app is in front it fetches every 30 seconds and hears letters at once; 20 seconds after it is left it goes off the network. Nothing wakes a sleeping phone.

11. **Nobody blocks a mailbox.** Letters that have to wait do not hold up those behind them. A letter of a chat the phone does not know stays one more round (the welcome that opens the chat may lie behind it), then it goes. One account has at most `chat.mailbox_boxes_per_person` (8) boxes; its own oldest makes room.

## Limits
- The store's key lies beside the store: it protects against a look at the files by other pages and against copying single values, not against somebody who holds the unlocked phone or its whole disk.
- A chat of two makes no new keys by itself after somebody copied them (MLS commits are not sent). Signing in anew every 30 days renews who may write, not the group's keys. To be built with groups.
- One phone per person in a chat; a second device starts chats of its own.
- A person who said no can ask again only after being asked.
- The chain has no field yet for a chat ban (ladder of rule 27 for the chat): the code asks for it and gets „none“.
- Phones and browsers reach only relays with a publicly valid certificate; the mini server's own authority is not enough.

- A mailbox that means harm can send old letters again: after some hundred newer ones the phone no longer knows them and shows „a message that could not be read“; no text repeats.

## Review
A fresh-context security review (2026-12-22) found no way to read, join or fake a chat, and these faults, fixed before the merge, each with a test where one is possible: requests could be handed on; one member could block a mailbox for days; a hiccup of the mailbox's node destroyed letters; names went to every host; a request coming while one asked was lost. Fixing them showed one more: after a no, two who then both asked could wait for each other for ever.

## Tests
`capita-chat-app/tests/chat.rs` (asking, yes, no, lost phones, letters twice or late, a store that fails, the quota); `capita-chat/tests/pair.rs`; `capita-chat-net/tests/live.rs` (against bytes the runtime wrote); `chat-mailbox/tests/node.rs`; and `app/tests/phones/chat.mjs`: two browsers of different makers with the built app scan each other's code and write through a real relay and mailbox.

## Alternatives
- *The logic in JavaScript over small Rust calls:* shorter doors, but the order of writes – which is what keeps the encryption safe – would live in code no compiler checks.
- *OpenMLS's own storage in the browser:* one write per key instead of one per step; a phone that dies in between is left with half a step.
- *Names looked up at the identity service when a chat opens:* the service would learn who talks to whom.

## Offene Fragen
In P04 `2do.md`: which name is shown (default: first given name + family name); finding people beyond a code; bans of the chat on the chain; groups and a second device; waking sleeping phones (ADR 0039).
