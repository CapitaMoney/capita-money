# ADR 0045 – Face dedup from the phone's face print: no photo to the server

Status: accepted (2026-12-20). Built: `capita_face::outcome::{print_to_bytes, print_from_bytes}` and the print in `request_digest`; `capita-face-wasm` (`measure` with `print`, `digest` with `print`); the identity service's phone path (`document.rs`, `http.rs` field `print`, `ondevice::FaceRules::dedup`); rule `identity.face_dedup_same_person` (50 %) in place of the configuration value `same_person`; the app (`native/ondevice.js`, `native/verify.js`). Face dedup itself stays off (`identity.face_dedup = false`) until the legal check (P04.3). Task 2.50, owner answer A9 (P04.2 `verification.md` §9).

## Context
- [ADR 0030](0030-face-dedup.md) compares the face print of the chip photo with the prints of everybody of the same date of birth. It took the print from the chip photo on the identity service.
- [ADR 0038](0038-on-device-verification.md) moved the face check onto the checked phone: the chip photo never leaves it. The two did not fit: with dedup on, the rules file refused policy `phone`, so switching dedup on would have sent every photo and every film to the server again.
- Owner A9: when dedup is on, the phone sends only the face print of the chip photo, never the photo; start threshold 50 %, then measure.

## Decision
1. **The phone sends the print, the attested key signs it.** The face module already computes the chip photo's print to compare it with the camera (`Measured::document`). With dedup on (`faceDedup` of `GET /v1/info`), `measure` hands it out (`print: true`) and the request digest covers it:
   `request digest v2 = SHA-256(… ‖ outcome ‖ SHA-256(print))` – the last part only when a print is sent. Every earlier part has a fixed length, so a digest with a print never equals one without, and without a print the digest is the one of ADR 0038 (the shared vector `services/face/tests/vectors/document-v2.json` keeps its digest and gains `print` and `digestWithPrint`). The print travels as 128 IEEE 754 singles, big-endian (512 bytes, field `print` of `POST /v1/document/finish`, base64).
2. **The identity service** checks the print like the outcome: covered by the phone's signature (a print changed or not signed → refused like a changed outcome, 422 `phone`), 512 bytes, every number finite, length 1 ± 0.01 (what the recogniser makes; anything else is refused, 400). Exactly when its rules have dedup on it requires a print (none → 400, the session stays open); with dedup off it refuses one (400): a service that does not do dedup never receives a print. The print then goes the way of ADR 0030 – compared in its birthday group, sealed, kept; a match holds the verification for the board.
3. **The rules file** no longer ties dedup to policy `server`: dedup works on both paths. The server path is unchanged (the service computes the print from DG2 itself).
4. **The threshold is a rule**: `identity.face_dedup_same_person` = 50 % (owner A9; range 10 – 99 %), read by identity services. The configuration value `[checks.document.dedup] same_person` is gone (an old configuration with it no longer loads: test services start afresh).

## Trust
The print is as trustworthy as the likeness the phone reports (ADR 0038, "Trust after this ADR"): it comes from the genuine app on a checked phone, bound to the session's nonce and the chip's DG2 by the same signature. A changed app could send another face's print – and could as well report a false likeness; that needs a leaked attestation key or the app's signing key (the alpha's is public: owner step before real money, unchanged). What the server cannot check: that the print is the print of DG2 – it never sees DG2. On the server path it can; that is the price of keeping the photo on the phone, and the same price ADR 0038 already pays for the face match.

## Consequences
+ With dedup on, no photo and no film reach the identity service: only one face print, which it needed anyway. The on-device check (rule 43) and dedup (rule 33) no longer exclude each other.
+ One code computes the print on phone and server (`capita-face`); prints made on either path compare with each other. Vermutung (Claude, ungeprüft): the JPEG 2000 decoders (phone `hayro-jpeg2000`, server OpenJPEG, ADR 0038) differ by rounding; the print of one photo should still compare far above 50 % – measure.
+ The phone's request without dedup is byte for byte the one before: no app update is needed while dedup stays off.
− The print is biometric data (GDPR Art. 9) as before: consent before the check (the app's consent box, ADR 0030), a legal view (P04.3). Unchanged by this ADR – only where it is computed moves.
− 50 % is a start value, not a measurement. Two ways to measure: `capita-face <models> measure <folder>` on a licensed photo set (owner's choice of set), and – once dedup runs – the board's verdicts: every `different` is a false hold at the current threshold, every `same` a double found. Offene Frage (owner, later): raise or lower after the first board verdicts.
− A service switched between dedup on and off while a person is checking refuses that person's finish once (400); the app asks `GET /v1/info` again when the person starts again.

## Alternatives
- **Dedup forces the server path** (until now): every photo and film to the server when dedup is on – against A9 and rule 43.
- **The service recomputes the print from DG2 sent along**: sends the photo – against A9.
- **Private matching on the phone** (the phone gets the sealed prints of its group and compares itself): the phone would see other people's prints; research level (ADR 0030 "Private matching").
- Second opinions (Work 9) not asked: security code.

## Try it
```sh
cargo test -p capita-face --test vectors
cargo test -p capita-issuer --test ondevice --test dedup
cargo test -p capita-rulefile
app/scripts/build-face-wasm.sh && node --test app/tests/ondevice.test.mjs app/tests/verify.test.mjs
```
