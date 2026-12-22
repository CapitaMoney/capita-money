// SPDX-License-Identifier: AGPL-3.0-only
// The payment method in WooCommerce's checkout made of blocks: a name and a
// sentence. Whether it is offered for this cart, the server says
// (Capita_Shop_Gateway::is_available).
(() => {
  const { registerPaymentMethod } = window.wc.wcBlocksRegistry;
  const { getSetting } = window.wc.wcSettings;
  const { createElement } = window.wp.element;
  const said = getSetting("capita_shop_data", {});
  const words = createElement("p", null, said.description ?? "");
  registerPaymentMethod({
    name: "capita_shop",
    label: createElement("span", null, said.title ?? ""),
    ariaLabel: said.title ?? "",
    content: words,
    edit: words,
    canMakePayment: () => true,
    supports: { features: said.supports ?? ["products"] },
  });
})();
