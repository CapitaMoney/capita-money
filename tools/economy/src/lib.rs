// Capita Money – economy simulator
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! Economy simulator: many years with thousands to a million simulated
//! members on the real rules (`docs/adr/0080-economy-simulator.md`).
//!
//! The values come from the rules file (`rules/alpha.toml`), what a claim,
//! a payment, a purchase, a closed account or a day does comes from
//! `capita-core` – the functions the chain calls. Only the people are
//! invented ([`people`]), and the books the ledger is compared with every
//! day ([`life`]).
//!
//! A tool, not chain code: plain arithmetic on numbers far from overflow,
//! which the workspace denies for chain code. No floats: same seed, same
//! result, on every computer.

#![forbid(unsafe_code)]
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

pub mod host;
pub mod life;
pub mod people;
pub mod report;
