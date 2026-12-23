#!/usr/bin/env python3
"""Weights measured on a faster computer, as the reference machine would have
measured them (docs/adr/0082-chain-in-operation.md).

  scripts/scale-weights.py NEW OLD OUT --by 2.5 [--versions present renew …]

NEW   the file scripts/benchmark-pallet.sh wrote on this computer
OLD   the file it replaces ("-": none): no call reads or writes less than it
      claimed before, for a benchmark need not meet every case
--by  how much slower the reference machine is: compare calls whose code did
      not change since they were measured there
--versions  calls measured with one version of the rules in force, which meet
      an account that slept across 16: 15 more reads, 250 µs more. A call
      named twice brings two such accounts.
"""
import argparse
import re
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


def number(text):
    return int(text.replace("_", ""))


def fixed(path):
    """What each call claims whatever its parameters: proof size, reads, writes."""
    claims, call = {}, None
    for line in Path(path).read_text().splitlines():
        if m := FN.match(line):
            call = m[1]
            claims.setdefault(call, {"proof": 0, "reads": 0, "writes": 0})
        elif call and "saturating_mul" not in line:
            if m := PARTS.search(line):
                claims[call]["proof"] = number(m[2])
            if m := FIXED.search(line):
                claims[call][m[1]] = int(m[2])
    return claims


before = fixed(args.old) if args.old != "-" else {}
sleepers = Counter(args.versions)
out, call = [], None
for line in Path(args.new).read_text().splitlines():
    if m := FN.match(line):
        call = m[1]
    floor = before.get(call, {})
    each = "saturating_mul" in line

    def parts(m):
        time = round(number(m[1]) * args.by) + (0 if each else sleepers[call] * 250_000_000)
        proof = number(m[2]) if each else max(number(m[2]), floor.get("proof", 0))
        return f"Weight::from_parts({time:_}, {proof:_})"

    def entries(m):
        more = sleepers[call] * 15 if m[1] == "reads" else 0
        return f".{m[1]}({max(int(m[2]) + more, floor.get(m[1], 0))}_u64))"

    line = PARTS.sub(parts, line)
    line = line if each else FIXED.sub(entries, line)
    out.append(line)
    if line.startswith("//! WASM-EXECUTION"):
        out.append(f"//! Then `scripts/scale-weights.py`: times {args.by} for the reference machine (ADR 0082).")
Path(args.out).write_text("\n".join(out) + "\n")
