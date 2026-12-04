# capita-keyshare – share holder of the person key

ADR 0038, section 6. The secret of the person key is shared among `n`
holders (rules: `keyshare.holders`, `keyshare.threshold`; alpha 3 of 5).
No holder has the secret, none learns a name or a birth date (identity
services ask with blinded inputs), and the person keys are the same as with
one service holding the secret.

## A key ceremony

Each holder, on its own machine:

```sh
capita-keyshare seed secrets/holder.seed
capita-keyshare public secrets/holder.seed <index> <its url> > holder-<index>.json
```

`public` prints the holder's signing key: give it to the other holders by
other means (phone, in person). The card itself is signed, so nobody can
change its sealing key on the way – but whoever writes the session could
list a holder of its own instead.

Whoever starts it collects the `holder-*.json`, then:

```sh
capita-keyshare session 3 holder-*.json > session.json                       # a new key
capita-keyshare session 3 holder-*.json --from old-record.json > session.json # the key handed on
capita-keyshare plan session.json <board url> 30 > plan.json                  # three rounds of 30 minutes
```

Every `plan` draws a fresh session id: after a failed try, make a new plan.
Every party compares `plan.json` (its name is printed) and the signing keys
`ceremony` prints with those the holders gave, and runs, during the first
round:

```sh
capita-keyshare ceremony secrets/holder.seed plan.json secrets/holder.share key-record.json --rules rules/alpha.toml [--open] [--old-share secrets/old.share]
```

`--rules`: the session must be what the rules ask for (`keyshare.threshold`
of `keyshare.holders`), or the party does not deal. `--open` on the holder
that hosts the board (`board = true`). Rounds end early when every party
has posted. The record stands with a quorum of confirmations (3 of 5: 4);
a ceremony that ends without one is run again with a new plan.

## From the alpha identity service's secret

The identity service's one secret (`keys.person_key_secret_file`) becomes a
key of one holder, which is handed on to the share holders – same key, same
person keys:

```sh
capita-keyshare seed secrets/mover.seed
capita-keyshare whole secrets/person-key-secret.hex secrets/mover.seed http://identity old-record.json secrets/mover.share
capita-keyshare session 3 holder-*.json --from old-record.json > session.json
# … plan; the mover takes part with --old-share secrets/mover.share
```

Before deleting anything, check the running holders give the same person
keys as the old secret (`ask`, with the identity service's client seed):

```sh
capita-keyshare ask key-record.json secrets/client.seed "any test input" --local secrets/person-key-secret.hex
```

It prints both keys and `the same`, or fails. Afterwards delete the mover's
share and seed and the old secret, on every machine and backup
(`alpha-roles.md`). The same after any handing on: old holders that are not
among the new ones delete their shares (they still fit the old record).

## Run

`capita-keyshare serve keyshare.example.toml`. Identity services list the
holders through `key-record.json` (`[keys.shared]` of the identity service)
and sign their asks with their client seed; each holder lists their public
keys (`capita-keyshare client-key`).
