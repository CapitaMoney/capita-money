# ADR 0056 – Front desk: a check waits sealed while the identity service is off

Status: built 2026-12-22 (task 2.49), not switched on anywhere. Owner O108, O109 (2026-12-07, 2discuss AO): the check runs on a small computer at home, uploads wait on ordinary webspace, sealed to that computer, deleted after. Q-a to Q-d of P04.2 `verification.md` §9.6; the details are Claude's defaults. Extends [ADR 0014](0014-identity-service.md), [0024](0024-hardware-keys-checked-phones.md), [0038](0038-on-device-verification.md), [0051](0051-verification-table.md).

## Context
A check needs a fresh nonce (the phone's chip signs it) and random steps for the face, answered within 180 seconds. Both came from the identity service, so it had to be reachable all the time. A computer at home is off at times and has no public address; the webspace is always on, but belongs to a hoster and runs PHP only.

## Decision
1. **Who does what.** The desk (`services/desk`) gives nonces and steps and keeps time. The identity service (`services/issuer/src/desk.rs`) judges. It calls the desk once a minute; nothing calls it.
2. **Tickets instead of memory.** Ticket and steps carry the desk's signature and the time. The desk keeps nothing until a packet arrives, so starting checks cannot fill it.
3. **One packet per ticket, stamped.** The desk checks ticket and steps, takes the packet if the steps were asked for at most 180 seconds ago, and signs hash and arrival time. The identity service checks all of it again – also that the steps are as many as the rules ask for – and judges as of the stamped moment.
4. **Sealed both ways.** The packet is sealed to a key only the identity service has (HPKE, RFC 9180: P-256, HKDF-SHA256, AES-256-GCM – all in every phone's web view). The answer is sealed with a key exported from the same encryption, which only that phone has. Lengths are filled up, so they tell neither the document nor a yes or no. No picture is in the packet (ADR 0038); a service whose rules check faces on the server (`ondevice.policy = server`) cannot have a desk.
5. **The desk learns no account.** The ticket holds a hash of the request with 32 random bytes; the request is inside the packet. The phone's attested key signs the session, so the account is fixed from the first moment.
6. **The desk cannot pass off a key of its own.** The identity service signs its whole `/v1/info`, with the sealing key, with the key it signs claims with. The app reads that key from the ledger (`Credential::Issuers`) and sends nothing if the signature fails. An address that was a desk once is not accepted as anything else later.
7. **Used once.** Before an answer leaves, session, packet hash and answer are written to a journal. The same packet gets the same answer again; another packet of that session is never judged. The journal forgets after nine days; the packet is bound to its ticket's text, so an old packet does not open under a new ticket. The claim's own record names the check it came from: if the power fails before the journal is written, the same check gets the same answer and a paid ticket counts once. The phone keeps the key for its answer before the packet leaves. If the service cannot judge at the moment (share holders out of reach), nothing is written and the packet waits.
8. **„Did you have an account before?“ is asked first** (ADR 0051 asks it only when the data match). Otherwise name and birthday would have to wait on the service until the person looks again.
9. **Weak tries stay on the phone.** The app applies the service's face values itself before sending, so nobody learns hours later that the light was bad. The service decides again.
10. **The answer.** The home screen looks when it is opened (at most once a minute; no timer, no push server). The phone reminds itself once after four hours. The text is the owner's: „We'll notify you when you're verified – usually within a few hours.“
11. **Own phone only.** A helper's or parent's phone would have to pass the answer on hours later; the app says so. The identity service itself takes such packets.

| value | default | meaning |
|---|---|---|
| `verification.queue_wait` | 7 days | longest wait of a packet; the desk closes when the service has not called for that long |
| `verification.queue_answer_kept` | 30 days | longest wait of an answer |
| `verification.queue_most` | 500 | packets waiting at one desk |
| `verification.queue_per_address` | 20 | packets of one internet address a day (counted by a hash whose key is thrown away daily) |

## What a taken-over desk can do
Lose packets, refuse people, choose nonces and steps, stamp a wrong time. So it can give somebody more than 180 seconds or steps known beforehand – a filmed face must still come out of the genuine app on a checked phone (ADR 0024). It can see when and from which internet address a check comes, and how many. It cannot read, change or invent a check, nor read an answer.

## Limits
- The first time the app joins, it must reach the right address: a web address that never showed a signed word is taken for an identity service itself, as before this ADR.
- Junk packets can only be told from real ones by the identity service: up to 500 wait for at most a minute while it runs. While it is off, somebody with many internet addresses can fill the desk; people are then asked to come back.
- The claim is signed when judged, not when sent.
- The key packets are sealed to stays the same: whoever kept copies of packets and later steals that key can read them.
- A phone that joined through a desk accepts nothing else at any service address later (point 6). Going back to a service without a desk needs an app that forgets the desk, or a new installation.
- Offene Frage: the privacy notice must name the hoster and the computer at home (P04.3) – before real documents.

## Alternatives
- *A rented server:* always on, but one more place that sees documents, and it costs. Then no desk is needed; phones that already joined through one need the step under Limits.
- *Opening the home router:* the address of the owner's home in public, and no answer while it is off.
- *A picture-free check without the 180 seconds:* steps known for hours can be rehearsed or faked. No.
- *Relay through the chat network (ADR 0039):* its mailboxes stand on the same computer at home.

## With the look before a vote (ADR 0053)
The print of the chip photo that opens votes waits on the phone with the check and is kept once the chain has taken the claim. A check judged hours later opens no vote by itself: the next vote asks for a look into the camera.
