// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { stateOf, toSend, table, newest, onMac, TRIES } from "./iphone-queue.mjs";

const done = (conclusion) => ({ status: "completed", conclusion });
const none = "The job was not acquired by Runner of type hosted even after multiple attempts";

test("only a job that never got a Mac counts as such", () => {
  assert.equal(stateOf(done("cancelled"), ["Due to capacity constraints …", none]), "no-mac");
  assert.equal(stateOf(done("failure"), [none]), "no-mac");
  assert.equal(stateOf(done("failure"), ["Process completed with exit code 1.", "Due to capacity constraints …"]), "broken");
  assert.equal(stateOf(done("timed_out")), "broken");
  assert.equal(stateOf(done("cancelled")), "stopped");
  assert.equal(stateOf(done("success"), [none]), "passed");
  assert.equal(stateOf({ status: "queued", conclusion: null }), "waiting");
  assert.equal(stateOf({ status: "in_progress", conclusion: null }), "running");
});

test("sends in order, two waiting at most, and not for ever", () => {
  const job = (state, tries = 1) => ({ state, tries });
  const a = job("no-mac"), b = job("no-mac"), c = job("no-mac");
  assert.deepEqual(toSend([job("broken"), a, job("passed"), b, c]), [a, b]);
  assert.deepEqual(toSend([job("waiting"), a, b]), [a]);
  assert.deepEqual(toSend([job("waiting"), job("waiting"), job("waiting"), a]), []);
  assert.deepEqual(toSend([job("running"), job("no-mac", TRIES), a]), [a]);
  assert.deepEqual(toSend([job("broken"), job("stopped")]), []);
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
