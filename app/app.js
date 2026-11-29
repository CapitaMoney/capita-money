// SPDX-License-Identifier: AGPL-3.0-only
// Capita: the core (core/) and the features it loads (features/list.js,
// ADR 0034 point 5). On a test network the money is the ledger's (ADR 0027);
// without one the app is a demo (features/wallet).
import { start } from "./core/index.js";

start();
