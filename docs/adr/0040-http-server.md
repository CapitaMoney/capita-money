# ADR 0040 – HTTP server of the services: hyper behind one small crate

Status: accepted (2026-12-16). Built: `crates/capita-http`, used by `services/door`, `services/issuer` and `services/keyshare`; tested on real connections.

## Context
- The three services are small JSON-over-HTTP programs behind a web server that speaks TLS. Their callers are apps and browsers nobody here controls.
- They used `tiny_http` 0.12.0 with a fixed number of threads, each reading request bodies itself. Eight callers who announced a body and never sent it stopped the door for good; long polls held the same threads.
- `tiny_http` has two published reports, CVE-2026-66752 (request framing by `Transfer-Encoding`) and CVE-2026-66753 (line breaks in header values); one request with a very large `Content-Length` ends the process (upstream issue 252); a connection could be left unread (issue 295, fixed here until now in a copy of the library). No release since 2022.

## Options
- **Patch the copy in `vendor/`.** Each fault on its own, in code we would then own; reading would stay on the service's threads, with no bound on its time.
- **Another blocking server library.** The same shape.
- **`hyper`.** Already in the lockfile through the chain node; maintained and widely used; strict about where a request ends; asynchronous, so a waiting caller costs no thread.

## Decision
`hyper`, in one crate for all services. One thread does all reading and writing; a thread of a service only gets a request that has arrived whole, so the services stay plain blocking code. A service says per request how long its body may be and which lane answers it: **own** (from what the service holds), **outside** (asks another server or computes for long), **waiting** (long polls). Each lane has its own threads, and a request waits for a free one on its connection, not among the threads.

**Who makes way.** When the places for connections or the room for bodies run out, the caller the server has waited on longest is let go – an idle connection, half a request, a request still waiting for a thread – never one a thread works for. So no number of silent callers keeps a new one out. For the room, only a body that has been coming for more than 20 s makes way; a newer one is left, and the newcomer is told to try again (503).

Limits, the same for every service (`Limits`):

| What | Limit |
|---|---|
| head, and an idle connection | 75 s |
| body | 20 s plus 1 s per 32 KiB announced |
| answer making no progress | 60 s |
| head size | 16 KiB |
| connections at once | 512 |
| request bodies held at once | 128 MiB |
| threads: own, outside, waiting | 4, 8, 64 |

A long poll that had to wait for its turn waits that much less.

## Consequences
+ `vendor/tiny_http` and its `[patch]` entry are gone; no new outside dependency.
+ Header values of answers are fixed text of the program: nothing a caller sent can become a header.
+ A panic while answering costs that answer (500), not a thread.
+ The callers-who-stop-halfway problem does not come back at a higher number.
− The network side of the services runs on `tokio`.
− Under a full house a slow but honest caller can be the one let go.
− Not done here: TLS and limits per caller address – the web server in front. Against a flood that renews itself faster than honest requests arrive, only that server helps.
