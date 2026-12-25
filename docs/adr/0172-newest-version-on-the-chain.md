# ADR 0172 – The chain names the newest version

Status: built 2026-12-25 (task 2.89 c), **off**: the rules name nobody who signs versions (`release.signers`). Closes a limit of [ADR 0102](0102-signed-by-several.md).

## Context
Versions of the programs lie at places anybody can run. A place cannot make a version, for the signatures decide. But it can keep quiet about one: a host that asks only such places never hears that a repair is out.

## Decision
1. **`pallet-capita-versions`** (index 41) keeps one entry: the number of the newest version, the hash of its list, and since when it stands there.
2. **The same people, the same act.** Whoever signs the list of a version (`capita-holder sign`) also signs its number together with the hash of the list. Both signatures lie in `capita-release.json`. The two texts carry different tags, so neither passes for the other.
3. **Anybody brings it:** `capita-holder newest <folder>`, once `release.needed` people have signed. No account, no fee, no key. The pool takes only what counts, so strangers cannot flood the chain with it: a number that is not higher, a key the rules do not name or a key twice is refused before a signature is looked at.
4. **Never back.** A lower number, or the same one, is refused. Root can take the entry away (`versions.forget`): a number signed far too high by mistake would otherwise end all naming. The list taken back never counts again, since its signatures stay public and anybody could bring them.
5. **What a host does with it** (`capita-host`, if a node runs on it; read from the last final block):
   - `check` says when a newer version is out than the one installed.
   - `update` says so when no place offers the version the chain names, and what to do then.
   - Of two lists with the same number it takes only the one the chain names.
6. **Nothing is installed because of it.** The signatures on the list still decide, and a person still starts the update.

## Limits
- Never sign two lists with one number, not even for a rebuild. Anybody could choose which of them the chain names, and hosts would refuse the other. A rebuild gets the next number.
- A host without a node of its own learns nothing from it.
- The chain knows who signs from the rules it was built with, a host from the rules it has installed. When the signers change, both need the new version first.
- A version nobody has brought to the chain yet is installed all the same. The entry finds what is held back; it is no second permission.
- The people who sign could name a version and never publish it. Hosts then say „held back", which is true.

## What a screen has to call
The app may show „a newer version is out": storage `Versions.Current` (number `u64`, list 32 bytes, since `u64`, little-endian), compared with the number of its own version.

## Tests
`pallets/versions/src/tests.rs` (too few, twice, strangers, another number or list, signatures of the wrong kind, going back, a list taken back, off), `runtime/src/tests.rs` (`the_newest_version_is_where_the_tools_look_for_it`: the tools' bytes are the chain's), `tools/host/tests/host.rs` (held back, two lists of one number).

## Alternatives
- *The hosts ask each other:* the places a host does not know are the ones that would tell it.
- *The circle of holders (ADR 0101) names the version:* needs a plan and a week's notice for every version, and mixes two circles that should not be the same.
