// SPDX-License-Identifier: AGPL-3.0-only
// Ed25519 where the browser does not know it: browsers do that by
// themselves, Android's only since Chrome 137 (2025). Then this file reckons
// it out after RFC 8032.
// - Checking a signature (`verify`): everything is public, so it may take a
//   different time for different numbers.
// - Signing (`oneTime`) ONLY with the secret of reserved kudos: it lies in a
//   mail anyway, is used once and worth one present. Numbers of any length
//   in JavaScript take a time that depends on them, so each secret number is
//   hidden behind fresh random ones and every step is the same for a 0 and a
//   1. That is good enough for this secret and not for a member's own key,
//   which stays in the phone's key store and never comes near this file.

const P = 2n ** 255n - 19n;
/** The order of the base point. */
const L = 2n ** 252n + 27742317777372353535851937790883648493n;
const mod = (a, m = P) => { const r = a % m; return r < 0n ? r + m : r; };
const pow = (a, e) => { let r = 1n; for (a = mod(a); e; e >>= 1n) { if (e & 1n) r = r * a % P; a = a * a % P; } return r; };
const D = mod(-121665n * pow(121666n, P - 2n));
const ROOT = pow(2n, (P - 1n) / 4n);

/** 32 bytes, the lowest first, as a number. */
const number = (b) => b.reduceRight((n, x) => (n << 8n) | BigInt(x), 0n);

// Points as X : Y : Z : T with x = X/Z, y = Y/Z, x·y = T/Z.
const ZERO = [0n, 1n, 1n, 0n];
function add([x1, y1, z1, t1], [x2, y2, z2, t2]) {
  const a = mod((y1 - x1) * (y2 - x2)), b = mod((y1 + x1) * (y2 + x2)), c = mod(2n * t1 * t2 % P * D), d = mod(2n * z1 * z2);
  const e = b - a, f = d - c, g = d + c, h = b + a;
  return [mod(e * f), mod(g * h), mod(f * g), mod(e * h)];
}

/** The point 32 bytes stand for; null if they stand for none. */
function point(bytes) {
  const all = number(bytes), odd = all >> 255n, y = all & ((1n << 255n) - 1n);
  if (y >= P) return null;
  const u = mod(y * y - 1n), v = mod(D * y % P * y + 1n);
  let x = u * pow(v, 3n) % P * pow(u * pow(v, 7n), (P - 5n) / 8n) % P;
  const back = v * x % P * x % P;
  if (back !== u) { if (back !== mod(-u)) return null; x = x * ROOT % P; }
  if (!x && odd) return null;
  if ((x & 1n) !== odd) x = mod(-x);
  return [x, y, 1n, x * y % P];
}
const BASE = point(Uint8Array.from({ length: 32 }, (_, i) => (i ? 0x66 : 0x58)));

/** The check itself, for browsers that do not know Ed25519. */
export async function reckon(key, signature, message) {
  if (key.length !== 32 || signature.length !== 64) return false;
  const r = signature.slice(0, 32), s = number(signature.slice(32)), a = point(key);
  if (!a || s >= L) return false;
  // A key of small order (8·A = 0) fits signatures nobody made.
  let eight = a;
  for (let i = 0; i < 3; i++) eight = add(eight, eight);
  if (!eight[0] && eight[1] === eight[2]) return false;
  const all = new Uint8Array(64 + message.length);
  all.set(r); all.set(key, 32); all.set(message, 64);
  const k = number(new Uint8Array(await crypto.subtle.digest("SHA-512", all))) % L;
  // s·B − k·A must be the point the signature starts with.
  const minus = [mod(-a[0]), a[1], 1n, mod(-a[3])], both = add(BASE, minus);
  let sum = ZERO;
  for (let i = 252n; i >= 0n; i--) {
    sum = add(sum, sum);
    const one = (s >> i) & 1n, two = (k >> i) & 1n;
    if (one || two) sum = add(sum, one && two ? both : one ? BASE : minus);
  }
  const inverse = pow(sum[2], P - 2n), x = sum[0] * inverse % P, y = sum[1] * inverse % P;
  return number(r) === (y | ((x & 1n) << 255n));
}

/** Whether `signature` (64 bytes) under `message` was made with the key `key` (32 bytes). */
export async function verify(key, signature, message) {
  let known;
  try {
    known = await crypto.subtle.importKey("raw", key, { name: "Ed25519" }, false, ["verify"]);
  } catch {
    return reckon(key, signature, message);
  }
  return crypto.subtle.verify({ name: "Ed25519" }, known, signature, message);
}

// ---------------------------------------------------------------- the key of reserved kudos

const sha512 = async (...parts) => new Uint8Array(await crypto.subtle.digest("SHA-512", await new Blob(parts).arrayBuffer()));
const bytes = (n) => Uint8Array.from({ length: 32 }, (_, i) => Number((n >> BigInt(8 * i)) & 255n));
/** A random number of `size` bytes. */
const random = (size) => number(crypto.getRandomValues(new Uint8Array(size)));
/**
 * The same secret (mod L) as another number. L is 2^252 and a rest of 125
 * bits, so fewer than 16 random bytes would leave bits of the secret as they are.
 */
const hide = (secret) => secret + L * random(16);

/**
 * secret × base point, as the 32 bytes of the point. The base point comes
 * back to itself after L steps: any multiple of L may be added to the secret
 * without changing the result, so other bits are walked through each time.
 * Every bit costs the same two additions, and the points are written with
 * random numbers (X : Y : Z are only a ratio).
 */
function times(secret) {
  const hidden = hide(secret);
  const spread = ([x, y, z, t]) => { const r = random(31) | 1n; return [x * r % P, y * r % P, z * r % P, t * r % P]; };
  const two = [spread(ZERO), spread(BASE)];
  for (let i = 383n; i >= 0n; i--) {
    const bit = Number((hidden >> i) & 1n);
    const sum = add(two[0], two[1]), twice = add(two[bit], two[bit]);
    two[1 - bit] = sum;
    two[bit] = twice;
  }
  const [x, y, z] = two[0], inverse = pow(z, P - 2n);
  return bytes((y * inverse % P) | (((x * inverse % P) & 1n) << 255n));
}

/** The one-time key of `seed`, reckoned here: for browsers that do not know Ed25519. */
export async function reckonKey(seed) {
  const h = await sha512(seed), own = h.slice(0, 32), prefix = h.slice(32);
  own[0] &= 248;
  own[31] = (own[31] & 127) | 64;
  const a = number(own) % L, key = times(a);
  h.fill(0);
  own.fill(0);
  return {
    key,
    async sign(message) {
      const r = number(await sha512(prefix, message)) % L, start = times(r);
      const k = number(await sha512(start, key, message)) % L;
      const signature = new Uint8Array(64);
      signature.set(start);
      signature.set(bytes((r + k * hide(a)) % L), 32);
      // A slip in the reckoning must not leave the phone: a wrong signature
      // can give the secret away.
      if (!(await reckon(key, signature, message))) throw new Error("ed25519: the signature is not good");
      return signature;
    },
  };
}

// PKCS #8 of an Ed25519 private key: this header, then the 32 bytes.
const PKCS8 = Uint8Array.of(0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20);

/** The one-time key of `seed` (32 bytes): { key (32 bytes), sign(message) → 64 bytes }. */
export async function oneTime(seed) {
  if (!(seed instanceof Uint8Array) || seed.length !== 32) throw new TypeError("seed: 32 bytes");
  const der = new Uint8Array(PKCS8.length + 32);
  der.set(PKCS8);
  der.set(seed, PKCS8.length);
  let secret;
  try {
    secret = await crypto.subtle.importKey("pkcs8", der, { name: "Ed25519" }, true, ["sign"]);
  } catch {
    return reckonKey(seed);
  } finally {
    der.fill(0);
  }
  const { x } = await crypto.subtle.exportKey("jwk", secret);
  return {
    key: Uint8Array.from(atob(x.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0)),
    sign: async (message) => new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, secret, message)),
  };
}
