// SPDX-License-Identifier: AGPL-3.0-only
// Draws the code of an order and asks the shop whether it is paid.
import qrcode from "./qrcode.mjs";

for (const el of document.querySelectorAll(".capita-shop-qr:empty")) {
  const qr = qrcode(0, "M");
  qr.addData(el.dataset.link);
  qr.make();
  el.innerHTML = qr.createSvgTag({ cellSize: 6, margin: 0, scalable: true });
  if (el.dataset.ask) watch(el.dataset.ask);
}

async function watch(url) {
  // Every five seconds for an hour; whoever comes later reloads the page.
  for (let i = 0; i < 720; i++) {
    await new Promise((r) => setTimeout(r, 5000));
    if (document.hidden) continue;
    const said = await fetch(url, { cache: "no-store" }).then((r) => r.json()).catch(() => null);
    if (said?.state === "paid" || said?.state === "again") return location.reload();
  }
}
