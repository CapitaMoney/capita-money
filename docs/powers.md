# Powers: what still hangs on one key or one place

Rule 43: the community shall be able to run everything without the founder. This is the list of what somebody can do alone today, how far it reaches, and what is built so that several people do it together. A test (`every_power_of_root_is_on_the_list`) fails when a power that is set up in `runtime/src/configs.rs` is missing here; powers built into other parts are listed by hand.

**State:** everything below is built and switched off. Who holds which key, and how many must agree, is a decision of the community, not of the code.

## 1. The master key of the chain (sudo)

One key, on the test chains the public one of "Alice". It can do everything on the chain, above all bring a new program for it.

**Built:** a circle of holders takes its place ([ADR 0101](adr/0101-holders.md)). Each has a key of their own; so many must agree; then everybody has 7 days to see what comes. Each step below then needs them together.

| Part | Power | What it does |
|---|---|---|
| the chain itself | `authorize_upgrade`, `set_code`, `set_storage` | a new program; changes any entry. The widest power of all |
| `pallet_capita_holders` | `appoint`, `hand_over` | names a (new) circle; takes the one key away for good |
| `pallet_capita_versions` | `forget` | takes back the number of the newest version; who names it signs versions (part 4) |
| `pallet_capita_writers` | `AuthorityOrigin` | lets somebody write blocks again who was barred, or bars them |
| `pallet_capita` | `GovernanceOrigin` | puts a new version of the money rules into force, announced ahead |
| `pallet_capita` | `IdentityOrigin` | attests a person, freezes, reopens or closes an account |
| `pallet_capita` | `PurchaseOrigin` | mints Capita after a payment in euros |
| `pallet_capita` | `CreditOrigin` | grants a credit line |
| `pallet_capita` | `MarketOrigin` | records a sale by hand |
| `pallet_capita_credential` | `RegistryOrigin` | lists identity services and their keys, takes them off |
| `pallet_capita_credential` | `BoardOrigin` | decides disputes about moved accounts |
| `pallet_capita_family` | `AccreditorOrigin` | accredits helpers who bring people through the verification, takes it back; bars somebody who gave their word falsely (`bar`, [ADR 0195](adr/0195-card-with-pin.md)) |
| `pallet_capita_door` | `RegistryOrigin` | lists euro doors and their limits |
| `pallet_capita_keys` | `PolicyOrigin` | says which kinds of keys and attestations count |
| `pallet_capita_ballot` | `PollOrigin` | opens votes and lists their trustees |
| `pallet_capita_petition` | `Authority` | answers petitions: report on law and research, words of the proposal; takes unlawful words down (off, `petition.on`) |
| `pallet_capita_market` | `DeciderOrigin` | decides about held money of a disputed sale |
| `pallet_capita_deciders` | `AuthorityOrigin` | names the board that decides quarrels (ADR 0191; off) |
| `pallet_capita_works` | `DeciderOrigin` | decides about a work claimed by two people, reported by a finder or objected to later (ADR 0192) |
| `pallet_capita_works` | `RegistryOrigin` | lists the services that check works |

Built into the parts taken from others, all only for the master key or the circle: `sudo.*` (make another master key, act as any account – **no plan of the circle can hold these**; `remove_key` before a circle is in office leaves nobody in charge), `system.set_code_without_checks`, `authorize_upgrade_without_checks`, `kill_storage`, `kill_prefix`, `set_heap_pages`, `grandpa.note_stalled`, `updates.*` (repairs of an update that converts records over many blocks, [ADR 0170](adr/0170-updates-over-many-blocks.md)), `identity.prune_item_identities_names`, `identity.fix_sufficients` (repairs of the register of persons). As long as the master key exists, it can accept and agree in the name of others. Only `hand_over` ends that.

Everyday decisions (disputes, accounts, credit) are too many for a circle with a week's notice. They go to bodies of their own later (stewards, board); what the circle keeps is naming them.

## 2. Keys of services

Each is one key on one computer. The chain lists several services of a kind side by side, so one can fail or be struck off without the others.

| Key | Whoever has it can | How far | Together? |
|---|---|---|---|
| identity service, signing key | attest people who do not exist | until the service is struck off the list; its claims then stop counting | several services: yes, listed side by side. One claim by several services: not built |
| secret behind the person keys | find out whether a known person is a member; make a person count twice | everybody | **built:** shared among holders, 3 of 5 (ADR 0038) |
| euro door, signing key | mint Capita without a payment | closed today (`door.open`); once open: any number of payments of up to 100 euros each, until the door is struck off the list. A limit per day: not built | several doors; a second signature per voucher: not built |
| copyright check, signing key | block a work, or let a copy pass | a decision of a person overrides it | several services |
| trustees of a vote and of a jury's answers | see how somebody voted or answered, only if enough of them join | one vote, one case | **built:** k of n (ADR 0035, [0196](adr/0196-way-to-the-deciders.md)) |
| setup of the secret vote, made by one person | forge “I am a member” and vote more than once | every vote with this setup | a joint ceremony with many people is needed before real votes (ADR 0035): not built |
| store of faces (off) | read the faces kept to find doubles | one service | no; off until the law is clear |
| the desk of a board member or of somebody drawn (off, `deciders.on`, [ADR 0196](adr/0196-way-to-the-deciders.md)) | read what both sides of a case wrote, and on the board every report | the cases and reports sealed to this desk while they are open; it decides nothing – answers need the account's key | no; a new desk takes its place, and it goes when the account moves |
| a helper's phone, while it reads somebody's card (off, `card.on`, [ADR 0195](adr/0195-card-with-pin.md)) | show one amount and have another signed; learn the PIN | that card, while it lies there; at most `card.daily_limit` (20.00) a day; the chain names the phone's account for good | no; the helper's role ends after a year or at once |
| a helper and two others who know somebody (off, `vouching.on`) | bring in a person without a document who does not exist or has an account | needs a living face that looks like no member's; at most 10 people a year per voucher, and the years above 18 wait for a document | **built:** three people and the identity service |

## 3. Blocks and entry points

Writing blocks is open to every verified person with a computer; more than a third of the writers together can halt the chain, two thirds decide which blocks are final. The first entry points (`bootNodes` in the chain's file) are a list anybody can extend; each phone remembers others it has met.

## 4. Texts and programs

| What | One key or place | Built |
|---|---|---|
| texts of the app (help, rules) | a key in `content.publishers` | **several must sign** (`content.needed`, [ADR 0102](adr/0102-signed-by-several.md)); one is enough until it is raised |
| hosting packages and the chain's program | the hash on the project's page | **a list signed by several people who each built it themselves** (`release.signers`, `release.needed`, ADR 0102); empty until somebody is named. The same people name the newest number on the chain, so that a place holding a version back is found out ([ADR 0172](adr/0172-newest-version-on-the-chain.md)) |
| Android app | one signing key (the one in the code is public, for tests only) | Android knows one key per app. Several people can build the same app and compare; splitting the key itself needs a ceremony with special programs: not built |
| iPhone app | the account of one legal person at Apple | cannot be shared; Apple decides. The web app runs without it |
| web app | whoever controls the web space and the domain | **partly:** every host can serve the app's texts, not yet the app itself. An installed app checks nobody's signature on its own program: not built |

## 5. Names and accounts outside

These belong to one legal person or one login; no program changes that.

| Place | What hangs on it | What helps |
|---|---|---|
| the domain | where the web app, the front desk and the relays are found | a second domain held by somebody else; relays and hosts are lists |
| the GitHub organisation | the code, its checks, the packages | the code is public and can be copied anywhere; the signatures of section 4 count wherever a package lies. At least two owners |
| Didit account, Taler merchant, bank account | the backup check; euro payments | a legal owner each: Verein, cooperative |
| push messages (Google, Apple) | waking a sleeping phone | works without, slower |

## Turning it on

1. Each holder: `capita-holder key my.key`, hands the printed public half to the others in person.
2. The master key appoints them: `holders.appoint(people, needed)`. Each compares the keys shown with those handed over in person, then `capita-holder accept my.key`; until everybody has, nothing changes.
3. The circle tries itself out: one proposes something harmless, others agree, somebody runs it.
4. `holders.hand_over()` – the master key is gone. From here on there is no way back but the circle's own.
5. Signers of versions and texts: their public keys into `release.signers` and `content.publishers`, then raise `content.needed`.

**What can go wrong:** if more keys are lost than may be missing (with 3 of 5: three), nobody can change the chain any more; it runs on as it is. If as many holders as are needed act together against the others, they can do everything after the notice; the notice is there so that everybody sees it, and whoever does not want the new program can stop their node; a node that runs, runs the program of the chain. All holders together need no notice.
