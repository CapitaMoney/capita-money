// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { stateOf, toSend, lineBroke, table, newest, onMac, usedUp, TRIES, DAYS } from "./iphone-queue.mjs";

const done = (conclusion, steps = [{}]) => ({ status: "completed", conclusion, steps });
const none = "The job was not acquired by Runner of type hosted even after multiple attempts";

test("a job that was not tested is told from one that failed", () => {
  assert.equal(stateOf(done("cancelled"), ["Due to capacity constraints …", none]), "no-mac");
  assert.equal(stateOf(done("failure"), [none]), "no-mac");
  assert.equal(stateOf(done("failure"), ["Process completed with exit code 1.", "Due to capacity constraints …"]), "broken");
  assert.equal(stateOf(done("failure"), ["The hosted runner lost communication with the server. Anything …"]), "no-mac");
  assert.equal(stateOf(done("cancelled", [])), "no-mac");
  assert.equal(stateOf(done("timed_out")), "broken");
  assert.equal(stateOf(done("cancelled")), "stopped");
  assert.equal(stateOf(done("success"), [none]), "passed");
  assert.equal(stateOf({ status: "queued", conclusion: null }), "waiting");
  assert.equal(stateOf({ status: "in_progress", conclusion: null }), "running");
});

test("sends in order, two waiting at most, and never gives up", () => {
  const job = (state, tries = 1) => ({ state, tries });
  const a = job("no-mac"), b = job("no-mac"), c = job("no-mac");
  assert.deepEqual(toSend([job("broken"), a, job("passed"), b, c]), [a, b]);
  assert.deepEqual(toSend([job("waiting"), a, b]), [a]);
  assert.deepEqual(toSend([job("waiting"), job("waiting"), job("waiting"), a]), []);
  assert.equal(toSend([job("running"), job("no-mac", TRIES + 5), a]).length, 2);
  assert.deepEqual(toSend([job("broken"), job("stopped")]), []);
});

test("jobs that push each other out of the line go one at a time", () => {
  const p = { state: "no-mac", pushed: true }, q = { ...p }, a = { state: "no-mac" }, w = { state: "waiting" };
  assert.deepEqual(toSend([p, q]), [p]);
  assert.deepEqual(toSend([w, p]), []);
  assert.deepEqual(toSend([p, a]), [p, a]);
  assert.deepEqual(toSend([a, p, { ...a }]).length, 2);
});

test("a broken line to the internet is told from a fault", () => {
  const log = (...lines) => ["##[group]Run cargo test", "##[endgroup]", ...lines, "##[error]Process completed with exit code 101.", "##[group]Run upload", "curl: (6) Could not resolve host: x"]
    .map((l) => `2026-12-26T21:25:58.0Z ${l}`).join("\n");
  // GitHub's log of 2026-12-26, job `ballot`
  assert.ok(lineBroke(log("\x1b[1mwarning\x1b[0m: spurious network error (1 try remaining): unexpected http status code: 403", "error: failed to load source for dependency `multihash`", "Caused by:", "  network failure seems to have happened")));
  assert.ok(lineBroke(log("npm error code ECONNRESET")));
  assert.ok(lineBroke(log("fatal: unable to access 'https://github.com/x/y/': The requested URL returned error: 503")));
  // a warning before a real fault, a test about lines, a test beside a broken line
  assert.ok(!lineBroke(log("warning: spurious network error (3 tries remaining)", "error[E0599]: no method")));
  assert.ok(!lineBroke(log("connection reset: ECONNRESET as the test wants it")));
  assert.ok(!lineBroke(log("test result: FAILED. 1 passed", "  network failure seems to have happened")));
  assert.ok(!lineBroke(log("error: could not compile")));
  assert.ok(!lineBroke(""));
});

test("after a broken line a job goes twice more at most, and needs no Mac's room", () => {
  const w = { state: "waiting", mac: true }, n = (tries, mac = false) => ({ state: "network", tries, mac });
  const a = n(1), b = n(2);
  assert.deepEqual(toSend([w, w, a, b, n(3)]), [a, b]);
  assert.deepEqual(toSend([w, w, n(1, true)]), []);
  assert.equal(toSend([n(1, true), n(3, true)]).length, 1);
});

test("a pull request's older checks end, those of main never", () => {
  const ci = readFileSync(new URL("../.github/workflows/ci.yml", import.meta.url), "utf8");
  assert.match(ci, /\nconcurrency:\n  group: ci-\$\{\{ github\.event_name == 'pull_request' && github\.ref \|\| github\.run_id \}\}\n/);
});

test("the resender wakes after every workflow that has a job on a Mac", () => {
  const dir = new URL("../.github/workflows/", import.meta.url);
  const text = (f) => readFileSync(new URL(f, dir), "utf8");
  const wakes = text("iphone-queue.yml").match(/workflows: \[(.*?)\]/)[1].split(", ").sort();
  const macs = readdirSync(dir).filter((f) => /runs-on:.*macos/i.test(text(f))).map((f) => text(f).match(/^name: (.+)$/m)[1]).sort();
  assert.deepEqual(wakes, macs);
});

test("the table says what waits, and a title cannot break it", () => {
  const x = { where: "PR 1: a | b\n<img>", name: "ios", url: "https://x", state: "no-mac", tries: 2 };
  assert.match(table([x], [x]), /1 of 1 not through yet[\s\S]*\| PR 1: a {3}b  img  \| \[ios\]\(https:\/\/x\) \| sent again \| 2 \|/);
  assert.match(table([{ ...x, state: "passed" }], []), /all through/);
});

test("any job on a Mac counts, whatever its name; the newest run of each workflow", () => {
  assert.ok(onMac({ name: "something new", labels: ["macos-26-xlarge"], conclusion: null }));
  assert.ok(!onMac({ name: "ios", labels: ["ubuntu-latest"], conclusion: null }));
  assert.ok(!onMac({ name: "iphone", labels: ["macos-latest"], conclusion: "skipped" }));
  const run = (id, workflow_id, event = "push") => ({ id, workflow_id, event });
  assert.deepEqual(newest([run(9, 1), run(3, 1), run(4, 2), run(5, 2, "workflow_dispatch")]).map((r) => r.id).sort(), [4, 5, 9]);
});

test("before GitHub's limit a job starts afresh, and the fresh one takes its place", () => {
  const now = Date.parse("2026-12-23T12:00:00Z"), since = "2026-12-23T00:00:00Z";
  assert.ok(!usedUp({ tries: TRIES - 1, since }, now));
  assert.ok(usedUp({ tries: TRIES, since }, now));
  assert.ok(usedUp({ tries: 1, since: new Date(now - (DAYS + 1) * 864e5).toISOString() }, now));
  const old = { id: 1, kind: "7 ios", tries: TRIES }, fresh = { id: 2, kind: "7 ios", tries: 1 }, other = { id: 1, kind: "8 iphone" };
  assert.deepEqual(newest([fresh, old, other], (x) => x.kind), [fresh, other]);
});
