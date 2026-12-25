#!/usr/bin/env python3
"""Weights measured on a faster computer, as the reference machine would have
measured them (docs/adr/0082-chain-in-operation.md).

  scripts/scale-weights.py NEW OLD OUT --by 3 [--versions present renew …]

NEW   the file scripts/benchmark-pallet.sh wrote on this computer
OLD   the file it replaces ("-": none): no call claims less than before –
      time, reads, writes, proof size –, for a benchmark need not meet every
      case, and the old time may come from the reference machine
--by  how much slower the reference machine is: compare calls whose code did
      not change since they were measured there, and take the slowest
--versions  calls measured with one version of the rules in force, which meet
      an account that slept across 16: 15 more reads, 320 µs more. A call
      named twice brings two such accounts.
"""
import argparse
import re
import sys
from collections import Counter
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
parser.add_argument("new")
parser.add_argument("old")
parser.add_argument("out")
parser.add_argument("--by", type=float, required=True)
parser.add_argument("--versions", nargs="*", default=[])
args = parser.parse_args()

FN = re.compile(r"^\tfn (\w+)\(.*\{$")
PARTS = re.compile(r"Weight::from_parts\((\d[\d_]*), (\d[\d_]*)\)")
FIXED = re.compile(r"\.(reads|writes)\((\d+)_u64\)\)$")
EACH = re.compile(r"\.(reads|writes)\(\((\d+)_u64\)\.saturating_mul\((\w+)\.into\(\)\)\)\)$")
PER = re.compile(r"\.saturating_mul\((\w+)\.into\(\)\)")


def number(text):
    return int(text.replace("_", ""))


def claims(path):
    """What each call claims: {call: {(what, parameter or None): number}}."""
    found, call = {}, None
    for line in Path(path).read_text().splitlines():
        if m := FN.match(line):
            call = m[1]
            # A file holds every call twice (two databases), with the same numbers.
            found[call] = Counter()
        elif call:
            per = (PER.search(line) or [None, None])[1]
            if m := PARTS.search(line):
                found[call]["time", per] += number(m[1])
                found[call]["proof", per] += number(m[2])
            elif m := EACH.search(line):
                found[call][m[1], m[3]] += int(m[2])
            elif m := FIXED.search(line):
                found[call][m[1], None] += int(m[2])
    return found


measured = claims(args.new)
before = claims(args.old) if args.old != "-" else {}
sleepers = Counter(args.versions)
if unknown := set(sleepers) - set(measured):
    sys.exit(f"no such call: {', '.join(sorted(unknown))}")


def scaled(call):
    """What each call shall claim."""
    claim = Counter()
    for (what, per), value in measured[call].items():
        claim[what, per] = round(value * args.by) if what == "time" else value
    claim["time", None] += sleepers[call] * 320_000_000
    claim["reads", None] += sleepers[call] * 15
    for key, value in before.get(call, {}).items():
        if value > claim[key]:
            print(f"{call}: {' per '.join(filter(None, key))} stays {value:_} (measured: {claim[key]:_})")
            claim[key] = value
    return claim


out, call, claim, written = [], None, Counter(), set()


def finish():
    """Everything a call shall claim has found its line."""
    if call and (missing := {key for key, value in claim.items() if value} - written):
        sys.exit(f"{call}: no line for {missing}; add it by hand to {args.new}")


for line in Path(args.new).read_text().splitlines():
    if m := FN.match(line):
        finish()
        call, claim, written = m[1], scaled(m[1]), set()
    elif call:
        per = (PER.search(line) or [None, None])[1]

        def parts(_):
            # The first line of a kind carries the whole, the next ones none.
            time, proof = (0 if (k, per) in written else claim[k, per] for k in ("time", "proof"))
            written.update({("time", per), ("proof", per)})
            return f"Weight::from_parts({time:_}, {proof:_})"

        if PARTS.search(line):
            line = PARTS.sub(parts, line)
        elif m := EACH.search(line):
            written.add((m[1], m[3]))
            line = line.replace(f"({m[2]}_u64)", f"({claim[m[1], m[3]]}_u64)")
        elif m := FIXED.search(line):
            written.add((m[1], None))
            line = line.replace(f"({m[2]}_u64)", f"({claim[m[1], None]}_u64)")
    out.append(line.replace(" (the reference machine: docs/adr/0035-secret-ballot.md)", ""))
    if line.startswith("//! WASM-EXECUTION"):
        out.append(f"//! Then `scripts/scale-weights.py`: times {args.by:g} for the reference machine (ADR 0082).")
finish()
Path(args.out).write_text("\n".join(out) + "\n")
