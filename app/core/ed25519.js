// SPDX-License-Identifier: AGPL-3.0-only
// Is an Ed25519 signature good? Browsers know that by themselves, Android's
// only since Chrome 137 (2025). Where the browser does not, this file
// reckons it out after RFC 8032. Only for checking: everything here is
// public, so it may take a different time for different numbers. Never sign
// with it.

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
