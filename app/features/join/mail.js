// SPDX-License-Identifier: AGPL-3.0-only
// The e-mail step without a screen (task 2.14, ADR 0181): who sends the code,
// and what this phone keeps meanwhile. The one place that knows how a mail
// gets on its way:
//   "play"     the demo: no mail at all, the screen shows the code itself
//   "service"  the identity service of the network sends it, if it offers to
//              (`checks` of GET v1/info names "email")
//   null       nobody here can send a mail: no address is asked for
//
// Keeps (prefixed "join."): "waiting" – the address and the number of the
// session until the code was right, so that somebody who goes to the mail app
// and comes back finds the place again; "confirmed" – when and for which
// network, never the address. The address is gone from the phone once the
// code was right, and from the service too (services/issuer/src/email.rs).

/** Minutes a played code counts, and how often it may be typed wrong; the service has its own. */
export const PLAY = Object.freeze({ minutes: 30, tries: 5 });
export const DIGITS = 6;

/** An address a mail can go to, without white space around it; null if it is none. The service reads it the same way (services/issuer/src/email.rs). */
export function readAddress(text) {
  const to = String(text ?? "").trim();
  return to.length <= 254 && /^(?=.{1,64}@)[\w!#$%&'*+/=?^`{|}~][\w!#$%&'*+/=?^`{|}~-]*(\.[\w!#$%&'*+/=?^`{|}~-]+)*@([a-z\d]([a-z\d-]*[a-z\d])?\.)+[a-z\d]([a-z\d-]*[a-z\d])$/i.test(to) ? to : null;
}
/** The digits of a code as people type and paste it: "482 193" → "482193"; null if they are not six. */
export function readCode(text) {
  const digits = String(text ?? "").replace(/[\s-]/g, "");
  return new RegExp(`^\\d{${DIGITS}}$`).test(digits) ? digits : null;
}

const no = (code) => Object.assign(new Error(code), { code });
const drawn = () => String(crypto.getRandomValues(new Uint32Array(1))[0] % 10 ** DIGITS).padStart(DIGITS, "0");

/**
 * `store`: this feature's; `D`: core/device.js. Failures are errors with a
 * `code`: "unreadable", "wrong-code", "over" (ask for a new one), "wait" (a
 * mail went out a moment ago), "too-many", "not-sent" – or what the network says.
 */
export function mail({ store, D, now = Date.now }) {
  const read = (name) => { try { return JSON.parse(store.get(name) ?? "null"); } catch { return null; } };
  /** Which network a confirmation counts for: an address played in the demo is none for a real one. */
  const place = () => (D.on() ? D.current().audience : "demo");
  /** How a mail gets on its way here. A front desk (ADR 0056) hands on documents only. */
  const way = () => (!D.on() ? "play" : (D.current().checks ?? []).includes("email") && !D.current().desk ? "service" : null);
  const confirmed = () => read("confirmed")?.place === place();
  /** The code that is under way: { to, session?, code?, until, tries }, or null. */
  function waiting() {
    const w = read("waiting");
    if (!w) return null;
    if (w.place === place() && w.until > now() && !confirmed()) return w;
    store.del("waiting");
    return null;
  }
  return {
    way, confirmed, waiting,
    /** Whether nothing is asked for but a name: the address is confirmed, or nobody here asks for one. */
    done: () => way() === null || confirmed(),
    /** Sends a code to `text`; `lang`: the language of the mail. */
    async start(text, lang) {
      const to = readAddress(text);
      if (!to) throw no("unreadable");
      const said = way() === "service" ? await D.mailStart(to, lang) : { code: drawn(), minutes: PLAY.minutes };
      store.set("waiting", JSON.stringify({ to, session: said.session ?? null, code: said.code ?? null, place: place(), until: now() + said.minutes * 60000, tries: PLAY.tries }));
    },
    /** The code of the mail: right = confirmed, and the address is forgotten. */
    async confirm(text) {
      const code = readCode(text), w = waiting();
      if (!w) throw no("over");
      if (!code) throw no("wrong-code");
      if (w.session) {
        await D.mailConfirm(w.session, code).catch((e) => { if (e.code === "over") store.del("waiting"); throw e; });
      } else if (code !== w.code) {
        if (w.tries <= 1) { store.del("waiting"); throw no("over"); }
        store.set("waiting", JSON.stringify({ ...w, tries: w.tries - 1 }));
        throw no("wrong-code");
      }
      store.set("confirmed", JSON.stringify({ place: w.place, at: now() }));
      store.del("waiting");
    },
    /** Another address, or the account is gone. */
    drop() { store.del("waiting"); },
    forget() { store.del("waiting"); store.del("confirmed"); },
  };
}
