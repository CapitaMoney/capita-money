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
  const parts = [];
  let next = end;
  for (const { bytes } of answer.good?.files ?? []) { parts.push(out.slice(next, next + bytes)); next += bytes; }
  w.goods_free(from, size);
  return { head: answer, files: parts };
}

const startWorker = () => new Worker(new URL("./goods-worker.js", import.meta.url), { type: "module" });

/**
 * { ready(file, name, { beside, subtitles, rules }), listen(file, { rules }), pass(file, name), stop() }.
 * `ready` answers { kind, facts, notes, files: [{ role, ending, mime,
 * bytes, sha256, data }] }; `stop` ends what runs, which then fails with
 * "aborted".
 */
export function goods({ worker = startWorker, seconds = MOST_SECONDS } = {}) {
  let end = null;
  async function ask(head, files) {
    let w, clock, begun = false;
    try {
      const { stopped, ...answer } = await new Promise((ok, no) => {
        end = () => no(fail("aborted"));
        clock = setTimeout(() => no(fail("too-slow")), seconds * 1000);
        try { w = worker(); } catch { no(fail("no-module")); return; }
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
    } finally {
      clearTimeout(clock);
      end = null;
      w?.terminate();
    }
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
