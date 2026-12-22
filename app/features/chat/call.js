// SPDX-License-Identifier: AGPL-3.0-only
// A video call between two phones (ADR 0072, rule 43): WebRTC, straight from
// phone to phone. The two descriptions the phones need go through the chat,
// so the keys of the call are signed by the two verified people; no server
// carries, sees or hears the call. (Who tells the phones their address, and
// the relay, can see that two phones were busy at the same time.)
//
// One question, one answer: each side first collects the ways to it, then
// says them all at once. The called phone does nothing – no camera, no
// address told – until its member takes the call.

/** How often one chat may ring within `quietSecs`. */
const RINGS = 3;
/** Collecting the own addresses ends after this, whatever came. */
const COLLECT = 3000;

/**
 * `send(chat, what, ring, text)` → the step's id (phone.js, `call`)
 * `changed(call, why)`           called with every change; `why` when it ended (none: another
 *                                call takes its place): "over", "missed", "no-answer", "refused", "no-way", "no-camera", "not-sent"
 * `ringSecs`                     `chat.call_ring_secs`
 * `quietSecs`                    `chat.call_quiet_secs`: so long a chat does not ring after „not now“
 * `elsewhere()`                  the member does something that must not be interrupted: nothing rings
 * `stun()`                       who tells the public address
 * `Peer`, `media`                the browser's WebRTC and camera (tests give their own)
 */
export function calls({ send, changed, ringSecs, quietSecs, elsewhere = () => false, stun = async () => [], Peer = globalThis.RTCPeerConnection, media = camera }) {
  /** The one call there is: { chat, ring, state: "calling" | "ringing" | "joining" | "talking", offer, pc, mine, theirs, timer }. */
  let call = null;
  /** Calls that ended, newest last: their late steps do nothing. */
  const over = new Set();
  /** Per chat: when it rang, and until when it does not ring. */
  const rang = new Map(), quiet = new Map();

  const set = (c, state) => { c.state = state; changed(c); };
  function begin(chat, state, more = {}) {
    call = { chat, state, ring: null, off: { audio: false, video: false }, told: new Set(), ...more };
    changed(call);
    return call;
  }
  function close(why) {
    const c = call;
    if (!c) return;
    call = null;
    ended(c.ring);
    clearTimeout(c.timer);
    if (c.pc) { c.pc.onconnectionstatechange = c.pc.ontrack = null; c.pc.close(); }
    for (const t of c.mine?.getTracks() ?? []) t.stop();
    changed({ ...c, state: "ended" }, why);
  }
  function ended(ring) {
    if (!ring) return;
    over.add(ring);
    if (over.size > 200) over.delete(over.values().next().value);
  }
  /** A call that does not ring. */
  const missed = (chat, ring) => { ended(ring); changed({ chat, ring, state: "ended" }, "missed"); };
  /** Tells the other phone, if it knows of the call. */
  const tell = (chat, ring) => { if (ring) send(chat, "end", ring).catch(() => {}); };
  function wait(c, why, secs = ringSecs) {
    clearTimeout(c.timer);
    c.timer = setTimeout(() => {
      if (call !== c) return;
      if (why !== "missed") tell(c.chat, c.ring); // who calls gives up by itself
      close(why);
    }, secs * 1000);
  }

  /** Camera and connection of a call; false if the call ended meanwhile. */
  async function connect(c) {
    let mine;
    try { mine = await media(); } catch { throw Object.assign(new Error("no camera"), { why: "no-camera" }); }
    if (call !== c) { for (const t of mine.getTracks()) t.stop(); return false; }
    c.mine = mine;
    for (const t of mine.getTracks()) t.enabled = !c.off[t.kind];
    changed(c); // who is filmed sees it
    const servers = await stun().catch(() => []);
    if (call !== c) return false;
    const pc = c.pc = new Peer({ iceServers: servers.length ? [{ urls: servers }] : [] });
    pc.ontrack = ({ track, streams }) => {
      c.theirs ??= streams[0] ?? new MediaStream();
      if (!c.theirs.getTracks().includes(track)) c.theirs.addTrack(track);
      changed(c);
    };
    pc.onconnectionstatechange = () => {
      if (call !== c) return;
      if (pc.connectionState === "connected") { clearTimeout(c.timer); set(c, "talking"); }
      else if (pc.connectionState === "failed") { tell(c.chat, c.ring); close(c.state === "talking" ? "over" : "no-way"); }
    };
    return true;
  }
  function addTracks(c) {
    for (const t of c.mine.getTracks()) c.pc.addTrack(t, c.mine);
  }
  /** The own description with all ways to this phone in it. */
  async function described(pc) {
    await pc.setLocalDescription();
    if (pc.iceGatheringState !== "complete") {
      await new Promise((ok) => {
        const timer = setTimeout(ok, COLLECT);
        pc.onicegatheringstatechange = () => { if (pc.iceGatheringState === "complete") { clearTimeout(timer); ok(); } };
      });
    }
    return pc.localDescription.sdp;
  }
  async function attempt(c, what) {
    try { await what(); } catch (e) {
      if (call !== c) return;
      tell(c.chat, c.ring);
      close(e.why ?? (c.pc?.remoteDescription ? "no-way" : "not-sent"));
    }
  }

  async function take() {
    const c = call;
    if (c?.state !== "ringing") return;
    set(c, "joining");
    wait(c, "no-way");
    await attempt(c, async () => {
      if (!await connect(c)) return;
      await c.pc.setRemoteDescription({ type: "offer", sdp: c.offer });
      addTracks(c);
      const text = await described(c.pc);
      if (call === c) await send(c.chat, "answer", c.ring, text);
    });
  }

  /** A step that came (phone.js, news with `call`). */
  function heard(step) {
    const { call: ring, chat, what, text, age, at } = step, c = call;
    if (what === "ring") {
      if (over.has(ring)) return;
      if (age > ringSecs) return missed(chat, ring);
      if (c && c.chat !== chat) {
        // Busy; one answer is enough, each costs one of the day's messages.
        if (!c.told.has(chat)) { c.told.add(chat); tell(chat, ring); }
        return missed(chat, ring);
      }
      if (c && c.state !== "calling" && c.state !== "ringing") return;
      // The own ring is on its way and has no id yet.
      if (c?.leaving) { c.crossed = step; return; }
      // Both call each other at once: the smaller id is the call, on both
      // phones, and nobody has to take it any more.
      if (c?.state === "calling" && c.ring && c.ring < ring) return;
      const wanted = c?.state === "calling";
      if (!wanted) {
        const now = Date.now(), times = (rang.get(chat) ?? []).filter((t) => now - t < quietSecs * 1000);
        if (c && at < c.at) return ended(ring); // older than the one that rings
        if (elsewhere() || now < (quiet.get(chat) ?? 0) || times.length >= RINGS) return missed(chat, ring);
        rang.set(chat, [...times, now]);
      }
      close();
      const theirs = begin(chat, "ringing", { ring, at, offer: text, ...(c && { off: c.off }) });
      return void (wanted ? take() : wait(theirs, "missed"));
    }
    if (what === "end") ended(ring);
    if (!c || c.chat !== chat) return;
    if (what === "end" && c.crossed?.call === ring) c.crossed = null;
    if (c.ring !== ring) return;
    if (what === "end") return close(c.state === "ringing" ? "missed" : c.state === "calling" ? "refused" : "over");
    if (what === "answer" && c.state === "calling") {
      set(c, "joining");
      wait(c, "no-way");
      attempt(c, () => c.pc.setRemoteDescription({ type: "answer", sdp: text }));
    }
  }

  return {
    heard,
    current: () => call,
    /** Calls the other member of a chat. */
    async start(chat) {
      if (call) return;
      const c = begin(chat, "calling");
      await attempt(c, async () => {
        if (!await connect(c)) return;
        addTracks(c);
        // Without a camera of one's own the other is still seen.
        if (!c.mine.getVideoTracks().length) c.pc.addTransceiver("video", { direction: "recvonly" });
        const text = await described(c.pc);
        if (call !== c) return;
        c.leaving = true;
        const ring = await send(chat, "ring", null, text);
        c.leaving = false;
        if (call !== c) return tell(chat, ring);
        c.ring = ring;
        wait(c, "no-answer");
        if (c.crossed) heard(c.crossed);
      });
    },
    take,
    /** Ends the call, or does not take it. */
    end() {
      const c = call;
      if (!c) return;
      if (c.state === "ringing") quiet.set(c.chat, Date.now() + quietSecs * 1000);
      tell(c.chat, c.ring);
      close("over");
    },
    /** The app went behind another one, or came back: no camera runs unseen. */
    hidden(yes) {
      for (const t of call?.mine?.getVideoTracks() ?? []) t.enabled = !yes && !call.off.video;
    },
    /** Microphone or camera of this phone on or off: "audio" | "video"; answers whether it is on now. */
    toggle(kind) {
      if (!call) return false;
      const off = call.off[kind] = !call.off[kind];
      for (const t of call.mine?.getTracks() ?? []) if (t.kind === kind) t.enabled = !off;
      return !off;
    },
  };
}

/** Camera and microphone; a device without a camera gives the microphone. */
async function camera() {
  const audio = { echoCancellation: true, noiseSuppression: true };
  try {
    return await navigator.mediaDevices.getUserMedia({ audio, video: { facingMode: "user", width: { ideal: 640 }, height: { ideal: 480 } } });
  } catch (e) {
    if (e?.name !== "NotFoundError" && e?.name !== "OverconstrainedError") throw e;
    return navigator.mediaDevices.getUserMedia({ audio });
  }
}
