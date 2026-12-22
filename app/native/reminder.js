// SPDX-License-Identifier: AGPL-3.0-only
// The birthday reminder (task 2.18): one local notification, scheduled by the
// phone itself. No push server, no Google service; nothing is sent anywhere,
// and the notification says neither the age nor an amount. Browsers cannot
// schedule a notification for later, so there it does nothing.

const plugin = () => globalThis.Capacitor?.Plugins?.LocalNotifications;

/** The birthday reminder: scheduling it again replaces it. */
export const REMINDER_ID = 1;
/** "Your verification may be done": one look at the front desk (ADR 0056). */
export const VERIFIED_ID = 2;

/**
 * When to remind for the birthday that begins at `birthday` (ms, 00:00 UTC):
 * 10 in the morning, local time, of that day – but never before the birthday
 * counts on the ledger (`slack` after it began).
 */
export function remindAt(birthday, slack = 60000) {
  const d = new Date(birthday);
  const morning = new Date(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate(), 10).getTime();
  return Math.max(morning, birthday + slack);
}

/** Whether the person can still be asked to allow the reminder. */
export async function canAsk() {
  const p = plugin();
  if (!p) return false;
  try { return (await p.checkPermissions()).display.startsWith("prompt"); } catch { return false; }
}

/** Asks for the permission – only ever after a tap. */
export async function ask() {
  try { await plugin()?.requestPermissions(); } catch { /* the device does not offer them */ }
}

let queue = Promise.resolve();

/**
 * Sets the reminder for `at` (ms), or takes it away (`at` null). Calls run one
 * after the other. Without the permission nothing is scheduled.
 */
export const setReminder = (at, body = "") => schedule(REMINDER_ID, "Happy birthday!", at, body);

/** The same for any of the app's few notifications, each with a number of its own. */
export function schedule(id, title, at, body = "") {
  queue = queue.then(async () => {
    const p = plugin();
    if (!p) return;
    await p.cancel({ notifications: [{ id }] });
    if (at === null || at <= Date.now()) return;
    if ((await p.checkPermissions()).display !== "granted") return;
    await p.schedule({ notifications: [{
      id,
      title,
      body,
      schedule: { at: new Date(at), allowWhileIdle: true },
      // Or Android 12+ opens its "Alarms & reminders" settings screen.
      isExactNotification: false,
    }] });
  }).catch(() => { /* a reminder that fails must not stop the app */ });
  return queue;
}
