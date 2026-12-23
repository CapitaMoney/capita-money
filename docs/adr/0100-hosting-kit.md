# ADR 0100 – Hosting kit: a member runs a part of the network at home

Status: built 2026-12-23 (task 2.71; build part of 2.34 and 2.36). Nothing is published or deployed yet. Rule 43 (the community runs everything without the founder), rule 31 (nodes at members' homes).

## Context
Node, mailbox, relay, identity service, door, share holder and copyright check existed as programs one had to compile (an hour, for the node), with units and settings for one test computer. A member with an old laptop or a Raspberry Pi could host nothing.

## Decision
1. **One package per processor** (x86-64, arm64, RISC-V) with every service, the rules, the app's texts, the front desk's PHP files and one tool, `capita-host`. `hosting/build.sh` makes it with git and docker only.
2. **The same bytes for everybody.** Compiler image by hash, Debian packages by day of the archive, Rust by version, `Cargo.lock`, one fixed path, times in the package from the commit, one fixed time for what libraries write into programs, no linker numbers. `--fresh` keeps nothing from earlier builds; without it other projects' code is reused, ours is always built again. Whoever does not trust the builder builds again and compares `SHA256SUMS`; the chain's own program (`capita-runtime-….wasm`) lies beside the packages, so that an upgrade can be compared before a vote or a signature.
3. **Built for glibc 2.36** (Debian 12), OpenSSL built in: runs on Debian 12+, Ubuntu 24.04+, Raspberry Pi OS 12+, RockOS.
4. **The tool is a program of ours in Rust**, not a shell script: the same checks on every computer, tests without a computer (`--root <folder>`), no Python or OpenSSL needed on the member's side.
5. **A package counts whole or not at all:** every file by hash, nothing missing, nothing extra; links and ways out of the folder refuse the archive. The copy that will run is checked again after copying, and once a day.
6. **No service runs as root.** A user per service; the system read-only; neither home folders nor the other services' settings and data; no rights to gain; system calls limited. `systemd-analyze security` ≤ 2.5 for each, a test fails above it. The tool itself needs root to install.
7. **Nothing open that need not be.** The node looks for others by itself and listens to nobody unless `--public`; the mailbox is reached through relays; services speak to this computer only. The node answers harmless questions only, on 9944. The door for making a writer's keys is opened for seconds by `capita-host writer-keys`, on a port nobody knows beforehand and closed to web pages: a port that stands open on 127.0.0.1 can be reached by every program and, through the browser, by every web page on that computer.
8. **Versions side by side, one link.** An update needs the package's hash, never goes to a lower number, writes the units of the new version, and returns by itself when a service that was well before is not so within two minutes, or when anything fails on the way. What it takes to return is written down before the first service stops: after a power cut `check` says so and `back` undoes it. `back` returns by hand. Settings and data are never overwritten.
9. **Root does not walk into a service's folder** while the service can change it: the mailbox's texts are put there by its own user, a backup stops all services first and follows no link, a restore is made ready beside the old folder and changes places with it in one step.
10. **Backups leave out what must not exist twice:** a node's writing keys (two nodes with one key sign twice, which bars the person, ADR 0049), a share of the person key and its holder's seed (ADR 0038). The rest is sealed with a passphrase the tool makes, in the open format `age`.
11. **No identity service by accident.** The tool never makes a person-key secret for a real chain: a second one would let the same person count twice. Such a service starts only when somebody put the secret or the share holders in. The same marker (`FILL-IN`) keeps every service with open settings from starting.
12. **A trial chain is written down once** (`chain.json`), so it stays the same chain through updates.
13. **The node's name in the network** (its network key) is made once by the tool. A node that writes blocks refuses to make one by itself, and a new one at every start would lose it its neighbours.
14. **The chain's program is built with `Cargo.lock`** like everything else (`WASM_BUILD_WORKSPACE_HINT`): without the hint the SDK's builder takes whatever versions are newest that day.

## Limits
- There is no public chain and no release key yet: a member compares hashes by hand (`update --sha256`). Signed release lists by several holders: ADR 0102.
- Linux with systemd only. Phones, macOS, Windows: later.
- The tool does not open ports in router or firewall and gets no certificates, except the relay's own (Let's Encrypt).
- An update can change what a service writes; going back then relies on that service still reading it. Services so far only add fields.
- RISC-V is tried in emulation, not yet on the board.
- One library of the SDK (`parity-db`) refuses RISC-V by a line of its own. The node keeps its data in RocksDB and never uses it; the build takes that line out, for every processor alike. To be dropped once the library allows it.
- Services on one computer can reach each other over 127.0.0.1; the units separate files, users and processes, not that.
- A service that was well and fails with the new version holds up the update, and could do so on purpose. The tool names it; stopped or removed first, it holds up nothing.
- The daily check runs as root with two rights left (reading, seeing processes).

## Alternatives
- *Docker images for members:* one more system to understand, root-like rights for whoever may start containers, and no RISC-V base images from some publishers.
- *Debian packages:* good later (a repository needs a signing key and somebody who keeps it); the package here can become one.
- *Units of the user, without any root:* services would see the member's own files, and Ubuntu 24.04 forbids the sandbox they would need.
- *Static programs (musl):* smaller risk with old systems, but slower memory handling and untested for the node.
- *`cargo zigbuild`* (used in the first share-holder trial): one more compiler to trust; Debian's cross compilers do.
