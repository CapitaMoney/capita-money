// SPDX-License-Identifier: AGPL-3.0-only
// A card that exists in the program only, for the tests: it answers the
// commands of an OpenPGP card 3.4 as the specification says, with the plugin
// around it that the phone has (CapitaCard). Runs in Node and in a browser
// (tests/access/cards.mjs). Its arithmetic is slow and not hardened: never for
// a real key.
const P = 0xffffffff00000001000000000000000000000000ffffffffffffffffffffffffn;
const N = 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n;
const G = [0x6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296n, 0x4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5n];
const mod = (a, m) => ((a % m) + m) % m;
function inverse(a, m) {
  let [r, s, x, y] = [mod(a, m), m, 1n, 0n];
  while (s) { const q = r / s; [r, s, x, y] = [s, r - q * s, y, x - q * y]; }
  return mod(x, m);
}
function add(a, b) {
  if (!a || !b) return a ?? b;
  if (a[0] === b[0] && mod(a[1] + b[1], P) === 0n) return null;
  const k = a[0] === b[0] ? mod((3n * a[0] * a[0] - 3n) * inverse(2n * a[1], P), P) : mod((b[1] - a[1]) * inverse(b[0] - a[0], P), P);
  const x = mod(k * k - a[0] - b[0], P);
  return [x, mod(k * (a[0] - x) - a[1], P)];
}
function times(n, point) {
  let out = null;
  for (let p = point; n > 0n; n >>= 1n, p = add(p, p)) if (n & 1n) out = add(out, p);
  return out;
}
const big = (bytes) => BigInt("0x" + Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join(""));
const small = (n) => Uint8Array.from(n.toString(16).padStart(64, "0").match(/../g), (x) => parseInt(x, 16));
const random = () => mod(big(crypto.getRandomValues(new Uint8Array(32))), N - 1n) + 1n;

const text = (b) => new TextDecoder().decode(b);
const tlv = (tag, ...value) => { const v = value.flatMap((x) => [...x]); return [...tag, ...(v.length < 128 ? [v.length] : [0x81, v.length]), ...v]; };
const OK = [0x90, 0];

/**
 * One card. `tear`: it is taken away after that many commands, and with
 * `late` it still runs the next one, whose answer is lost; `brief`: it hands
 * answers over in two pieces. `state` can be looked at.
 */
export function softCard({ tear = Infinity, late = false, brief = false, print = null } = {}) {
  const fresh = { user: "123456", admin: "12345678" };
  const card = { pins: { ...fresh }, tries: { user: 3, admin: 3 }, secret: null, login: new Uint8Array(0), algorithm: null, once: false, tear, late, brief, seen: [] };
  let open = {}, rest = [];
  const check = (who, pin) => {
    if (card.tries[who] === 0) return [0x69, 0x83];
    if (pin !== card.pins[who]) { card.tries[who]--; open[who] = false; return [0x69, 0x82]; }
    card.tries[who] = 3; open[who] = true;
    return OK;
  };
  const point = () => { const [x, y] = times(card.secret, G); return tlv([0x7f, 0x49], tlv([0x86], [4, ...small(x), ...small(y)])); };
  function answer(apdu) {
    const [, ins, p1, p2, length] = apdu, data = apdu.slice(5, 5 + length);
    const what = (ins << 16) | (p1 << 8) | p2;
    if (what === 0x200081) return check("user", text(data));
    if (what === 0x200083) return check("admin", text(data));
    if (what === 0xca006e) {
      const tries = [card.once ? 0 : 1, 127, 127, 127, card.tries.user, 0, card.tries.admin];
      const prints = new Uint8Array(60); if (print) prints.set(print);
      return [...tlv([0x6e], tlv([0x4f], new Uint8Array(16)), tlv([0x73], tlv([0xc0], new Uint8Array(10)), tlv([0xc4], tries), tlv([0xc5], prints))), ...OK];
    }
    if (what === 0xca005e) return [...card.login, ...OK];
    if (what === 0x478100) return card.secret ? [...point(), ...OK] : [0x6a, 0x88];
    if (ins === 0x2a) {
      if (!open.user) return [0x69, 0x82];
      if (card.once) open.user = false;
      const k = random(), r = mod(times(k, G)[0], N);
      return [...small(r), ...small(mod(inverse(k, N) * (big(data) + r * card.secret), N)), ...OK];
    }
    if (what === 0x240083) {
      if (text(data.slice(0, card.pins.admin.length)) !== card.pins.admin) return check("admin", "");
      card.pins.admin = text(data.slice(card.pins.admin.length)); open.admin = false;
      return OK;
    }
    if (!open.admin) return [0x69, 0x82];
    if (what === 0xda00c1) { card.algorithm = [...data]; return OK; }
    if (what === 0xda00c4) { card.once = data[0] === 0; return OK; }
    if (what === 0xda005e) { card.login = data; return OK; }
    if (what === 0x478000) { card.secret = random(); return [...point(), ...OK]; }
    if (what === 0x2c0281) { card.pins.user = text(data); card.tries.user = 3; return OK; }
    return [0x6d, 0];
  }
  return {
    state: card,
    laid() { open = {}; rest = []; },
    send(apdu) {
      const gone = card.tear-- <= 0, lost = () => { throw Object.assign(new Error("gone"), { code: "lost" }); };
      if (gone && !(card.late && card.tear === -1)) lost();
      card.seen.push(Array.from(apdu, (b) => b.toString(16).padStart(2, "0")).join(""));
      if (apdu[1] === 0xc0) { const out = rest; rest = []; return Uint8Array.from(out); }
      const out = answer(apdu);
      if (gone) lost();
      if (!card.brief || out.length < 40) return Uint8Array.from(out);
      rest = out.slice(20);
      return Uint8Array.from([...out.slice(0, 20), 0x61, rest.length - 2]);
    },
  };
}

/** The plugin of a phone to whose back `next()` lays a card (null: nobody does; a name: the code it fails with). */
export function softReader(next, status = { nfc: true, enabled: true }) {
  let here = null;
  const bytes = (t) => Uint8Array.from(t.match(/../g) ?? [], (x) => parseInt(x, 16));
  return {
    status: async () => status,
    async open({ program }) {
      here = await next();
      if (!here?.send) throw Object.assign(new Error("no card"), { code: here ?? "cancelled" });
      if (program !== "d27600012401") throw Object.assign(new Error("other program"), { code: "no-program" });
      here.laid();
    },
    send: async ({ apdu }) => ({ answer: Array.from(here.send(bytes(apdu)), (b) => b.toString(16).padStart(2, "0")).join("") }),
    close: async () => { here = null; },
    cancel: async () => {},
  };
}
