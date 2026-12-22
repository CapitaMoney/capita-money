# ADR 0072 – Video calls from phone to phone

Status: built 2026-12-22 (task 2.17), calls of two. Builds on [ADR 0039](0039-chat-network.md) and [0070](0070-chat-in-the-app.md).

## Context
- Everything that communicates is peer to peer, with as few servers as possible (master rule, owner 2026-12-17). Earlier plans (Jitsi, LiveKit) need a video server.
- Calls are „inside the chat“ (rule 13), between verified people only.
- Texts about it must be true (owner): who relays a call carries all of it, and the other side sees an internet address.

## Decision
1. **WebRTC, straight from phone to phone.** The browser parts of both shells have it; picture and sound are encrypted from phone to phone (DTLS-SRTP).
2. **The chat carries the signals.** What two phones have to tell each other (SDP) travels as a second kind of letter in the chat of two (`capita_chat::message::Body`): ring, answer, end. It holds the fingerprints of the call's keys, so the chat's signature covers them: who is on the picture is who the chat says, and no one in between can take their place. Bans and frozen accounts stop calls as they stop messages.
3. **One question, one answer.** Each phone collects its ways first and tells them in one letter. No later changes, no renegotiation.
4. **The called phone does nothing until its member takes the call:** no camera, no connection, no address told.
5. **A ring is a line in the chat** („Video call“); what it says is not kept. A ring older than `chat.call_ring_secs` (45, default) does not ring, it is a missed call. So the mailbox needs no rule of its own.
6. **Both call each other at once:** the smaller id is the call, on both phones.
7. **What is my address?** A phone behind a home router cannot know. The chat's relay answers this one question (STUN, `services/chat-relay/src/stun.rs`), if its operator switches it on. It is an exception to „no servers“ like the relay itself, of the same operator, and replaceable: the identity service names it (`[chat] stun`). It does not carry the call and keeps nothing. No STUN service of a third party is used.
8. **No call runs unseen.** Whatever leads away from the screen ends the call; behind another app the camera is off. A call does not come in front of a check, a payment or any other screen where a tap means something: a word tells of it, the chat opens it. "Take the call" works after 0.8 seconds, so that a tap meant for the screen before is no yes.
9. **Nobody is rung to exhaustion.** After "Not now" the chat does not ring for `chat.call_quiet_secs` (300, default), and never more than 3 times within that; its calls show as missed.

## Limits
- **Not every pair of phones finds a way.** In one network it works; between two homes mostly, with STUN. Many mobile networks do not let phones through to each other: there the app says so. It needs somebody who relays – members who opt in, and one backup server (owner 2026-12-17). Not built.
- **The other phone learns the internet addresses** – of the home network and past a VPN too –, and the caller tells theirs with the ring. Hiding them needs a relay; the switch comes with it. The app says so before the first call and before one is taken.
- Who runs relay and STUN sees that two phones were busy at the same time, and can guess that they called each other. Nobody learns from a server that they did.
- A phone that is not on the network does not ring; it shows a missed call later. Waking a sleeping phone needs a push service (open, as in ADR 0070).
- An answer from one's own mailbox may come late: the phones fetch every 30 seconds. Phones that are both in front reach each other at once.
- Calls of more than two are open.

## Alternatives
- *Picture and sound over iroh:* one network for everything, and its relays exist – but in a browser it only runs through relays, so every call would pass a server, and we would have to write jitter buffers, echo and codecs ourselves.
- *Own server (LiveKit, Jitsi):* works everywhere, but sees who calls whom and carries all of it.
- *Public STUN servers:* free, but a third party learns who prepares a call, and can be switched off.

## Review
A fresh look at the code (2026-12-22) found no way to switch on a camera from outside and none to take a place in a call. Fixed after it: a third caller blanked a running call; a ring interrupted a verification and could leave a call running behind its screen; a half-written message could go to the caller; ringing without end; the order of late steps.
