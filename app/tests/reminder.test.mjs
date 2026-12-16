// SPDX-License-Identifier: AGPL-3.0-only
// The birthday reminder (task 2.18): when it is due, and what is asked of the
// phone's notification plugin.
import { test } from "node:test";
import assert from "node:assert/strict";
import { REMINDER_ID, remindAt, canAsk, ask, setReminder } from "../native/reminder.js";

function phone(display = "granted") {
  const calls = [];
  const p = {
    display, calls,
    checkPermissions: async () => ({ display: p.display }),
    requestPermissions: async () => { calls.push(["request"]); p.display = "granted"; return { display: p.display }; },
    cancel: async (a) => calls.push(["cancel", a]),
    schedule: async (a) => calls.push(["schedule", a]),
  };
  globalThis.Capacitor = { Plugins: { LocalNotifications: p } };
  return p;
}
const names = (p) => p.calls.map((c) => c[0]);

test("the reminder is on the birthday, never before it counts on the ledger", () => {
  for (const day of ["2027-03-01", "2027-07-15", "2027-12-31"]) {
    const birthday = Date.parse(`${day}T00:00:00Z`);
    const at = remindAt(birthday, 60000);
    assert.ok(at >= birthday + 60000);
    assert.ok(at < birthday + 36 * 3600000);
    const local = new Date(at);
    const morning = local.getHours() === 10 && local.getDate() === Number(day.slice(8));
    assert.ok(morning || at === birthday + 60000);
  }
});

test("a scheduled reminder replaces the one before and names neither age nor amount", async () => {
  const p = phone();
  const at = Date.now() + 86400000;
  await setReminder(at);
  assert.deepEqual(names(p), ["cancel", "schedule"]);
  const [n] = p.calls[1][1].notifications;
  assert.equal(n.id, REMINDER_ID);
  assert.equal(n.schedule.at.getTime(), at);
  assert.equal(n.isExactNotification, false);
  assert.doesNotMatch(n.title + n.body, /\d/);
});

test("no birthday, a moment that passed or no permission: nothing is scheduled", async () => {
  for (const [display, at] of [["granted", null], ["granted", Date.now() - 1], ["denied", Date.now() + 1000], ["prompt", Date.now() + 1000]]) {
    const p = phone(display);
    await setReminder(at);
    assert.deepEqual(names(p), ["cancel"]);
  }
});

test("the permission is offered only while it is open", async () => {
  phone("prompt");
  assert.equal(await canAsk(), true);
  await ask();
  assert.equal(await canAsk(), false);
  phone("denied");
  assert.equal(await canAsk(), false);
});

test("a browser has no reminder, and a failing phone stops nothing", async () => {
  delete globalThis.Capacitor;
  assert.equal(await canAsk(), false);
  await ask();
  await setReminder(Date.now() + 1000);
  const p = phone();
  p.cancel = async () => { throw new Error("no"); };
  await setReminder(Date.now() + 1000);
  const q = phone();
  await setReminder(Date.now() + 1000);
  assert.deepEqual(names(q), ["cancel", "schedule"]);
});
