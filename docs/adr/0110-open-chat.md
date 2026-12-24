# ADR 0110 – The open chat: unverified people, the tick, rooms

Status: built 2026-12-24 (task 2.72), test data only; nothing is deployed. Changes [ADR 0032](0032-verified-chat.md) (who may write), [ADR 0039](0039-chat-network.md) (mailbox) and [ADR 0070](0070-chat-in-the-app.md) (the app). Source: owner's rule talk, defaults C142 (P04 `rules.md`). Ratings (task 2.73) are not built; a message in a room says who wrote it (`chat::From`), a rating of them would hang there.

## Decision
1. **Everybody with an account chats.** `rights::may_chat` = account on the chain, active, no ban, the person's first account. `may_post` (forums, keeping a forum) still needs somebody verified; the market is as it was.
2. **The tick is read, never told.** Verified = their document was checked (`verification.document_level`) and the check still holds: a child checked by a parent (level 1) has no tick yet. It comes from the chain each phone reads itself, with every request, welcome and message, and once an hour for everybody known. No letter, code or card can say „verified". When a verification runs out, the tick goes; the person stays known, so a second account of theirs still does not write.
3. **Names.** An identity service's signed name comes first. Without one, people choose a name (40 characters, letters, figures and plain signs: no ticks, no signs that turn the writing round), signed with their chat key. The app always says that it is self-chosen; it never takes the place of a signed name.
4. **Unverified people write only where invited.** Each phone's code carries an invitation (16 bytes made from its secret). A request of somebody unverified counts only with it, or if this phone asked them or chats with them already; every other one is dropped without a word. At most `chat.unverified_asking` of them wait at a time, beside those of verified people, not instead of them. A switch in the app lets only verified people ask.
5. **Minors and unverified people do not meet** (`rights::may_meet`): not by request, chat, message, room or mailbox. A minor is a verified person younger than `chat.adult_age`; somebody verified whose date of birth the chain does not know counts as one. The words on the screen do not say why.
6. **Small quota.** `chat.unverified_messages_per_day` letters a day for each receiver and each mailbox. In a mailbox each unverified sender fills at most a sixteenth of a box a day, all together only its first half; unverified accounts have `chat.unverified_boxes_per_person` boxes, all together at most half of a host's.
7. **Rooms.** Several people, for everybody, for verified people only, or for unverified people only. The room's id is a hash over all it says – for whom, title, whose phone opened it –, so nobody can say something else about it later. The phone that opened it alone lets people in, one by one after a yes, and takes them out (MLS commits; any other phone's commit is refused). Anybody inside can show the code. At most `chat.room_members` phones.
8. **Every phone checks who is in a room.** Before it writes, a phone reads the accounts of all inside; is somebody there who may not be, it writes nothing and says so. What comes from somebody who does not fit is dropped. So a changed app of the opener shows nobody's words to somebody the room is not for. An honest opener's phone takes such people out by itself.
9. **Calls stay with two verified people**: a picture is more than words.

| value | start | status |
|---|---|---|
| `chat.unverified_messages_per_day` | 30 | default |
| `chat.unverified_asking` | 10 | default |
| `chat.unverified_boxes_per_person` | 2 | default |
| `chat.adult_age` | 18 | default |
| `chat.room_members` | 30 | default |

## Limits
- **How old an unverified person is, nobody knows.** Children without a check can chat with unverified people. The rule protects minors who are verified.
- **A ban does not hold throwaway accounts:** a banned person can come back unverified. They then need an invitation, have the small quota and no tick.
- The quota counts at each receiver and each mailbox, not over all: there is no place that sees all letters, on purpose. Many accounts have many quotas; what they reach stays behind invitation, waiting list and half a box.
- A child checked by a parent is a minor without the tick: chats of two with verified people, no rooms.
- An invitation is as public as its code: a code on a poster invites everybody. It stays the same as long as the phone's chat keys do; until it can be renewed, the switch of point 4 helps.
- Is the opener's phone lost, nobody new gets in and nobody gets out; the others go on until somebody inside stops fitting. The room then has to be opened anew.
- Who comes in sees nothing written before. Who was taken out keeps what they read.
- Everybody in a room learns the account, name and mailbox of everybody else in it.
- A room's changes reach each phone by the same mailboxes as letters: a mailbox that holds them back can hold a phone behind, not make it believe something false.

## Attack tests
`capita-chat/tests/room.rs`, `capita-chat-net/tests/memory.rs`, `capita-chat-app/tests/open.rs` and `rooms.rs`: requests without or with a guessed invitation; many throwaway accounts at a person's door, a room's door, a box, a host; the quota directly, at the mailbox, with new letters; a minor asked, written to, let in, or known as one only after the letter was sent; a name signed by a service of one's own, ticks inside a name; a room's code that says something else; a commit of somebody other than the opener; an opener who lets in, or keeps, somebody the room is not for.

## Alternatives
- *A server that keeps the rooms:* no phone would have to be on for somebody to come in; but it would know who talks where and could let anybody in.
- *Everybody inside may let people in:* a room would grow without anybody looking; whom to ask when two disagree?
- *One quota over all mailboxes:* needs a place that sees all letters.

## Offene Fragen
In P04 `2do.md`, each with a recommendation: the number of messages; whether people may open rooms they do not belong to; minors in rooms for everybody; calls with unverified people; whom an unverified banned person is; a second phone that can let people in.
