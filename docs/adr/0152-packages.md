# ADR 0152 – Packages: works sold together at one price

Status: built 2026-12-25 (task 2.77), engine only. No screen (they come with task 2.56), nothing switched on, the market stays closed. Rules 5, 27, 28, 37. Builds on [ADR 0057](0057-market.md) (purchases), [ADR 0058](0058-registry-of-works.md) (registry), [ADR 0090](0090-market-offers.md) (offers), [ADR 0130](0130-large-files.md) (locked files), [ADR 0151](0151-upload-tool.md) (upload tool). Screens since 2026-12-26: [ADR 0182](0182-market-screens.md).

## Context
Small things at 1, 2, 3 … cents (rule 37) mean one payment each. The owner wants them sold together as well: about 1 Given or about 5 Givens, one payment, the fullest package first as the way in, and every work still to be had alone. The ledger knows one item per purchase, and it asks the registry about that item: is it the seller's, is something open about it, was it taken from them. A package must not become the way around these questions.

## Decision
1. **A package is one more item.** The seller registers it once: new call `works.pack(works)`, 2 to 50 own registered works. Its name is a hash over the seller's first key and the works (`blake2_256("capita/package/v1" ++ seller ++ works in ascending order)`), 32 bytes like the hash of a file. Everything that knows an item goes on as it is: `market.buy`, the purchase on the ledger, complaint, refund, ratings, the letter with the order.
2. **The ledger asks for every work in it, each time.**

   | question | of a package |
   |---|---|
   | may it be sold (at the purchase) | only if every work is registered as this seller's, none is stolen, and nothing is open between the seller and the registry about any of them |
   | was it taken from the seller (before they are paid) | yes, if any work in it was |
   | how long do the earnings wait (rule 28) | as long as those of the newest work in it |

   Nothing of this is stored with the package: a work lost and won back counts as it stands now.
3. **A package is never changed and never removed.** Other works are another package with another name. Open sales ask for it; one that is gone would be an unknown item, and nothing would be asked any more. A seller registers at most `goods.packages` = 500 of them, so that the ledger does not fill up.
4. **One price, one decision.** A complaint is about the whole purchase; the decider's refund, the seller's `give_back` and a taken work all give back the whole price. Which works a buyer means stands in the words of the complaint. Nobody has to say what one song of a package was worth.
5. **When something happens to one work of a package:**

   | what | the package | the works |
   |---|---|---|
   | somebody else turns out to have made it (registry) | cannot be bought any more; sales not paid yet go back whole | the others stay on sale alone |
   | a guard's note takes its offer down (rule 27) | is off the shelf everywhere | the others stay on sale |
   | a guard's note takes the package's own offer down (its title, its picture) | is off the shelf | all stay on sale |
   | the seller takes it off sale, or marks it for older people than the package | ends with the seller's next list | the others stay on sale |
   | sales already paid | stay as they are, as with single works | – |

   A seller sells the rest by making a new package.
6. **On the shelf** a package is an offer of kind „work" with `parts`: the ids of the offers of its works, in the seller's order (offer version 5). It names no file and no sample of its own; those are at its works. The host and every reader take it only if the offers of all its works stand on the same shelf, each with a file, and if it is marked for no younger people than the work for the oldest. (A work without an age mark may be for adults only: a marked package takes it only with the highest mark.) So who sees a package can look at everything in it, and every work can be had alone.
7. **All keys in one sealed answer.** The seller's phone sends the keys of all works or none. It first asks itself whether it has each key, and of the file a buyer can fetch now; then the ledger gets the sale as sent; then the keys go. `keys_of` gives the buyer's phone each key with its work, and `WorkKey::open_work` checks the opened file against the hash the ledger has. A package is not put on sale by a phone that lacks one of the keys.
8. **The app proposes packages** (`app/features/market/packages.js`): the works of one category from the cheapest up, as many as come to about 1 Given, then the next ones; the same for about 5 Givens. At most 15 cents over, else one work fewer; at least four works. With a ladder of 1, 2, 3 … cents that is the owner's table, number by number (tested). The seller may put together anything else and name any price.
9. **Other papers and sizes of one source** (`others` of the upload tool) are works as well: the same file picked once more with `take: n` puts the n-th made file on sale. Then both papers of a pattern go into one package.

## What a screen calls (2.56)
All of it hangs on `engine` of the market feature.

| call | for |
|---|---|
| `engine.suggest()` | proposals: `[{ size, category, works, price }]`, `price` = the works bought alone |
| `engine.pack({ works, title, price, declared, … }, photos)` | registers the package and puts it on the shelf: two confirmations; after a break the same call goes on. On a package that is on sale already it changes what is named and nothing else (one confirmation). `doubt`: ask, then again with `sure: true`; `no-key`: another phone put this work on sale |
| `engine.end(id)` | takes the package off the shelf; its works stay |
| `engine.packagesWith(work)` | before a work is taken off sale or marked for older people: these packages end with it. Say so and ask |
| `engine.inside(found)` | what is in a package somebody looks at, and what the works cost alone |
| `engine.sent(order)` | sends all keys; `no-key`: another phone has one of them |
| `engine.complain(order, words, works)` | `works`: which ones are meant. Say that a refund is for the whole package |
| `engine.upload.add([{ file, take: n }])` | the n-th file made of a source, see `others` |

For opening what was bought (2.82), two things the buyer's phone has to do: look at how large the file is said to be before fetching it (a key names file and size, both written by the seller), and try every answer with keys, not only the newest – a key that has opened its work is kept, or a later bad answer would take it away.

Show the buyer: how many works, each with its sample, and the sum of the single prices beside the price. Do not call it a discount unless it is one.

## Attacks tested
- a package with somebody else's work, with a held one, a stolen one, a work twice, one work, another package, another order of the same works (`pallets/works`);
- a package put on sale without being registered, or with other works than registered; a thing or a service that carries a package's name to get around the registry (`crates/capita-market`);
- a package ordered although the registry took one of its works since: said before anybody pays;
- the picture of a work taken down that lives on as the picture of the package;
- a work stolen after the sale: the money comes back whole, on the real runtime (`runtime/src/tests/market.rs`);
- a taken down work sold on in a package;
- a package marked for younger people than what is in it;
- a hostile seller's shelf with parts that are not there, are things, are packages, name themselves; answers with too few keys, too many, keys of other files (`crates/capita-market/tests/files.rs`);
- everything at random with everything else (`runtime/src/chaos.rs`).

## Measured
Cost claimed against measured (`runtime/src/tests.rs`; measured with real proofs on this project's laptop, times 3 as ADR 0082 asks, 50 works each):

| | claimed | measured |
|---|---|---|
| buying a full package | 3.3 ms | 2.8 ms |
| a block that settles five full packages | 44.6 ms | 18.8 ms |
| registering a full package | 2.9 ms | 2.4 ms |

Asking for 50 works took longer than first claimed (0.15 ms beside the reads, now 1.3 ms). Only market and works were measured again; the other calls did not change.

## What the review found
Two fresh readers, one for ledger, money and keys, one for shelf and app, tried to break it before the merge. On the ledger they found no way to be paid for a work that is not the seller's, and no refund that misses a package. Changed because of them, each with a test:
- **A sale could count as sent although no key could go.** The phone asked only whether it had some key for each work. If one work had been uploaded again on another phone, the ledger had the sale as sent, the buyer could no longer cancel, and no phone had all keys. Now the phone asks for the very files first (`canSend`). The same held for single works.
- **A package was put on sale by a phone without all keys.**
- **The picture of a work taken down stayed** with the hosts if the package showed it too.
- **A work without an age mark counted as one for everybody** when the package's mark was worked out.
- **Changing the price dropped words and pictures** of a package.
- **`sure` was refused by the real module:** the made-up one of the test took any field. It now knows only the fields of the real one.
- **After a restart with stricter rules** a host showed a package whose work was gone.
- **A stolen work in a package was noticed only when the ledger refused the purchase.** The phone asks for all works before.
- Smaller: what would keep a package off the shelf is asked before the registry has it for good; proposals no longer change with the order of equal prices; a file picked again serves all works made of it.

## What this does not do
- **No refund for a part.** One broken song of fourteen gives back all or nothing; the seller can send the song again, or give back everything. A share per work would need prices per work on the ledger.
- **No shares inside a package.** Works of several sellers cannot be sold together, and royalties (rule 7) are not split.
- **A buyer who has one of the works already** pays the same price.
- **Every purchase asks for up to 50 works,** and so does every payment. That is claimed as the cost of every purchase, also of a bicycle: the ledger cannot know before it looks.
- **The ledger shows which works belong together,** and so what a buyer bought. It shows the item of a single purchase, too.
- **Offers of format 4 are not read any more,** nor what phones kept of purchases and own offers in it. Fine with test data; from `market.open` on, a new format has to read the old one.
- **A second phone of the seller made while a guard's note is on a work** does not get that work from the hosts, and so not its packages either; the next list it signs leaves them out. If the note is taken back, `pack` puts them on sale again without registering.
- **Up to 850 KB of the ledger** for a seller who registers 500 full packages, for good. `goods.packages` is the lever.

## Alternatives
- *One order with many items:* a kilobyte more on the ledger for every sale of a package, and another form of purchase for everything that reads one.
- *One purchase per work behind one confirmation:* fourteen payments, fourteen places on the ledger, fourteen complaints; that is what a package is there to avoid.
- *One archive file registered as a work of its own:* the simplest. But the registry would see one new file and nothing of the works in it: a stolen song would be for sale as soon as it lies in an archive.
- *Refund by shares:* needs a price for each work, and invites complaints about one song after the other.
