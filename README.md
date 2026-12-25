# Capita Money

**An interest-free per-capita currency and universal basic income.**
Every verified person receives Capita continuously, at the same rate, worldwide.

Website: [capitamoney.com](https://capitamoney.com)

## Status
Rules as code with tests (M1): `capita-core`. The same rules inside a Substrate pallet (M2): `pallet-capita`. A local test chain around it (M2): `capita-runtime` and `capita-node`, with Duniter's identity and membership pallets, without its web of trust. Identity (M3): trusted identity services sign short claims about the holders of accounts; `capita-credential` checks them, `pallet-capita-credential` keeps the list of services and the claims on chain. Lost key (M3b): a person verifies again and the account moves to the new key. Person key (M3b): `capita-person-key` – one identifier per person, without personal data. Identity service (M3b): `capita-issuer` checks a person and signs the claim. Euro door: GNU Taler takes euros, the chain mints bought Capita (`capita-door`, `pallet-capita-door`, `services/door`). Face check (1c): `capita-face` – selfie against the document photo, with a liveness challenge. Sold digital goods: `capita-goods` – the sanction ladder for leaked copies and stolen works, the work registry; `capita-marks` – personal copies of EPUB and PDF with a hidden mark, the mark reader, fingerprints ([ADR 0019](docs/adr/0019-sold-digital-goods.md)). Next: a check of identity documents, the app. Rules are being finalized in parallel: every rule value stands in one file, [`rules/alpha.toml`](rules/alpha.toml), with its status – decided, default or example.

## Layout
- [`docs/rule-set.md`](docs/rule-set.md) – the rules in short (2 pages); [`docs/rule-check.md`](docs/rule-check.md) – what they do at 100, 1 000 and 100 000 members; [`docs/payout-ladder-values.md`](docs/payout-ladder-values.md) – which numbers keep the payout ladder calm, from simulated economies
- [`docs/architecture.md`](docs/architecture.md) – components, data flows, trust boundaries, threat model
- [`docs/adr/`](docs/adr/) – design decisions
- [`docs/upstream-mapping.md`](docs/upstream-mapping.md) – what is reused from which project
- [`rules/`](rules) – the rules as values: `alpha.toml` (the rules), `dev-fast.toml` (fast numbers for developers), `app.toml` (how the app is laid out; no money rules, not read by the ledger)
- [`crates/capita-core`](crates/capita-core) – the rules library (Rust, `no_std`)
- [`crates/capita-credential`](crates/capita-credential) – claims of identity services: format, signed bytes, check (Rust, `no_std`)
- [`crates/capita-person-key`](crates/capita-person-key) – the person key: canonical form of checked data, keyed function (Rust, `no_std`)
- [`services/issuer`](services/issuer) – the identity service: checks a person, signs the claim, forgets the data
- [`services/desk`](services/desk) – its front desk on ordinary webspace (PHP): checks wait there, sealed, while the identity service is off ([ADR 0056](docs/adr/0056-front-desk.md))
- [`crates/capita-http`](crates/capita-http) – the HTTP server of the door, the identity service and the share holders: a slow or silent caller holds no thread of theirs ([ADR 0040](docs/adr/0040-http-server.md))
- [`crates/capita-door`](crates/capita-door) – the euro door: vouchers and tickets, signed bytes, check (Rust, `no_std`)
- [`crates/capita-goods`](crates/capita-goods) – sold digital goods: sanction ladder, compensation, work registry, text print (Rust, `no_std`)
- [`crates/capita-prints`](crates/capita-prints) – what is left of a file to find it again: prints of texts, pictures and sounds
- [`crates/capita-books`](crates/capita-books) – many single files (text, Markdown, HTML, DOCX, ODT, PDF, pictures) become one book: EPUB to read, PDF to print; the program for the seller's computer is [`tools/book`](tools/book) ([ADR 0140](docs/adr/0140-reading-formats.md))
- [`crates/capita-formats`](crates/capita-formats) – goods of all other kinds made ready: sound, pictures, patterns and sheet music in true size, 3D prints, letters and tables, films; the program for the seller's computer is [`tools/formats`](tools/formats) ([ADR 0160](docs/adr/0160-formats-of-goods.md))
- [`crates/capita-goods-wasm`](crates/capita-goods-wasm) – making goods ready and the safety check inside the app: a seller puts many files on sale in one go ([ADR 0151](docs/adr/0151-upload-tool.md))
- [`crates/capita-safe`](crates/capita-safe) – takes files of strangers apart and leaves out what they do not need: no macros, no scripts, nothing loaded from outside
- [`crates/capita-marks`](crates/capita-marks) – personal copies of EPUB, PDF, text, sound, films with sound and pictures with a hidden mark, the mark reader, how a copy comes to its buyer ([ADR 0163](docs/adr/0163-marks-in-sound-and-pictures.md)), fingerprints; command line `capita-marks`
- [`crates/capita-chat`](crates/capita-chat) – the chat: a tick from the chain for verified people, rooms ([ADR 0110](docs/adr/0110-open-chat.md)), chat certificates signed by the Capita key, one account per person, end-to-end encrypted groups on MLS (OpenMLS), signed forum posts ([ADR 0032](docs/adr/0032-verified-chat.md))
- [`crates/capita-chat-net`](crates/capita-chat-net) – the chat's network: one swappable transport (iroh), devices showing their Capita identity on every connection, sealed letters directly or through mailboxes, forum gossip among members ([ADR 0039](docs/adr/0039-chat-network.md)); large files in checked pieces, given out by hosts, later by devices ([ADR 0130](docs/adr/0130-large-files.md))
- [`services/chat-mailbox`](services/chat-mailbox) – mailbox and forum keeper of the chat: keeps sealed letters for devices that are offline; if its owner wants, offers of the market and large files; test devices `capita-chat-try`
- [`services/chat-relay`](services/chat-relay) – a relay of the chat any member can run (iroh relay with own certificate or Let's Encrypt)
- [`services/works`](services/works) – the copyright check: compares an offered work with every earlier one, signs what it found, keeps no file; can ask AcoustID about new sounds (switched off)
- [`services/door`](services/door) – the euro door service: GNU Taler payment in, voucher or tickets out
- [`services/face`](services/face) – the face check: selfie against document photo, liveness by head movements, keeps nothing
- [`crates/capita-rulefile`](crates/capita-rulefile) – reads and checks a rules file
- [`crates/capita-rules`](crates/capita-rules) – the rules files compiled: what every host is built with (Rust, `no_std`)
- [`pallets/capita`](pallets/capita) – the rules inside a Substrate runtime (FRAME pallet)
- [`pallets/credential`](pallets/credential) – trusted identity services and their claims on chain (FRAME pallet)
- [`pallets/door`](pallets/door) – the euro doors and the vouchers they sign, on chain (FRAME pallet)
- [`pallets/writers`](pallets/writers) – who writes the blocks: verified persons whose node is online, in one-hour shifts beside a few anchor nodes, with a heartbeat ([ADR 0033](docs/adr/0033-layered-node-network.md))
- [`crates/capita-ballot`](crates/capita-ballot) – the secret ballot's cryptography: anonymous census, encrypted choices with proofs, trustees, encrypted count (Rust, `no_std`; [ADR 0035](docs/adr/0035-secret-ballot.md))
- [`pallets/ballot`](pallets/ballot) – secret polls on the test chain: census, trustee councils, ballots without signer, re-encryption, count (FRAME pallet)
- [`tools/ballot-trustee`](tools/ballot-trustee) – the trustee's tool: box key, deal, share check, count; command line `capita-trustee`
- [`runtime`](runtime) – runtime of the test chain: the pallets, Duniter's identity and membership, consensus
- [`node`](node) – node of the test chain
- [`app`](app) – the app, a clickable prototype ([concept](docs/app-concept.md))

## The core
`capita-core` holds every monetary rule and nothing else – no storage, no network, no clock:
- **Payout schedule** ([ADR 0036](docs/adr/0036-payout-schedule.md)): Capita come only out of the uncovered room – paid sales between members of the last 365 days minus every Capita in circulation – so each Capita stays covered by a year of sales. Every day the chain counts the live numbers (distribution baseline, payout ceiling); a birthday pays that day's amount per weighted year of age times the age weight, at most the GNI of the residence country; the first verification pays a welcome gift (seed). Nothing is created until claimed.
- **Swappable formulas** ([ADR 0037](docs/adr/0037-swappable-formulas.md)): the formulas of the payout schedule that are still open (payout per age group, backing measure, distribution, release rate) each sit behind one trait with named versions; the rules file picks one (`issuance.<formula>.policy`), the chain switches only with a new `params_version`. [`docs/rule-check-formulas.md`](docs/rule-check-formulas.md) compares all versions on 100, 1 000 and 100 000 members and at several money turnovers (`cargo run --release -p capita-rule-check -- compare`).
- **No debt:** the alpha rules grant no credit line and record no loan; no balance goes below zero. (The core knows interest-free credit lines and loans; the rules file switches them off. The data model has no interest field.)
- **Lost key:** after a new verification an account moves to a new key – person, balance, what was accrued.
- **One way in:** Capita can be bought with ordinary money; there is no function for the way back.
- **Optional:** demurrage (a holding fee) and ripening (delayed availability) – both off by default.
- **Transparency:** public totals are sums over the event record and must equal the ledger.

Every rule is a pure function that returns a plan (new account state, ledger operations, public events); the host applies it. Integer cents, checked arithmetic, no floats, `no_std`.

## The rules file
The core takes every number as a parameter; [`rules/alpha.toml`](rules/alpha.toml) is where the numbers stand ([ADR 0012](docs/adr/0012-rules-file.md)). One small table per rule:
```toml
[issuance.start_grant]
value = "1.00"
status = "decided"        # decided · default · example
source = "diary 5"
note = "One Capita for every new account. It can only pay the account's own verification."
```
To change a rule, change the file and build: the chain starts with it, a wrong value stops the build with the name of the rule. Rules that are behaviour, not numbers, stand in the same file as a register with the code that holds them. The open rules, at a glance:
```
cargo run -p capita-rulefile --example overview -- rules/alpha.toml
```
The tests use fixed numbers of their own, so a change of rules breaks none of them; what must hold for any numbers is tested for every rules file.

## Identity
Who is a person is not decided by the chain and not by a web of trust: identity services check people – an e-mail address, an identity document, a letter to the home address – and sign what they found. `capita-credential` defines that statement and checks it ([ADR 0011](docs/adr/0011-identity-by-credentials.md)):
- **A claim** names an account, a person as a person key, a verification level, optionally a country of residence and the date of birth, and how long it holds. No name, no document. The date of birth is there because Capita come by age ([ADR 0036](docs/adr/0036-payout-schedule.md)).
- **The person key** is a keyed function of what a check established – by default name and date of birth – computed by the identity services ([ADR 0013](docs/adr/0013-person-key.md)). Without their secret nobody can tell whose key it is.
- **A public list** holds the trusted services: a decentralised identifier (DID), keys, and what each may state at most.
- **A claim counts** for one host, one account, once; a later one replaces it; its issuer can take it back.
- **One person, one account:** the rules refuse a second account for the same person key.
- **A lost key:** the person verifies again with a new account and asks for the move (`credential.requestMove`). The move waits – seven days by default – and the old key can stop it; then the old account is closed and everything is on the new one.

### The identity service
[`services/issuer`](services/issuer) is the service that issues claims ([ADR 0014](docs/adr/0014-identity-service.md)). It takes its rules from the rules file and its checks are exchangeable: a test check for test chains, a code by letter through GNU Taler Challenger; a check of identity documents is not built yet. After signing it keeps the person key, the account, the day and the kind of proof – nothing else. A claim holds to the day after a birthday; two people with the same name and birthday are told apart by a question and, if need be, a person of the association ([ADR 0051](docs/adr/0051-verification-table.md)). Children under fourteen are checked by a parent, who leads their account until the child passes its own check ([ADR 0052](docs/adr/0052-children.md)). [`services/issuer/deploy`](services/issuer/deploy) renews the list of the countries' signing certificates every month.
```
cargo test -p capita-issuer
cargo run -p capita-issuer -- services/issuer/issuer.example.toml        # after filling in host and secrets
cargo run -p capita-issuer -- services/issuer/issuer.example.toml key    # the key the chain lists for the service
```

On chain, `pallet-capita-credential` accepts a claim from the account it is made out to and makes that account a member identity (Duniter's pallets, unchanged) with the verification level stated.

## The euro door
Euros → Capita, never back (diary 3). A door takes a payment through GNU Taler and signs; the chain decides ([ADR 0018](docs/adr/0018-euro-door-chain-mints.md)):
- **Bought Capita:** the door signs a voucher – payment, account, amount. Anybody brings it to the chain as a transaction without signer and without fee (`door.redeem`); each payment mints once. Bought Capita is Capita like any other; how much reached an account is recorded out of sight (`capita.backed`).
- **Verifications:** the door signs one ticket per verification (1 € each); an identity service accepts each once. Sponsors buy tickets and pass them on.
- **Limits** come from the rules file: `door.capita_per_euro`, `door.max_payment_eur`, `verification.price_eur`.
```
cargo test -p capita-door -p capita-door-service
cargo test -p capita-safe
cargo test --manifest-path tools/book/Cargo.toml --workspace   # books and files of other kinds: a workspace of its own
cargo test -p capita-goods -p capita-marks -p capita-prints -p capita-works-service -p pallet-capita-works
cargo test -p pallet-capita-door
services/door/demo/run-demo.sh                 # test chain + door + GNU Taler demo money (KUDOS)
MERCHANT=mock services/door/demo/run-demo.sh   # the same without a wallet: orders count as paid
```
Real euros need a Taler exchange for EUR, a merchant instance and a legal owner (P04.3).

## Build and test
Before a push: `scripts/check.sh` runs the Rust steps of CI here (read from `.github/workflows/ci.yml`; `scripts/check.sh core issuer` = only these jobs, `--list` = show them). `git config core.hooksPath .githooks` once per clone: every push then checks the formatting first.
```
# the crates without the Polkadot SDK (default members of the workspace)
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all --check
# the pallets (build the Polkadot SDK, take longer)
cargo test -p pallet-capita -p pallet-capita-credential -p pallet-capita-door
cargo clippy -p pallet-capita -p pallet-capita-credential -p pallet-capita-door --all-targets -- -D warnings
# no_std check on a target without an operating system
rustup target add thumbv7em-none-eabi
cargo build -p capita-core -p capita-credential --all-features --target thumbv7em-none-eabi
```
Tests: [`tests/rules.rs`](crates/capita-core/tests/rules.rs) – worked examples with numbers for every rule; [`tests/properties.rs`](crates/capita-core/tests/properties.rs) – invariants on random inputs (claiming often = claiming once; no balance below its credit line; supply = minted − burnt; no overflow at extreme values).

The pallet decides nothing itself: every call asks the core for a plan and applies it. It adds storage, a ledger with credit lines, block time, the origins that hold authority, and consent for loans ([ADR 0009](docs/adr/0009-chain-host-pallet.md)). Its tests run the rules through a mock runtime and check the invariants on chain state after every call of random histories.

## The test chain
A chain for trying things out on one computer: no fees, one key with all authority (sudo) ([ADR 0010](docs/adr/0010-test-chain.md)). Started with `--dev` it runs on the fast numbers of `rules/dev-fast.toml` (1 cent per minute at level 1); started with `--chain local` on the rules of `rules/alpha.toml`.

Needed: Rust (stable) with the target `wasm32v1-none`, and the Protocol Buffers compiler.
```
rustup target add wasm32v1-none
sudo apt install protobuf-compiler        # Debian, Ubuntu
# tests of the runtime, without the WebAssembly build
SKIP_WASM_BUILD=1 cargo test -p capita-runtime --features try-runtime
# build the node (long the first time) and start a chain that forgets everything on exit
cargo build --release -p capita-node
./target/release/capita-node --dev
```
The node listens on `ws://127.0.0.1:9944`; [Polkadot-JS Apps](https://polkadot.js.org/apps/?rpc=ws://127.0.0.1:9944) can connect to it. Alice holds the sudo key. A first walk:
1. Any key calls `capita.open`.
2. Alice names a service account (`sudo` → `capita.setServiceAccount`); the key calls `capita.payVerification`.
3. The identity service of the test chain signs a claim for the key. Its secret key is public, so anybody can play the service:
   ```
   cargo run -p capita-credential --example issue -- \
       --audience 0x<hash of block 0> --subject 0x<the key, 32 bytes> --level 1
   ```
   In Polkadot-JS Apps: the hash under Developer → RPC calls → `chain.getBlockHash(0)`, the key in hexadecimal under Developer → Utilities → Convert address.
4. The key sends what the tool printed: `credential.present`. It is now a member identity with verification level 1.
5. The key chooses its step (`capita.setTier`) and claims (`capita.claim`).

Root can still attest by hand (`sudo` → `capita.attest`), and keeps the list of identity services (`credential.registerIssuer`, `credential.updateIssuer`) and of euro doors (`door.registerDoor`, `door.updateDoor`). Door 0 of the test chains has a public secret, like the identity service: `services/door/demo/run-demo.sh` runs it.

## Approach
- **Modular:** all monetary rules live in one small Rust library (`capita-core`). The same rules can run on a central ledger or on a peer-to-peer blockchain.
- **Built on existing open source** instead of starting from scratch:
  - [Duniter v2](https://git.duniter.org/nodes/rust/duniter-v2s): Substrate modules for identity and membership, the model of the writer shifts (`authority-members`, ADR 0033), and its maintained fork of the Polkadot SDK. Capita builds from its own copies, [capita-chain-pallets](https://github.com/CapitaMoney/capita-chain-pallets) and [capita-polkadot-sdk](https://github.com/CapitaMoney/capita-polkadot-sdk) ([ADR 0031](docs/adr/0031-own-copies-of-duniter-code.md))
  - [Ğecko](https://git.duniter.org/clients/gecko): mobile wallet (Flutter)
  - [GNU Taler](https://taler.net): privacy-friendly payments and shop integration
  - [Polkadot SDK / Substrate](https://github.com/paritytech/polkadot-sdk): blockchain framework
  - [SpruceID ssi](https://github.com/spruceid/ssi): decentralised identifiers and verifiable credentials, for the identity services that issue claims
- **No interest, no exchange into money:** Capita is meant for people, not for speculation.

## Who built this
- **Blames Bond** – concept, rules, software design
- **Money** – shaken, not stirred
- **Miss Claude "Anthropic" Moneypenny** – paperwork, legal warnings. Licensed to code, not to kill.

## Contributing
Developers are welcome. Open an issue or a discussion to get involved.

## Licence
[GNU Affero General Public License v3.0](LICENSE)
