# ADR 0038 – Verification on the checked phone; the person key's secret shared among share holders

Status: accepted for the alpha (owner 2026-12-02: direction „Selbstläufer“, rules diary 43; task map 2.32). The defaults of points 4–6 below (Didit spot checks, server fallback, lenient liveness) are Claude's defaults the owner did not object to (chat 2026-12-04); the numbers are rule values (`rules/alpha.toml`, `ondevice.*`, `keyshare.*`), status `default`. Replaces the decision "Where it runs: in the identity service" of [ADR 0017](0017-face-check.md), which stays as the fallback behind a switch. Extends [ADR 0024](0024-hardware-keys-checked-phones.md) (request digest v2) and [ADR 0013](0013-person-key.md) (way c, the shared secret, is built). [ADR 0030](0030-face-dedup.md) (face dedup) is untouched and stays off. Concept: P04 `on-device-verification.md`.

Built: `crates/capita-keyshare` (threshold OPRF: key made jointly, complaints, blame step, handing on, evaluation with proofs), `services/keyshare` (share-holder service and ceremony), the identity service's on-device path (`services/issuer/src/ondevice.rs`) and its shared key (`[keys.shared]`), blink and depth checks in `capita-face`, `crates/capita-face-wasm` (the face check as WebAssembly for the app), the app's on-device check (`app/native/ondevice.js`, `app/features/verify/`). Not built: the Didit adapter (task 2.10; the spot-check hook waits for it), share holders on separate machines (an operator step: `services/keyshare/README.md`), measurements on real people, a content security policy for the app.

## Context
ADR 0017 put the face check on the server: "A changed app could simply answer ‚same person‘." Since then ADR 0024 counts a verification only from a **checked phone**: Android key attestation names the app (package and signing certificate) and says that the bootloader is locked and the system the maker's; App Attest says the same for iPhones. A result signed with the attested key therefore comes from the genuine app on an unchanged system – for those phones the reason of ADR 0017 is gone. ADR 0024 already relies on this: the frames the server checks are filmed by that same app, a changed app could feed it a deepfake just as well.

Rule 43 ("community does the work") asks to move everything onto devices that can do it: the check onto the person's phone, the person key's secret onto several community nodes, servers only where no device can do it. Rule 24: data stay with the member. Rule 35: honest people failing is worse than a rare duplicate. Rule 26: own check first, Didit as backup.

Compute is not the limit – phones unlock by face. Trust is: like proof of work, the result must be cheap for others to check. Here the phone's signature over the result is that cheap check; what the phone cannot sign away (the chip's state signature, the attestation) the identity service checks itself.

## Decision

### 1. Face match and liveness run in the app
- **Same code as the server.** `capita-face` (YuNet + SFace through `tract`, ADR 0017) compiled to WebAssembly: `crates/capita-face-wasm`, built by `app/scripts/build-face-wasm.sh` into the Android and iPhone apps (not into the web app: a browser cannot be checked; about 11.6 MB, built by CI, not kept in the repository). The app's web part is loaded from the signed package, so the module is part of what the attestation vouches for. It runs in a module worker (`app/native/face-worker.js`): the screen stays responsive while it measures.
- **Models** as in ADR 0017, pinned by SHA-256 (`fetch-models.sh`; `capita_face::DETECTOR_SHA256`, `RECOGNISER_SHA256`). The identity service names and serves them (`faceCheck.models` of `GET /v1/info`, `GET /v1/face-models/<file>` – only those two names). The app checks the hash, keeps them on the phone (Cache Storage, kept across app updates); the module loads only the pinned files. The pins are part of the signed digest (point 2).
- **The photo stays on the phone.** The chip's photo (DG2) and the frames never leave it. The phone sends the chip files without DG2 and the digests of DG2 under SHA-1, SHA-224, SHA-256, SHA-384 and SHA-512 (the security object names one of them).
- **Liveness, lenient (rule 35).** The identity service names the challenge: `ondevice.moves` random head movements (2) and, if `ondevice.blink`, one "close your eyes" step at a random place. On top a passive **depth check**: while the head turns, the tip of the nose moves against the plane of eyes and mouth corners (parallax); a flat picture – a print or a still on a screen, however it is moved or tilted – shows none. Measured from the five landmarks: the homography of eyes and mouth corners from the straight look to a turned look predicts where a nose in that plane would be; the miss, in eye distances, is the depth of that movement, and the take counts its weakest movement. A replayed video of the real face shows its parallax: against that stands the random challenge, not this check. The blink is measured on the aligned 112 × 112 cut-out: the height of the dark part of each eye; closed = below `blink` share of the person's own open-eye height.
- **Failure is never final.** A failed try: the person may try again – a new challenge in the same session (`POST /v1/document/moves`, each valid 180 s), without reading the chip again, up to `ondevice.tries` (3). The finish answers a face or liveness result with 422 `{"error": "face", "retry": true, "triesLeft": n}`, after the last try `{"retry": false, "didit": true}`; a further challenge is refused with 429 `{"error": "tries", "didit": true}`. Then the app offers Didit (rule 26). The service never answers "refused for good" for a face or liveness result.
- **The phone reports numbers, not a verdict:** likeness, depth, blink seen, the liveness fault. The thresholds are applied by the identity service from the rules file (`capita_face::judge`), so changing one needs no new app. The app measures with the service's values (`faceCheck` of `GET /v1/info`) and sends every outcome; the service's answer says what comes next.

### 2. The signed result: request digest v2
The attested key (Android session key, or App Attest key; ADR 0024) signs

`SHA-256("capita/document/v2" ‖ nonce ‖ SHA-256(session) ‖ SHA-256 of EF.SOD, DG1, DG14, DG15, chip answer – absent = empty ‖ chip authenticated (1 byte) ‖ DG2 under SHA-1 ‖ SHA-224 ‖ SHA-256 ‖ SHA-384 ‖ SHA-512 ‖ SHA-256(challenge words joined by ",") ‖ SHA-256(detector model) ‖ SHA-256(recogniser model) ‖ outcome)`

with outcome = `1` (version, 1 byte) ‖ frames (2 bytes) ‖ fault (1 byte: 0 none, 1 no face, 2 several faces, 3 face too small, 4 not one take, 5 movements not seen, 6 no blink, 7 document photo shows no single face) ‖ likeness ‖ depth (each 4 bytes, signed, millionths; −2³¹ = not measured) ‖ blink seen (1 byte); numbers big-endian. One Rust function computes it, `capita_face::outcome::request_digest`: the identity service calls it, the app runs it inside `capita-face-wasm`. One shared test vector, `services/face/tests/vectors/document-v2.json`, checked by `capita-face` (also against an independent computation), by `capita-face-wasm` and by the app's tests with the built module.

### 3. What the identity service checks – cheaply
In this order, all without a face model:
1. The phone (ADR 0024, unchanged) – its key signed digest v2.
2. The chip: passive authentication of EF.SOD with DG1 (and DG14, DG15); DG2's hash in EF.SOD equals the phone's digest under the algorithm EF.SOD names; active and chip authentication as ADR 0024 (`capita_mrtd::check_chip_without_photo`; OpenSSL only behind `capita-mrtd`'s feature `check`, so the phone's module parses DG2 without it).
3. The outcome: the models are the pinned ones; the challenge is the session's last one, answered within 180 s; 4 to 60 frames; no fault; likeness ≥ `ondevice.same_person`; blink seen if `ondevice.blink`; depth ≥ `ondevice.depth_min` if `ondevice.passive = "depth"`.
4. Spot check (point 5); then the claim as before (ADR 0014), kind of proof `document-phone` (`via-helper` on a helper's phone).
The chain checks the claim as before: one Ed25519 signature. A few signature checks per person on the identity side, no model on any server: that is the proof-of-work-like part.

### 4. Fallback: the server check behind a switch
`ondevice.policy` picks the implementation by name (ADR 0034): `phone` (this ADR, default) or `server` (ADR 0017: the frames and DG2 go to the identity service, which runs the same `capita-face` check, now with blink and depth from the same rule values). One switch for the whole service; the app follows `GET /v1/info`. Face dedup (rule 33), when switched on, needs the print of the chip photo on the service: the service refuses to start with `identity.face_dedup` on and policy `phone`. Dedup stays off (ADR 0030 untouched).

### 5. Didit
- **No checked phone → Didit** (rule 26): unchanged; the adapter is task 2.10.
- **Spot checks:** one in `ondevice.spot_check_one_in` (50) on-device verifications, drawn by the service only after the phone's result has arrived, so the phone cannot know beforehand. Built as a hook (`SpotCheck` in the identity service): the default `NoAdapter` only counts (no personal data) and lets the verification go on. With the adapter (2.10) the claim waits for Didit's check of the same person; Didit agreeing = claim; not agreeing = like a failed check (try again, or the board). Purpose: the real fraud rate of on-device checks, and a reason not to try. Offene Frage: who pays the spot checks (Didit ≈ $0.33 each, Stand 2026-11-15; at 1 in 50 ≈ $0.007 per verification); Claude default: Capita, not the person.

### 6. The person key's secret, shared (threshold OPRF)
ADR 0013 way c. `n` share holders (`keyshare.holders`, 5), any `t` (`keyshare.threshold`, 3 – the test setting) compute the person key together; fewer learn nothing about the secret.
- **Making the key (DKG with complaints and a blame step)**, `capita_keyshare::dkg`, over ristretto255:
  1. *Deal*: each holder draws a polynomial of degree `t − 1`, posts the commitments `a_k · G` (Feldman), a proof that it knows `a_0` (Schnorr – no holder can cancel the others' secrets), and each holder's value sealed to that holder (one-time ephemeral key, Diffie–Hellman, pad from SHA-512), **each seal with a Schnorr proof that the dealer knows its one-time key**, bound to session, dealer and holder. Without that proof a cheating dealer could post another dealer's ephemeral key (or a multiple of it) and seal garbage: the honest complaint would reveal the secret of the other dealer's seal, and two cheaters of five could gather enough values to rebuild the key (found in review by the session of task 2.8; regression test in `capita-keyshare`).
  2. *Complain*: a holder whose value does not fit the commitments posts a complaint that reveals the Diffie–Hellman key of that one seal with a Chaum–Pedersen proof that its own secret made it.
  3. *Blame*, computed alike by everybody: open the disputed seal with the revealed key. The value does not fit → the dealer cheated; it fits → the complainer lied; key or proof wrong → the complainer lied. Two different signed messages for one place, malformed deals, a missing proof: the sender. Exactly the cheater is named and left out – as dealer and as holder. It goes on while at least `t` dealers and `t` holders are left (5 holders, 3 needed: up to 2 cheaters).
  4. *Confirm*: each holder computes its share (sum of its values), checks it against the public record and signs the record (`KeyRecord`: key, `t`, every holder's public share). A record counts with ≥ `t` confirmations; only confirmed holders are asked.
- **Board** (`capita_keyshare_service::board`): one holder's service hosts it (`board = true`) and opens it only for a plan that holder signed – the session and the three deadlines. Every post is checked (a deal signed by a dealer, a list of complaints – also an empty one – and a confirmation signed by a holder); a party's first post per round counts, a different second one is refused; a round closes at its deadline by the board's clock, which every view carries, so all read the same posts. Every exclusion rests on a proof, a malformed message or a missed deadline – never on a count of complaints – and the dealers of a key are fixed in its record. The board can withhold posts, not forge them; showing holders different posts gives them different records, and with `t` more than half of `n` (3 of 5) at most one record reaches `t` confirmations; the ceremony names holders that confirmed another record.
- **The ceremony in practice** (`capita-keyshare`): each holder makes its seed and its public entry (`seed`, `public`); the session and the plan list them (`session`, `plan`); every party runs `ceremony` during the first round and gets its share and the record. Shares and seeds are written once, mode 600, and refused when others may read them. `services/keyshare/README.md`.
- **Handing on** (`Session::from`): the confirmed holders of a key deal their shares to new holders (other people, other `t` of `n`); the key, and so every person key, stays. The same step hands the alpha's one secret (ADR 0013 way a) to the holders: same person keys (test vector `alpha-handed-on.json`); the old secret file is then destroyed (operator step, `alpha-roles.md`). A fresh key with rebinding (ADR 0013 "New secret") is the clean alternative; on the test chain either works.
- **Asking** (`capita_keyshare::eval`): the identity service blinds its input as RFC 9497 says and sends one signed ask to the holders; each answers its share times the blinded point with a proof (Chaum–Pedersen against its public share). The service checks every proof, leaves out and logs the holders whose answers fail, and combines `t` good answers with Lagrange weights. The result is RFC 9497's OPRF output: the same as one service holding the secret (`LocalKey`) – RFC 9497's own test vector is reproduced by 3 of 5 holders.
- **The holders' gate**: only identity services on the holder's list (their Ed25519 keys), each `keyshare.per_client_per_day` inputs a day; asks more than five minutes off the holder's clock, replays and unknown keys are refused. A client that tests names is slowed down and seen at every holder. The identity service uses the holders with `[keys.shared]` (the record, its client seed); the record must be what the rules say (`keyshare.threshold` of `keyshare.holders`) or the service does not start. What travels is blinded or proven: HTTPS keeps holders reachable and private from onlookers, not the secret.
- **Who learns what:** a holder sees blinded points only – never a name or birth date – and holds a share, never the secret. The identity service sees name and birth date during the check (as before, ADR 0013 "the service forgets") and never the secret. `t` holders together could rebuild the secret: that is the bound of trust, as for the trustees of ADR 0035.
- Known limit of any joint-Feldman key (Gennaro et al., 1999): a cheater who sees the other deals first can decide whether its own counts, and so bias the key slightly. It learns nothing; for a pseudorandom function this is harmless.

### 7. Rule values (ADR 0034)
| value | default | meaning |
|---|---|---|
| `ondevice.policy` | `phone` | where the face check runs: `phone` (this ADR) or `server` (ADR 0017) |
| `ondevice.same_person` | 36.3 % | likeness (cosine) from which the face is the document's (SFace's published value) |
| `ondevice.moves` | 2 | head movements per challenge |
| `ondevice.blink` | true | one "close your eyes" step per challenge |
| `ondevice.blink_share` | 60 % | eyes count as closed below this share of the person's open-eye height |
| `ondevice.passive` | `depth` | passive check: `depth` (nose parallax) or `off` |
| `ondevice.depth_min` | 4 % | least nose parallax, in eye distances |
| `ondevice.tries` | 3 | challenges per session before the app offers Didit |
| `ondevice.spot_check_one_in` | 50 | one in this many on-device verifications gets a Didit spot check; 0 = off |
| `keyshare.holders` | 5 | share holders of the person key's secret |
| `keyshare.threshold` | 3 | holders needed |
| `keyshare.per_client_per_day` | 2 000 | inputs a holder answers one identity service per day |

### Trust after this ADR
What an attacker needs to verify one face with another person's document: a phone that passes ADR 0024 running a changed app – a leaked attestation key of a phone maker, or the app's signing key. Note ADR 0024: **the alpha's signing key is public**, so on-device results mean something only once the release key exists and the development key is off the service's list – owner step before real money, unchanged. Code injected into the app's web part would let a person sign their own result: the app shows no member content as HTML (Offene Frage: a content security policy for the app as a second wall – task, not built here). A screen or mask held before a genuine camera meets the challenge, the blink and the depth check, and the spot checks.

## Consequences
+ No photo and no face print on any server in the default path: the central processing of biometric data (GDPR Art. 9) is gone from the identity service. Vermutung (Claude, ungeprüft): the legal duty shrinks accordingly; legal check P04.3.
+ No face model on any server: the identity service needs only signature checks; the smallest server suffices (rule 43).
+ No single node can compute a person key or test names; the secret survives the loss of `n − t` holders and is never in one place after the hand-over.
+ Same check on phone and server: one code, one set of tests; the switch back is a rule value.
− Trust moves to the phone: attestation, the app's integrity, the phone maker's keys (as ADR 0024).
− The first verification downloads about 37 MB of models; the module adds about 11.6 MB to the app.
− Vermutung (Claude, ungeprüft): a check takes seconds on a mid-range phone (WebAssembly, no GPU); to measure.
− Vermutung (Claude, ungeprüft): blink height, depth and the 4 % / 60 % values are geometry and tests on drawings, not measured on people; the rate of honest people asked to try again must be measured with real people before go-live (P04.3 and a helper test).
− Five always-on share holders are needed (rule 43: community nodes; alpha: owner); an identity service is down while fewer than `t` answer.
− JPEG 2000 chip photos are decoded on the phone by `hayro-jpeg2000` (pure Rust), on the server fallback still by OpenJPEG; the two may differ by rounding. Offene Frage: one decoder on both.

## Try it
```sh
cargo test -p capita-keyshare -p capita-keyshare-service   # DKG, blame, handing on, RFC 9497 through 3 of 5; board, ceremony, holders over HTTP
cargo test -p capita-issuer --test ondevice --test service # on-device path end to end; the shared person key
services/face/fetch-models.sh models && CAPITA_FACE_MODELS=models cargo test --release -p capita-face
app/scripts/build-face-wasm.sh && node --test app/tests/ondevice.test.mjs
```
