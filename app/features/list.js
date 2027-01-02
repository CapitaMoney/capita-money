// SPDX-License-Identifier: AGPL-3.0-only
// The features the core loads (ADR 0034, point 5), in this order. Each is a
// folder features/<id>/ whose index.js exports `manifest`, `html`, `parts`
// and `install(core)` (core/loader.js says what each holds). Taking a
// feature off this list turns it off; the folder can stay.
export const FEATURES = ["wallet", "join", "market", "shop", "kudos", "verify", "devices", "helper", "help", "network", "voting", "funnel", "statistics", "chat", "tour", "report", "cases"];
