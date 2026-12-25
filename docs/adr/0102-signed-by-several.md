# ADR 0102 – Versions and texts signed by several people

Status: built 2026-12-23 (task 2.33, technical half). Off: no signers of versions are named; one signature on texts is enough as before.

## Decision
1. **Plain Ed25519 signatures side by side** (`crates/capita-signers`). A text counts when `needed` different trusted keys have signed it. Not one joint signature: everybody sees who signed, people sign on different days, nobody needs a ceremony when somebody joins or leaves.
2. **What is signed is the text as it stands**, with a tag before it that says what kind it is. No signature on one kind passes for another.
3. **Versions:** the build writes `capita-release.json`, the list of files with their hashes. Each signer builds the same commit for themselves; `capita-holder sign --with <the others' list>` refuses if their own files differ. So a signature says "I built this and got the same", not "I trust whoever built it".
4. **A host updates by `capita-host update`:** it asks the places of `release.places`, takes the highest version with `release.needed` signatures of `release.signers`, never an older one. If the package is missing or wrong at one place, the next one with the same version is asked. A place can hold a version back, it cannot make one. Signers, number and places come from the rules of the **installed** version, so a new version cannot appoint its own signers.
5. **Texts of the app** (ADR 0041) count when `content.needed` keys of `content.publishers` have signed. The chat mailbox, the browser and the Rust code count the same way.

| value | start | status |
|---|---|---|
| `release.signers` | nobody | default |
| `release.needed` | 3 | default |
| `release.places` | the project's page | default |
| `content.needed` | 1 | default |

## Limits
- Chat mailboxes from before this change refuse a package of texts with more than one signature. Update all mailboxes first, then add second signatures.
- A host that is offline for long knows only old signers. If all of them have changed meanwhile, it needs a hash by hand once.
- ~~A place that holds a version back is not noticed as long as the other places do the same.~~ The chain carries the newest number since [ADR 0172](0172-newest-version-on-the-chain.md).
- `capita-host update` is started by a person. Updating by itself is a decision of its own: whoever signs could then change all hosts at once.
- The apps of the stores are not covered: their signatures are made by one key each (`docs/powers.md`).

## Offene Frage
- Who signs versions, and whether these are the same people as the holders (ADR 0101). Recommendation: overlapping, not identical, so that neither circle can bring in a program alone.
