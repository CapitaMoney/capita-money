// SPDX-License-Identifier: AGPL-3.0-only
// Goods made ready on the phone (ADR 0151, 0160): what a seller picked
// becomes what is sold – sound as MP3, pictures without the camera's notes,
// PDFs on both papers – and passes the question every buyer asks of a file
// (ADR 0161). The work is done by crates/capita-goods-wasm in a worker
// (goods-worker.js), one per file: a file made to harm stops its worker, and
// the memory it took is given back.
//
// An error carries `code` and `about`: the codes of crates/capita-formats
// and capita-safe ("too-large", "damaged" …), and here "stopped" (the module
// could not get through it), "too-slow" and "no-module".

const enc = new TextEncoder(), dec = new TextDecoder();
const fail = (code, about = "") => Object.assign(new Error(`goods: ${code}`), { code, about });

/** Longest time for one file: a long recording on an old phone. */
export const MOST_SECONDS = 1200;

/** One message through the module `w` (its exports): { head, files }. */
export function run(w, head, files) {
  const text = enc.encode(JSON.stringify(head));
  const length = files.reduce((n, f) => n + f.length, 4 + text.length);
  const at = w.goods_alloc(length) >>> 0;
  const m = new Uint8Array(w.memory.buffer, at, length);
  new DataView(m.buffer, at, 4).setUint32(0, text.length, true);
  m.set(text, 4);
  let o = 4 + text.length;
  for (const f of files) { m.set(f, o); o += f.length; }
  const said = BigInt.asUintN(64, w.goods_run(at, length));
  w.goods_free(at, length);
  // The memory may have grown and moved meanwhile.
  const [from, size] = [Number(said >> 32n), Number(said & 0xffffffffn)];
  const out = new Uint8Array(w.memory.buffer, from, size);
  const end = 4 + new DataView(out.buffer, from, 4).getUint32(0, true);
  const answer = JSON.parse(dec.decode(out.slice(4, end)));
  const parts = [], { good, book, leaf } = answer;
  const lengths = good?.files ?? (book && [...book.parts.map((bytes) => ({ bytes })), ...book.pictures]) ?? (leaf && [{ bytes: 4 * leaf.wide * leaf.high }]) ?? [];
  let next = end;
  for (const { bytes } of lengths) { parts.push(out.slice(next, next + bytes)); next += bytes; }
  w.goods_free(from, size);
  return { head: answer, files: parts };
}

const startWorker = () => new Worker(new URL("./goods-worker.js", import.meta.url), { type: "module" });

/** One message to the worker `w`, at most `seconds`; `ends(stop)`: how to end it sooner. */
async function talk(w, head, files, seconds, ends = () => {}) {
  let clock, begun = false;
  try {
    const { stopped, ...answer } = await new Promise((ok, no) => {
      ends(() => no(fail("aborted")));
      clock = setTimeout(() => no(fail("too-slow")), seconds * 1000);
      w.onmessage = ({ data }) => {
        if (data.begun) begun = true;
        else if (data.missing !== undefined) no(fail("no-module", data.missing));
        else ok(data);
      };
      // Before it began, the worker did not load; after that, this file
      // was too much for it.
      w.onerror = (e) => { e.preventDefault?.(); no(fail(begun ? "stopped" : "no-module")); };
      w.onmessageerror = () => no(fail("stopped"));
      w.postMessage({ head, files });
    });
    if (stopped !== undefined) throw fail("stopped", stopped);
    const { refused, error } = answer.head;
    if (refused) throw fail(refused.code, refused.words);
    if (error) throw fail("stopped", error);
    return answer;
  } finally { clearTimeout(clock); }
}
const begin = (worker) => { try { return worker(); } catch { throw fail("no-module"); } };

/** Longest time for a book to open, and for one page of a PDF. */
const OPENS = 120, PAGE = 40;

/**
 * A bought e-book or PDF for the reader (ADR 0188; crates/capita-formats,
 * reader.rs): { open(), leaf(nr, wide), close() }. `open` answers
 * { book, parts: [HTML of our own], pictures: [Blob] } or { leaves:
 * [{ wide, high }] } in points; `leaf` { wide, high, words, dots }. The worker
 * stays, for it holds the open PDF; a page that stops it costs that page
 * alone: the next one opens the file again.
 */
export function reading(blob, { worker = startWorker, opens = OPENS, page = PAGE } = {}) {
  let w = null, stop = null, closed = false, line = Promise.resolve();
  const say = async (head, files, seconds) => {
    if (closed) throw fail("aborted");
    try {
      return await talk(w, head, files, seconds, (f) => { stop = f; });
    } catch (e) {
      // A page that is only refused leaves the worker as it was.
      if (["aborted", "too-slow", "stopped", "no-module"].includes(e.code)) { w?.terminate(); w = null; }
      throw e;
    } finally { stop = null; }
  };
  const open = async () => {
    if (closed) throw fail("aborted");
    w = begin(worker);
    return say({ op: "read" }, [blob], opens);
  };
  /** One after the other: the module does one thing at a time. */
  const next = (job) => { const done = line.then(job); line = done.catch(() => {}); return done; };
  return Object.freeze({
    open: () => next(async () => {
      const { head: { book, leaves }, files } = await open();
      if (leaves) return { leaves };
      const parts = files.slice(0, book.parts.length).map((b) => dec.decode(b));
      return { book, parts, pictures: files.slice(parts.length).map((b, i) => new Blob([b], { type: book.pictures[i].mime })) };
    }),
    leaf: (nr, wide) => next(async () => {
      if (!w) await open();
      const { head: { leaf }, files: [dots] } = await say({ op: "leaf", nr, wide }, [], page);
      return { ...leaf, dots };
    }),
    close() { closed = true; stop?.(); w?.terminate(); w = null; },
  });
}

/**
 * { ready(file, name, { beside, subtitles, rules }), listen(file, { rules }), pass(file, name), stop() }.
 * `ready` answers { kind, facts, notes, files: [{ role, ending, mime,
 * bytes, sha256, data }] }; `stop` ends what runs, which then fails with
 * "aborted".
 */
export function goods({ worker = startWorker, seconds = MOST_SECONDS } = {}) {
  let end = null;
  async function ask(head, files) {
    const w = begin(worker);
    try { return await talk(w, head, files, seconds, (f) => { end = f; }); } finally { end = null; w.terminate(); }
  }
  return Object.freeze({
    async ready(file, name, { beside = {}, subtitles = [], rules }) {
      const head = { op: "ready", name, beside: { title: null, author: null, taste_from: 0, true_size: false, subtitles: [], ...beside }, subtitles: subtitles.map((s) => s.size), rules };
      const { head: { good }, files } = await ask(head, [file, ...subtitles]);
      return { ...good, files: good.files.map((f, i) => ({ ...f, data: files[i] })) };
    },
    /** The copy of a sound for listening tickets (ADR 0154), from the MP3 on sale; answers as `ready`. */
    async listen(file, { rules }) {
      const { head: { good }, files } = await ask({ op: "listen", rules }, [file]);
      return { ...good, files: good.files.map((f, i) => ({ ...f, data: files[i] })) };
    },
    /** The question every buyer asks of a stranger's file (ADR 0161): nothing, or throws why it is not opened. */
    async pass(file, name) { await ask({ op: "pass", name }, [file]); },
    /**
     * The same question of a file nobody named, and what a player shows of
     * it (crates/capita-formats, inside.rs): { ending, hosts, title, author,
     * chapters: [{ title, at (ms) }], subtitles: [{ lang, vtt }] }.
     */
    inside: async (file) => (await ask({ op: "inside" }, [file])).head.inside,
    stop: () => end?.(),
  });
}
