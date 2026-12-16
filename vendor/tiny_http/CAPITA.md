# tiny_http 0.12.0 with one fix

The crate as published on crates.io (MIT OR Apache-2.0). The door, the issuer and the key-share service get it through `[patch.crates-io]` in the root `Cargo.toml`.

## Changed

`src/util/task_pool.rs`, `TaskPool::spawn`: one condition.

A new connection is put in a queue if a thread of the pool is waiting. A woken thread still counts as waiting until it runs, so connections that arrive close together could all be queued for the same threads. A thread serves its connection as long as that stays open. The ones left over were not read until some other connection closed – with browsers and proxies, which keep connections open, possibly never. Now a new thread starts as soon as the queue holds as many connections as there are waiting threads.

Upstream: issue [295](https://github.com/tiny-http/tiny-http/issues/295), the same fix is pending in pull request [291](https://github.com/tiny-http/tiny-http/pull/291).

Also: two warnings switched off in `Cargo.toml`.

## Left out

Tests, examples, benches and development dependencies.

## Drop this copy

When a release of `tiny_http` holds the fix: delete `vendor/tiny_http` and the `[patch.crates-io]` entry, and raise the version in the three services. The tests `callers_who_connect_at_once_and_stay_connected_are_all_answered` (door, issuer) fail on a release without it.
