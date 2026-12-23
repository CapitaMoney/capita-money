# Node profiles

One binary, `capita-node`, three roles (ADR 0033 layers 2–4, ADR 0049). `--profile` adds the role's flags; any flag given by hand wins.

| Profile | For | Flags it adds |
|---|---|---|
| `full` | a desktop or an always-on box (Raspberry Pi, mini server) that checks every block itself | `--state-pruning 256 --blocks-pruning 256 --sync warp` |
| `writer` | a full node that writes blocks once its person registered it | as `full` + `--validator` |
| `archive` | a few nodes that keep the whole history (new nodes, audits, statistics) | `--state-pruning archive --blocks-pruning archive` |

Every profile listens on TCP 30333 (other nodes) and WebSocket 30334 (light clients in browsers and apps; behind TLS for `https` pages). Disk: `full` and `writer` some hundred MB, `archive` grows with the chain. RAM: about 0.7 GB.

```sh
capita-node --chain capita-test.json --profile full --base-path ~/.local/share/capita
```

## A writer

1. Start the node with `--profile writer`.
2. Make the node's keys, bound to your account: `author_rotateKeysWithOwner` (RPC on the node, only from the machine itself). It answers the keys and their proof. With the hosting kit: `sudo capita-host writer-keys 0x<your account>`.
3. Register them from your own account in the app: `writers.join(keys, proof)`. Your personal key never goes onto the node.
4. The node sends one heartbeat per shift by itself; when your turn comes it writes. Off for a while: you simply are not chosen. Device gone: `writers.leave` from the app.
5. **Never run the same keys on two machines, nor on two chains** (a test chain too: the proof does not name the chain). Two blocks for one slot or two votes in one round are reported by any node that sees them: the person is barred from writing until the authority lifts it (ADR 0049).

Every node also reports such double signatures it sees, and the writers note in each block the last final block their node saw – from which the chain itself recovers a stalled finality at the next shift.

## As a system service (Linux)

The hosting kit does all of this, with tighter rights, updates and backups: [`hosting/README.md`](../hosting/README.md). By hand:

`/etc/systemd/system/capita-node.service`:

```ini
[Unit]
Description=Capita node
After=network-online.target
Wants=network-online.target

[Service]
User=capita
ExecStart=/usr/local/bin/capita-node --chain /etc/capita/capita-test.json --profile full --base-path /var/lib/capita
Restart=on-failure
RestartSec=10

[Install]
WantedBy=multi-user.target
```

```sh
sudo useradd --system --home /var/lib/capita --create-home capita
sudo systemctl enable --now capita-node
journalctl -u capita-node -f
```

macOS (launchd) and Windows services follow the same pattern; a desktop shell with a tray icon is not built yet.
