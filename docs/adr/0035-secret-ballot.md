# ADR 0035 – Secret ballot: anonymous census, encrypted count, trustees (stage 2, test chains)

Status: stage 2 built: non-binding polls on the test chains, test keys only (`crates/capita-ballot`, `pallets/ballot`, `runtime/src/ballot.rs`, `app/features/voting/`, `tools/ballot-trustee`). Stage 3 (binding votes) open, with the conditions below. The design follows the project's voting concept (`P04.7_technical-building-details/voting-secret-ballot.md`, Claude's proposal of 2026-11-16: the DAVINCI design, built natively on the Capita chain). The owner has not yet answered the concept's questions. Under full automation, Claude's defaults are built and each one is marked `Offene Frage` below. Built to the modular build rule ([ADR 0034](0034-modular-build.md)).

## Context
Rule 22 (glassroots) wants votes in which nobody learns who voted what: not the authority, not the identity service, not the node operators. The concept lists seven needs: eligible (verified persons only, one vote each), secret, verifiable, free (resists buying and coercion), lasting (unlinkable in 30 years), simple (rule 16), and the data stays with the member (rule 24). It compares the candidates: Substrate referenda (public votes), Belenios (a credential authority can link persons to ballots, and it needs its own server), ElectionGuard, MACI/Semaphore (a coordinator who sees everything) and Vocdoni's DAVINCI. Only DAVINCI meets all seven needs on paper. Its network is a rollup on Ethereum, so the concept takes the design and builds it on our chain. Its own cryptography is never invented here: only reviewed parts are put together.

Stage 2 of the concept: secret polls on the test chain, without legal force. Census, voting secret in the app, key generation by trustees, ballot proof checked by the runtime, encrypted count with proofs, re-encryption by block authors, screens.

## Decision
### Cryptography (`crates/capita-ballot`, `no_std`)
- **Choices:** exponential ElGamal on Ristretto255 (`curve25519-dalek`), one ciphertext per option. Each option carries a disjunctive (CDS) proof that it encrypts 0 or 1, and the sum carries a range proof that it lies between the poll's `min` and `max`. All proofs are Fiat–Shamir over `merlin` transcripts that hold the chain, the poll and the nullifier.
- **Census:** at sign-up the phone makes a voting secret and sends only its fingerprint (a Poseidon hash on BN254) to the chain. The fingerprints of all verified persons form a Merkle tree of depth `voting.census_depth`.
- **Membership:** a Groth16 proof (arkworks 0.5, BN254) says "my fingerprint is a leaf of this root, and this is my one nullifier for this poll" without saying which leaf. The ballot's digest is a public input, so the proof cannot be moved to another ballot. Depth 20 gives 5 577 constraints, a 1.16 MB proving key, about 0.4 s to prove and 2.8 ms to verify (native, measured locally).
- **Trustees:** Pedersen distributed key generation. Each trustee deals a polynomial of degree `threshold − 1`, publishes its commitments with a Schnorr proof, and seals each other trustee's share in a box (Ristretto Diffie–Hellman + ChaCha20-Poly1305). The election key is the sum of the first commitments. No one ever holds the whole secret.
- **Count:** the chain adds the ciphertexts. `threshold` trustees each decrypt only the sum, with a DLEQ proof against their public share. The chain combines them (Lagrange) and checks the claimed counts. Single ballots are never decrypted.
- **Re-encryption:** each block's author re-encrypts up to `voting.reencrypt_per_block` stored ballots, fresh ones first, with a proof. The voter's own randomness stops being a receipt, and nobody can see which ballot a re-vote replaced.
- **Swappable parts (ADR 0034 point 2):** the trait `MembershipProof`, implemented by `"groth16-bn254-poseidon"`, and the trait `CountMethod`, implemented by `"homomorphic-elgamal"`. The rule file names them (`voting.proof_system`, `voting.count_method`), and `runtime/src/ballot.rs` refuses to compile if a name and the wired implementation differ.

### Rule values (`voting.*` in `rules/alpha.toml`, `dev-fast.toml`)
There are 14 values: `proof_system`, `count_method`, `census_depth` 20, `trustees` 5, `threshold` 3, `max_options` 8, `min_duration` 1 day, `max_duration` 90 days, `count_window` 14 days, `max_revotes` 10, `ballots_per_block` 10, `reencrypt_per_block` 8, `max_text` 1000 bytes, `send_delay` 10 minutes. `capita-rulefile` reads and checks them, and `capita-rules` compiles them as `VOTING_*`. Only the voting modules read them.

### Chain (`pallet-capita-ballot`, index 26, `spec_version` 10)
- `register(commitment)`: a verified person (the trait `Persons`, which the runtime answers from `pallet-capita`'s `person_of`) puts its fingerprint into the census. One leaf per person: a new one (for example on a new phone) empties the old one. The tree is kept as pages of leaves plus the nodes of each path.
- `open_council(trustees)` (root on the test chains), then each trustee calls `join(box key, proof)`, `deal(deal)` and `check(ok)`. When every trustee has found its shares good, the election key stands. One `check(false)` stops the council for good.
- `create_poll` (root) fixes the question, options, `min`/`max`, the opening and closing times, the census root and size, and the election key at the opening (rule 22: never retroactive).
- `cast(poll, ballot)`: a transaction without signer. `ValidateUnsigned` checks every proof before the pool takes it. Block builders take at most `voting.ballots_per_block` ballots. The same nullifier again replaces the old ballot (round + 1, at most `voting.max_revotes`), and the tally is updated while encrypted.
- `reencrypt`: an inherent whose seed the node puts in (`ReencryptionSeed`, `node/src/service.rs`). The runtime checks each proof.
- `decrypt(poll, partials, counts)`: a trustee's decryption of the closed poll's sum, within `voting.count_window`. Once `threshold` decryptions are in and the counts match, the result is published.
- The genesis block holds the test verifying key (`crates/capita-ballot/keys/census-20.vk`).

### App (`app/features/voting/`, the first feature module of ADR 0034 point 5)
- A manifest (`index.js`) listed in `app/features/list.js`. It uses only core services (`store`, `device.read`, `device.submitBare` …) and its stored keys start with `voting.`.
- Rust compiled to WebAssembly (`ballot.wasm` from `crates/capita-ballot-wasm`, a JSON interface) makes the secret, the fingerprint and the ballot with its proofs. `app/scripts/build-ballot-wasm.sh` builds the same bytes on every machine with the same compiler. CI rebuilds it and fails if the shipped file differs.
- The ballot is sent after a random wait of up to `voting.send_delay`. The screen says at once that the vote is in. No ids on screen (rule 16).

### Trustee tool (`tools/ballot-trustee`, `capita-trustee`)
- `join`, `deal`, `check` and `count` read the chain over JSON-RPC. They keep the trustee's box secret and share in its folder (one file per council, readable by the owner only) and print the call data. The trustee submits that from its own account (polkadot.js Apps: Developer → Extrinsics → Decode). The tool never holds the account key.
- Tested against the bytes the runtime writes (`app/features/voting/vectors.json`) and through a whole council kept in memory: join, deal, check, a complaint, count.

### The owner's questions: Claude's defaults
- `Offene Frage` 1 – open or secret, per kind of vote. Default: secret for elections of persons, Capita rule votes and political opinion votes; open only for votes of office holders in their office. Stage 2 builds only secret polls. Open votes are the concept's stage 1 (not built).
- `Offene Frage` 2 – re-voting. Default: yes, the last ballot counts (`voting.max_revotes` = 10; 0 turns it off). This is the main answer to buying and coercion.
- `Offene Frage` 3 – hide whether someone voted. Default: yes. Ballots have no signer and no account; the chain shows only the number of voters.
- `Offene Frage` 4 – trustees. Stage 2 uses test keys only. The five real trustees (none of them the authority) are not chosen.
- `Offene Frage` 5 – Belenios for the association. Not built here: a hosted instance needs no code.
- DAVINCI is used for its design only. Its code (Go, gnark circuits for an Ethereum rollup) is not reused: it is another language and proof system, and it is made for a sequencer we do not have. Our parts come from arkworks, dalek, merlin and RustCrypto.

### Limits of stage 2 (why the polls bind nobody)
- **The Groth16 keys come from a single-party test setup.** Whoever ran it could forge membership proofs. Real keys need a multi-party ceremony.
- **A re-vote is visible as one:** the same nullifier shows that some ballot was replaced (not whose, not what).
- **IP address and time:** no Tor or mixnet. The random wait only blurs the time.
- **The census is public:** a leaf is registered by a signed call, so the link between leaf and person is public. Secrecy rests on the zero-knowledge proof alone.
- **The voting secret sits in the app's storage** (`localStorage`). It is not under the lost-key safety of rule 15. A lost phone means registering again (the old leaf is emptied).
- **Trustee accounts must be verified persons:** signed calls need free quota (ADR 0029).
- **A complaint is only a veto:** one bad share stops the council. No step finds out who cheated, so a new council is needed.
- **Weights are estimates, not benchmarks.** Root opens councils and polls.
- **Two documents are two persons** until face dedup (rule 33) is built.

### Stage 3 – binding votes (open)
Conditions: an outside audit (cryptography and code), a multi-party setup ceremony for the proving keys, at least 3 independent trustees (`Offene Frage` 4), face dedup (rule 33), benchmarked weights, the voting secret under the lost-key safety, a blame step for complaints, and a choice of who may open polls (governance instead of root). Tor or a mixnet is optional.

## Consequences
+ Polls on the test chains are secret from everybody, including the authority and the identity service. Anyone can recount them from the chain, and a voter can quietly change a ballot that was bought or forced.
+ Each part can be swapped by name in the rule file. Every number is in `voting.*`. The pallet, the app feature and the trustee tool each have one door.
− The app carries a 0.55 MB WebAssembly module and a 1.16 MB proving key (loaded only by the voting feature).
− Trustees need the command-line tool and polkadot.js. No screen for them yet.
− No binding vote before stage 3.
