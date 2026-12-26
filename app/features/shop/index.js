// SPDX-License-Identifier: AGPL-3.0-only
// Paying the order of a shop on its own site (task 2.63, rules 38, 42;
// ADR 0091). The shop's page shows a code or a link that names shop, order
// and amount; here it is shown and paid. The {units} are held in the buyer's
// account until the goods are there (ADR 0057). The shop learns from the
// ledger that its order is paid; the app tells it nothing.
//
// The same code opens the same order again: for the buyer ("Received"), and
// for the shop's owner ("Sent"). Plain screens: the interface concept
// (task 2.1) replaces them without touching order.js.
//
// Keeps (prefixed "shop."): "waiting" – the code of a followed link;
// "orders" – the codes of orders paid here, the newest first; "sales" – the
// sale that paid each of them, or an order of the own shop: { role, number,
// stage } by order; "words" – what a complaint said, by order: the ledger
// has only its hash.
import { ACTS, choices, look, payment, reason, tried } from "./order.js";
import * as M from "../../chain/market.js";
import { RULES } from "./rules.js";

export const manifest = Object.freeze({
  id: "shop",
  title: "Orders in shops",
  room: "market",
  screens: [{ id: "market", front: true, account: "any" }, "shop-order", "shop-orders"],
  entries: [{ room: "market", label: "Orders in shops", go: "shop-orders" }],
  parts: [],
  rules: ["market"],
  uses: [
    "go", "toast", "words", "store", "bus", "news", "scan", "ui.plain", "ui.row", "ui.lock", "device.on", "device.hasKey", "device.readCode", "device.account",
    "device.read", "device.act", "device.waitFor",
  ],
  events: { on: ["core.look", "wallet.order"], emit: [] },
  styles: [],
});

export const html = `
  <!-- the room Market (ADR 0180). Offers of members come with task 2.56;
       their front screen then takes the place of this one. -->
  <section class="screen" data-screen="market">
    <h2>Market</h2>
    <p>What members make, and what shops sell for {units}.</p>
    <div class="card muted">
      <p class="label">Offers of members</p>
      <p>They open later. Orders in shops that take {units} are here already.</p>
    </div>
    <button class="btn primary" id="market-scan" data-lock="buy">Scan the code of an order</button>
    <ul class="list pick" data-rows="market" hidden></ul>
  </section>
  <section class="screen" data-screen="shop-order">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2 id="shop-name"></h2>
    <p class="sub" id="shop-ref"></p>
    <div class="amount big"><span id="shop-amount"></span><small>{units}</small></div>
    <p id="shop-state" role="status"></p>
    <p class="fine" id="shop-more"></p>
    <div id="shop-words-box" hidden>
      <label class="label" for="shop-words">What is wrong?</label>
      <textarea class="field small" id="shop-words" rows="4" maxlength="2000"></textarea>
      <p class="fine">Tell the shop the same. If you do not agree with each other, the team decides.</p>
    </div>
    <div class="grow"></div>
    <button class="btn primary" id="shop-main" hidden></button>
    <button class="btn" id="shop-other" hidden></button>
  </section>
  <section class="screen" data-screen="shop-orders">
    <button class="back" data-back aria-label="Back">‹</button>
    <h2>Orders in shops</h2>
    <p class="sub" id="shop-none">Nothing ordered yet. Shops that take {units} show a code: scan it in the market.</p>
    <ul class="list pick" id="shop-list"></ul>
  </section>`;

export const parts = {};

export function install(core) {
  const { go, toast, store, bus, ui, words: W, device: D } = core;
  const t = W.t;
  const $ = (sel) => document.querySelector(sel);
  const real = () => D.on() && D.hasKey();
  const json = (name, empty) => { try { return JSON.parse(store.get(name) ?? "null") ?? empty; } catch { return empty; } };
  const amount = (cents) => (cents / 100).toFixed(2).replace(".", W.decimal);
  const day = (secs) => new Date(secs * 1000).toLocaleDateString(W.locale, { day: "numeric", month: "long", year: "numeric" });

  // A followed link (?order=…): kept, and taken off the address, so that a
  // reload does not ask again.
  const q = new URLSearchParams(location.search);
  if (q.has("order")) {
    const code = D.readCode(q.get("order"));
    if (code?.what === "order") store.set("waiting", q.get("order"));
    else toast(t("That is not the code of an order."));
    q.delete("order");
    const rest = q.toString();
    history.replaceState(null, "", location.pathname + (rest ? `?${rest}` : "") + location.hash);
  }
  function paintWaiting() {
    const text = store.get("waiting"), code = D.readCode(text ?? "");
    core.news("order", code && real() ? {
      kind: "person", tag: code.order, title: t("Your order"),
      text: t("{name} asks for {amount} {units}.", { name: name(code), amount: amount(code.cents) }),
      do: [{ label: t("Look at it"), run: () => { store.del("waiting"); paintWaiting(); show(text); } },
        { label: t("Not now"), run: () => { store.del("waiting"); paintWaiting(); } }],
    } : null);
  }
  bus.on("core.look", paintWaiting);
  $("#market-scan").addEventListener("click", () => core.scan(t("Scan the code of an order"), t("The shop shows it when you pay."), (code) => {
    if (code.what !== "order") { toast(t("That is not the code of an order.")); return go("market", true); }
    show(code.text);
  }, "market"));
  // The wallet's scanner read the code of an order.
  bus.on("wallet.order", ({ text }) => show(text));

  const name = (code) => code.name.trim() || t("A shop");
  let open = null; // { text, code } of the order on the screen
  let seen = null; // { role, sale } as last read
  function show(text) {
    const code = D.readCode(text);
    if (code?.what !== "order") return toast(t("That is not the code of an order."));
    if (!code.sameService) return toast(t("This order belongs to another network."));
    open = { text, code };
    go("shop-order");
  }

  const LABEL = {
    sent: () => (seen.sale.delivery === "digital" ? t("The download is ready") : t("It is on its way")),
    giveBack: () => t("Give the {units} back"),
    received: () => t("Received, all fine"),
    cancel: () => t("Not sent – take my {units} back"),
    complain: () => t("Something is wrong"),
    ask: () => t("Ask for the payment again"),
  };
  /** What the shop says about the delivery decides how long the buyer can complain: so it is shown before paying. */
  function way({ delivery }) {
    if (delivery === "digital") return t("A download: you can complain for {n} days once the shop says it is ready, then the shop is paid.", { n: RULES.releaseDays.digital });
    if (delivery === "shipping") return t("It is sent to you: you can complain for {n} days once the shop says it is on its way, then the shop is paid.", { n: RULES.releaseDays.shipping });
    return t("You pick it up: the shop is paid when you confirm.");
  }
  function words({ role, sale }, code) {
    const who = { name: name(code) };
    if (role === "pay") return [t("You pay {name}. The {units} stay in your account, held, until you have your goods.", who), `${way(code)} ${t("Every shop here belongs to a verified person. The name is what the shop calls itself.")}`];
    if (role === "closed") return [t("Paying in shops has not started yet.")];
    if (role === "unknown") return [t("This shop cannot take {units}: its owner is not a verified member."), ""];
    if (role === "taken") return [t("Somebody else has paid under the number of this order. If you did not pay from another account, you have paid nothing."), t("The shop’s page shows a new code within a few minutes.")];
    if (role === "over") return [seen.stage === "refunded" ? t("This order is over. The {units} went back to the buyer.") : t("This order is over.")];
    if (!sale) return [t("This is an order in your own shop. Nobody has paid it yet.")];
    const until = { day: day(sale.due) };
    if (sale.unpaid) return [t("The {units} are held, but could not be paid out: one of the two accounts is locked or no longer verified. The ledger tries again on {day}. You can ask for it here once both are in order; if the other account was closed, asking ends the sale.", until)];
    if (role === "seller") {
      switch (sale.stage) {
        case "waiting": return [sale.delivery === "pick-up" ? t("Paid and held for you. The buyer confirms when the goods are handed over.") : t("Paid and held for you. Send the goods, then say so here.")];
        case "sent": return [t("Sent. You get the {units} when the buyer says all is fine, on {day} at the latest.", until)];
        case "complained": return [t("The buyer says something is wrong. Talk to each other; else the team decides.")];
        case "accepted": return [t("Accepted. The {units} come to you on {day}.", until)];
        case "paid": return [t("Done: the {units} are yours.")];
        default: return [t("The buyer has the {units} back.")];
      }
    }
    switch (sale.stage) {
      case "waiting": return [t("Paid. The {units} are held for {name} until you have your goods.", who), sale.delivery === "pick-up" ? t("Confirm when the goods are in your hands.") : ""];
      case "sent": return [t("{name} says it is on its way or ready.", who), t("If you say nothing, the shop is paid on {day}.", until)];
      case "complained": return [t("You said something is wrong. If nothing is decided by {day}, you have your {units} back.", until)];
      case "accepted": case "paid": return [t("Done. Thank you!")];
      default: return [t("You have your {units} back.")];
    }
  }

  function paint() {
    const { code } = open;
    const cents = seen?.sale?.amount ?? code.cents;
    $("#shop-name").textContent = name(code);
    $("#shop-ref").textContent = code.ref ? t("Order {number}", { number: code.ref }) : "";
    $("#shop-amount").textContent = amount(cents);
    const [state, more] = seen ? words(seen, code) : [t("One moment …")];
    $("#shop-state").textContent = state;
    const before = seen?.role === "pay" && sales()[code.order];
    $("#shop-more").textContent = before ? t("Careful: you have pressed Pay for this order before. If the {units} are already held or gone, do not pay again; ask the shop.") : more ?? "";
    const can = seen?.role === "pay" ? ["pay"] : choices(seen?.role, seen?.sale, Date.now() / 1000);
    for (const [el, what] of [[$("#shop-main"), can[0]], [$("#shop-other"), can[1]]]) {
      el.hidden = !what;
      el.disabled = false;
      el.dataset.does = what ?? "";
      ui.lock(el, what === "pay" ? "buy" : null);
      if (what) el.textContent = what === "pay" ? t("Pay {amount} {units}", { amount: amount(cents) }) : LABEL[what]();
    }
    $("#shop-words-box").hidden = true;
  }
  const sales = () => json("sales", {});
  const keep = (order, sale) => {
    const { [order]: _, ...others } = sales();
    store.set("sales", JSON.stringify(Object.fromEntries([...Object.entries(others), [order, sale]].slice(-400))));
  };
  /** A sale of this member is kept: an order that was paid once is not offered for payment again. */
  function remember({ order }, { role, sale }) {
    if (!sale || (role !== "buyer" && role !== "seller")) return;
    keep(order, { role, number: sale.number, stage: sale.stage });
  }
  /** A payment whose answer never came (the app was closed, the network slow) is looked up later. */
  async function catchUp() {
    if (!real()) return;
    const open = tried(sales(), Date.now() / 1000);
    if (!open.length) return;
    for (const code of json("orders", []).map((text) => D.readCode(text))) {
      if (open.includes(code?.order)) await look(D, code).then((now) => remember(code, now), () => {});
    }
  }
  bus.on("core.look", catchUp);
  /** Reads the ledger; an answer that comes after another order was opened is dropped. */
  async function read() {
    const of = open;
    const now = await look(D, of.code, sales()[of.code.order]);
    remember(of.code, now);
    if (open === of) { seen = now; paint(); }
    return now;
  }
  const told = (e) => { const why = ui.plain(e); if (why) $("#shop-more").textContent = why; };

  async function pay() {
    const { text, code } = open;
    // Kept before the ledger is asked: an answer that gets lost is found again.
    const others = json("orders", []).filter((o) => o !== text);
    store.set("orders", JSON.stringify([text, ...others].slice(0, 200)));
    keep(code.order, { role: "buyer", number: null, tried: Math.floor(Date.now() / 1000) });
    await D.act(payment(code), t("Pay {amount} {units} to {name}", { amount: amount(code.cents), name: name(code) }));
    const now = await D.waitFor(async () => { const l = await look(D, code); return l.sale ? l : null; }, 30);
    if (!now) throw new Error(t("The network did not take the payment. Do you have enough {units}?"));
    remember(code, now);
  }
  async function act(what) {
    const { code } = open, { number } = seen.sale;
    let call = ACTS[what].call(number);
    if (what === "complain") {
      const said = $("#shop-words").value.trim();
      if (!said) return void $("#shop-words").focus();
      store.set("words", JSON.stringify({ ...json("words", {}), [code.order]: said }));
      call = ACTS.complain.call(number, await reason(said));
    }
    await D.act(call, LABEL[what]());
    const done = await D.waitFor(async () => {
      const sale = M.decodePurchase(await D.read(M.at.purchase(number)));
      return ACTS[what].done.includes(sale?.stage);
    }, 30);
    if (!done) throw new Error(t("The network did not take it. Try again."));
  }
  for (const el of [$("#shop-main"), $("#shop-other")]) {
    el.addEventListener("click", async () => {
      const what = el.dataset.does;
      if (what === "complain" && $("#shop-words-box").hidden) {
        $("#shop-words-box").hidden = false;
        return $("#shop-words").focus();
      }
      const buttons = [$("#shop-main"), $("#shop-other")], of = open;
      for (const b of buttons) b.disabled = true;
      $("#shop-more").textContent = t("One moment …");
      try {
        await (what === "pay" ? pay() : act(what));
        await read();
      } catch (e) {
        if (open !== of) return;
        await read().catch(() => {});
        told(e);
      } finally {
        for (const b of buttons) b.disabled = false;
      }
    });
  }

  return {
    filled: { market: () => RULES.open },
    render: {
      "shop-order": () => {
        if (!open) return go("shop-orders", true);
        if (!real()) { toast(t("Paying needs an account on a network.")); return go("home", true); }
        seen = null;
        paint();
        read().catch(told);
      },
      "shop-orders": () => {
        const all = json("orders", []).map((text) => [text, D.readCode(text)]).filter(([, c]) => c?.what === "order");
        $("#shop-none").hidden = all.length > 0;
        $("#shop-list").replaceChildren(...all.map(([text, code]) => {
          return ui.row(() => show(text), t("{name}: {amount} {units}", { name: name(code), amount: amount(code.cents) }));
        }));
      },
    },
  };
}
