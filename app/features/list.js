// SPDX-License-Identifier: AGPL-3.0-only
// The features the core loads (ADR 0034, point 5). Each is a folder
// features/<id>/ whose index.js exports `manifest` and `install(core)`.
// Taking a feature off this list turns it off.
export const FEATURES = ["voting"];
