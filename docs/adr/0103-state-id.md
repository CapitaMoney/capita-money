# ADR 0103 – German online identity card and EU wallet as checks

Status: built 2026-12-23 (task 7.2), engine only, tested against made-up states: certificates, a wallet and an eID server made in the tests. No registration, no account, no call to a real service. Off: `verification.state_id = false`, and the service refuses to start with either section configured while it is off. Ways `eid-de` and `eudi` of ADR 0021. Specifications followed: OpenID4VP 1.0 and its high assurance profile (HAIP 1.0), SD-JWT (RFC 9901) and SD-JWT VC, Token Status List, PID rulebook of the EU's architecture document, BSI TR-03124 and TR-03130 part 1 (2.4.0); read on 2026-12-23.

## Decision
1. **Same result as the passport check:** family name, given names, date of birth, nothing else asked. The person key comes out the same (test); the claim is made in the same way, at the same level. No face check: card or phone with PIN shows the holder (ADR 0021). The place of birth is not asked: the passport check does not have it either.
2. **EU wallet:** the question asks for the personal data (PID) in either form, as text (SD-JWT) or binary (mdoc); the wallet picks. It is signed with a certificate wallets know this service by (`x509_hash`), the answer is encrypted for a key made for this one question.
3. **What counts from a wallet:** signed by an issuer whose certificate hangs on one in a folder of ours; the right kind; within its time; not on the issuer's list of revoked ones (without a word on revocation only if its whole life is a day at most); each statement among those signed; and signed by the wallet's key over our random number, our name, our address. An issuer's certificate that names another purpose (web server, driving licences) counts for nothing: a state's root may stand above those too. An unknown way of revoking refuses; an unreadable list means "ask again": better "not now" than a revoked credential.
4. **German card:** this service speaks to an eID server (`useID`, `getResult`), never to the card. Name and date of birth only. Messages are signed both ways; from an answer only the very element that was signed is read (against moved parts), and only the one key in the configuration counts. The connection shows certificates on both sides.
5. **The sent link does not work here.** ADR 0059 names the weakness of every check by link: somebody sends the link to another person, who agrees in good faith, and gets the claim with that person's data. Here the browser of whoever agreed comes back to the app with a word that counts for this check, and the app needs it to get the claim. The word lands on the device of the person who agreed. It stands behind `#`, so no web server sees it. **The card is weaker here than the wallet:** whoever starts a check can fetch its token and hand it on from an address of their own. Two things stand against that: the AusweisApp compares the server the token comes from with the reading certificate and refuses strange ones (Vermutung (Claude, ungeprüft): so read in TR-03124, to be tried); and the word is given out once, only after the eID server says a card was read – coming too early ends the check.
6. **Only the account itself starts a check:** its first key signs chain, account and time, as in ADR 0059, under a tag of its own.
7. **Names in Latin letters throughout, a whole date of birth:** else a person of the association, as in ADR 0059. The German card names people without a full date of birth; they go the same way.
8. **Nothing is kept.** Open checks live in memory, 15 minutes, and are cleared every minute; after that, and after a restart, one starts again. In the claim's record stands the kind of proof, never the data.
9. **Not together with face dedup** (ADR 0030): neither way brings a face print. The service refuses to start with both, as with Didit.
10. **The wallet may move an account to a new phone**, unlike Didit: the word of point 5 shows that the person themselves is there, and the state's word is as strong as the chip's. The card may not yet, a person of the association decides: until the trial of point 5 with the real AusweisApp has passed.
11. **Playing with it costs little:** when too many checks are open the oldest one without a good answer goes, not the newcomer; the eID server is asked for `daily_sessions` a day at most. A limit by address belongs into the web server in front.

| value | start | status |
|---|---|---|
| `verification.state_id` | false | default |

## Interface
`POST /v1/state-id/start` `{ask, way: wallet / card-phone / card-computer, signed}` → `{check, url}`: the app opens `url`. `POST /v1/state-id/result` `{ask, check, word, before}` → the claim, or why not; 503 `later`: ask again. Wallets, AusweisApp and browsers use `/v1/wallet/question/…`, `/v1/wallet/answer/…`, `/v1/eid/token/…`, `/v1/eid/back/…`; the log leaves out their last part. Configuration: `services/issuer/issuer.example.toml`, `[checks.wallet]`, `[checks.eid]`.

## Before it is switched on
Every one of these needs somebody to act in the name of a legal body, and the legal check (7.1, P04.6):
- Germany's card: a certificate for reading (Berechtigungszertifikat) with a stated purpose, and an eID server: rented, or run by us. The purpose "name and date of birth for a person key" has to be allowed.
- EU wallet: registration as a relying party in one member state, its access certificate, the lists of issuers of the states we take people from, and, in Germany, the registration certificate that says what we ask (goes into the question as `verifier_info`; not built, its form is not final).
- The reading certificate's description must name this service's TLS certificate, and a token handed on from a strange address must be tried and refused (point 5). To look at in the same run: whether an honest person's return ever meets "no result yet".
- A run with real test systems. **Vermutung (Claude, ungeprüft):** three details could only be read second hand: the exact parts of its messages an eID server wants signed (its WSDL could not be found; signed are body and time), how ISO 18013-5 words the mdoc's parts (the standard is not free), and which status form each state uses.
- The app's screens.

## Offene Frage
- Whether people of one state may be asked to use its electronic identity first (cheaper, no face), or always choose.

## Limits
- Somebody who hands over phone, card and PIN hands over the identity; no check at a distance prevents that.
- Names can be written differently on card, wallet and passport (artist's name, umlauts in one, not in the other). `capita_person_key` levels what it can; the rest are two keys, as between passport and driving licence.
- One signature kind each: ES256 for wallets, RSA with SHA-256 for eID servers. Others are refused.
- The lists of issuers' certificates are files somebody has to keep up to date; the EU's signed lists of trust are not read yet.

- An eID server's answer is not tied to its question beyond the connection, which hangs on one root only: somebody inside that connection could play back an old signed answer.

## Review
One fresh-context security review on 2026-12-23: no way found to a claim no state signed. Ten findings, all worked in: the card's word given out too early, certificates for other purposes, a second question that spoiled a good answer, "ask again" that could not succeed, names left in memory on quiet days, credentials without a word on revocation, a table and an eID server anybody could use up, the question about a former account, a secret in the log.

## Alternatives
- *A provider in between* (as Didit): one more who sees names; the specifications are open.
- *The wallet through the browser* (Digital Credentials API): binds the request to the page and is the better way in time; not in all browsers yet. The questions are the same.
