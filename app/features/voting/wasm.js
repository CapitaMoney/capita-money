// SPDX-License-Identifier: AGPL-3.0-only
// The secret ballot's WebAssembly module (crates/capita-ballot-wasm, ADR
// 0035): the same Rust code the chain checks ballots with makes them here.
// Bytes in and out through ballot_alloc / ballot_call / ballot_free; requests
// and answers are JSON.
const dec = new TextDecoder();
const enc = new TextEncoder();

/** Opens the module from its bytes. Answers { run(name, request), loadKey(bytes) }. */
export async function open(wasmBytes) {
  const { instance } = await WebAssembly.instantiate(wasmBytes, {});
  const x = instance.exports;
  function call(code, input) {
    const ptr = x.ballot_alloc(input.length);
    new Uint8Array(x.memory.buffer, ptr, input.length).set(input);
    const packed = BigInt.asUintN(64, BigInt(x.ballot_call(code, ptr, input.length)));
    x.ballot_free(ptr, input.length);
    const at = Number(packed >> 32n), len = Number(packed & 0xffffffffn);
    const text = dec.decode(new Uint8Array(x.memory.buffer, at, len).slice());
    x.ballot_free(at, len);
    const answer = JSON.parse(text);
    if (answer.error) throw new Error(answer.error);
    return answer.ok;
  }
  return {
    run: (name, request = {}) => call(1, enc.encode(`${name}\n${JSON.stringify(request)}`)),
    loadKey: (bytes) => call(0, bytes),
  };
}

/** Random bytes as hex, from the browser's generator. */
export function randomHex(n) {
  return Array.from(crypto.getRandomValues(new Uint8Array(n)), (b) => b.toString(16).padStart(2, "0")).join("");
}
