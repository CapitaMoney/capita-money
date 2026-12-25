# Host a part of Capita Money at home

The network needs no company and no rented servers: it runs on computers its members leave switched on. An old laptop, a mini PC, a Raspberry Pi (64 bit) or a RISC-V board is enough. Needed: Linux with systemd (Debian 12, Ubuntu 24.04, Raspberry Pi OS 12 or newer), 2 GB of memory for a node, 20 GB of disk.

## What can run
`./capita-host services` lists it. For everybody: **node** (keeps and checks the chain) and **mailbox** (keeps sealed letters for devices that are off, and the app's texts). With a domain and open ports: **relay**. The rest – identity service, euro door, share holder, copyright check – are roles the community gives; the chain lists who has one.

There is no public chain yet. `--trial-chain` makes a chain of your own, on your computer only, with play money.

## Install
1. Fetch the package for your processor (x86-64, arm64, riscv64) and `SHA256SUMS`. Compare: `sha256sum -c --ignore-missing SHA256SUMS`. Compare the hashes with a second place too; anybody can build the same package from the code (below).
2. Unpack and install:

```sh
tar xzf capita-host-*.tar.gz && cd capita-host-*/
sudo ./capita-host install node --chain capita.json      # or: node --trial-chain
sudo ./capita-host install mailbox --relay https://relay.example.org
capita-host check
```

`install` changes nothing before it has checked every file. It never overwrites your settings.

## Every day
| You want to | Command |
|---|---|
| know whether all is well | `sudo capita-host check` (runs once a day by itself; `systemctl --failed` shows trouble) |
| update | `sudo capita-host update` – takes the newest version enough people have signed; if it does not run, the old one returns by itself. Until signers are named: `sudo capita-host update capita-host-….tar.gz --sha256 <hash>` |
| return to the version before | `sudo capita-host back` |
| back up | `sudo capita-host backup /media/stick/capita.age` – shows a passphrase once; write it down |
| bring it back, also on another computer | install the same services there, then `sudo capita-host restore capita.age` |
| stop hosting | `sudo capita-host remove node` – data stays; with `--with-data` it goes too |

Moving a service to a new computer: switch it off on the old one first. Two that sign with one key get in each other's way.

A backup is an [age](https://age-encryption.org) file: the program `age` opens it without us. It leaves out the chain (every node has it), a node's writing keys and a share of the person key (these two must never exist twice).

## What it does to your computer
- Programs in `/opt/capita`, settings in `/etc/capita/<service>`, data in `/var/lib/capita/<service>`, system units `capita-<service>`. `remove` takes them away again (the empty users `capita-<service>` stay; `sudo userdel capita-node`).
- **No service runs as root.** Each has a user of its own without password or shell, sees the system read-only, neither your home folder nor the other services, and has no way to more rights (`systemd-analyze security capita-node`).
- **Nobody can connect to it from outside unless you ask for it.** The node finds others by itself; the mailbox is reached through a relay and uses UDP the way a video call does: it asks out, and answers come back. With `node --public` other nodes can connect to yours: then open 30333 and 30334 (TCP) in the router. A relay needs 443 → 3443 (TCP), 7842 and 3478 (UDP).
- The node answers programs on this computer on 127.0.0.1:9944, harmless questions only. A web server may stand in front of it.
- The kit does not touch the firewall. It asks nobody anything by itself; `update` fetches from the places in the rules (`release.places`).

## Services behind a web server
Identity service, euro door, share holder and copyright check speak plain HTTP to this computer only. For the outside put a web server with a certificate in front, for example [Caddy](https://caddyserver.com), which fetches one by itself:

```
id.example.org {
    reverse_proxy 127.0.0.1:8787
}
```

The front desk (folder `desk`) goes on ordinary web space: `desk/README.md`.

## A writer
```sh
sudo ./capita-host install node --profile writer --chain capita.json
sudo capita-host writer-keys 0x<your account>      # then register them in the app
```

The node restarts twice for it: the door through which keys are made is open for these seconds only. More: [docs/node-profiles.md](../docs/node-profiles.md).

## Build it yourself
```sh
git clone https://github.com/CapitaMoney/capita-money && cd capita-money
hosting/build.sh --fresh    # needs git and docker; --arch arm64 for one processor
```

The same commit gives the same bytes on every computer: compare `SHA256SUMS` with the published one. This is how nobody has to trust whoever built the package. Whoever signs versions does it with `capita-holder sign`; `capita-holder newest` then names the version on the chain, so that every host with a node hears of it. `capita-runtime-….wasm` is the chain's own program: who votes on or signs an upgrade builds it again and compares.
