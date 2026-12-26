// SPDX-License-Identifier: AGPL-3.0-only
// Two screens beside the library (task 2.92, ADR 0188): „bring", how what one
// phone bought comes onto another one of the same person – handed over with
// a code, or asked for again when the old phone is gone –, and „passing", the
// switch for passing files on to others, which is there and off.
// The work behind the first: move.js.
export function bringing(ctx) {
  const { core, engine, look: L, share } = ctx;
  const { go, toast, ui, words: W, task } = core, t = W.t;
  const $ = (sel) => document.querySelector(sel);

  let offered = null; // what this phone could give: { count, give } (move.js)
  let demo = false; // the demo has no second phone
  let running = null; // the hand-over under way: its signal
  const active = () => running && !running.aborted;

  const files = (n, one, more) => (n === 1 ? one : more);
  const note = (text) => { $("#bring-note").textContent = text; };
  const share100 = (share) => `${Math.round(share * 100)} %`;

  function draw() {
    const busy = active();
    $("#bring-give").hidden = !offered || busy;
    $("#bring-both").hidden = !!offered && !busy;
    $("#bring-show").hidden = $("#bring-scan").hidden = !!busy || demo;
    $("#bring-gone").hidden = !!offered || !!busy;
    if (!busy) $("#bring-qr").hidden = true;
    if (offered) $("#bring-give-what").textContent = files(offered.count, t("Hand over one purchase to your other phone?"), t("Hand over {n} purchases to your other phone?", { n: offered.count }));
  }
  /** Runs one hand-over; leaving the screen ends it. `job(signal)` answers the words of its end. */
  async function run(job) {
    if (active()) return;
    const signal = running = task.run("bring");
    note(t("Confirm on this phone …"));
    draw();
    let words = null;
    try { words = await job(signal); } catch (e) { words = signal.aborted ? null : L.plain(e); }
    if (running !== signal) return;
    running = null;
    if (signal.aborted) return;
    task.stop();
    note(words ?? "");
    draw();
    lost();
  }

  // ------------------------------------------------------------ both phones at hand

  const get = () => run(async (signal) => {
    const { all, fresh } = await (await engine()).fetchFrom({
      signal,
      show(code) {
        if (signal.aborted) return;
        ui.drawQr($("#bring-qr"), code);
        $("#bring-qr").hidden = false;
        $("#bring-qr").scrollIntoView({ block: "center" });
        note(t("On the other phone: Market → Your library → “Bought on another phone” → “This phone gives them”. Then scan this code."));
      },
      tell(share) {
        if (signal.aborted) return;
        $("#bring-qr").hidden = true;
        note(t("It is coming: {share}", { share: share100(share) }));
      },
    });
    if (all) ctx.active();
    return fresh ? files(fresh, t("Done: one purchase came over. It stands in your library."), t("Done: {n} purchases came over. They stand in your library.", { n: fresh })) : t("Done: this phone had them all already.");
  });

  const scan = () => core.scan(t("Scan the other phone"), t("The code stands there under “Bought on another phone”."), async (code) => {
    if (code.what !== "library") { toast(t("That is not the code of your other phone.")); return go("bring", true); }
    go("bring", true);
    note(t("One moment …"));
    offered = null;
    try {
      const got = await (await engine()).handOver(code);
      if (!core.shows("bring")) return;
      note(got.count ? "" : t("Nothing was bought on this phone that could be handed over."));
      offered = got.count ? got : null;
    } catch (e) { note(L.plain(e) ?? ""); }
    draw();
    if (offered) $("#bring-give-yes").focus();
  }, "bring");

  const give = () => {
    const now = offered;
    offered = null;
    if (!now) return draw();
    return run(async (signal) => {
      const { count, left, done } = await now.give({ signal, tell: (share) => { if (!signal.aborted) note(t("On its way: {share}", { share: share100(share) })); } });
      if (!done) return t("Sent. The other phone has not said yet that it has them; look there.");
      const said = files(count, t("Done: the other phone has one purchase."), t("Done: the other phone has {n} purchases.", { n: count }));
      return left ? `${said} ${files(left, t("The oldest one had no room."), t("The {n} oldest ones had no room.", { n: left }))}` : said;
    });
  };

  // ------------------------------------------------------------ the old phone is gone

  let turn = 0;
  async function lost() {
    const mine = ++turn, here = () => mine === turn && core.shows("bring");
    const says = $("#bring-lost"), button = $("#bring-ask");
    says.textContent = t("One moment …");
    button.hidden = true;
    try {
      const e = await engine();
      if (!here()) return;
      demo = !!e.isPlay;
      $("#bring-demo").hidden = !demo;
      draw();
      const { all, asked } = await e.lost();
      if (!here()) return;
      const open = all - asked;
      button.hidden = !open;
      says.textContent = [
        open && files(open, t("One file can be asked for."), t("{n} files can be asked for.", { n: open })),
        asked && files(asked, t("One seller has been asked and has not answered yet."), t("Asked for {n} files; the answers are still to come.", { n: asked })),
      ].filter(Boolean).join(" ") || t("Just now there is nothing to ask for.");
    } catch (e) { if (here()) says.textContent = L.plain(e) ?? ""; }
  }
  $("#bring-ask").addEventListener("click", async () => {
    const done = await L.step($("#bring-ask"), $("#bring-lost"), async () => (await engine()).askSellers(), t("Asking …"));
    ctx.active(); // from now on the app looks for the answers by itself, also when no host was there just now
    if (done && core.shows("bring")) lost();
  });

  $("#bring-show").addEventListener("click", get);
  $("#bring-scan").addEventListener("click", scan);
  $("#bring-give-yes").addEventListener("click", give);
  $("#bring-give-no").addEventListener("click", () => { offered = null; draw(); });

  return {
    forget() { offered = null; if (active()) task.stop(); running = null; note(""); $("#bring-lost").textContent = ""; draw(); },
    render: {
      bring() {
        if (active()) return;
        running = offered = null;
        note("");
        draw();
        lost();
      },
      passing() {
        const box = $("#passing-on");
        box.checked = false;
        ui.lock($("#passing-box"), share ? null : "closed");
      },
    },
  };
}
