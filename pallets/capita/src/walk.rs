// Capita Money – the rules as a pallet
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

//! Conversions of records spread over blocks (task 2.89, ADR 0170).
//!
//! An update that changes the form of a record every member has cannot
//! convert them all in its first block. [`OverBlocks`] walks one map from
//! its first key to its last, as many records in each block as its room
//! allows, and notes how far it came: a node that stops, a block that is
//! thrown away or a chain that stands still loses nothing.
//! `pallet-migrations` of the Polkadot SDK calls it, block after block, and
//! lets nothing but the block's own entries in until the last record is
//! done.

use core::marker::PhantomData;

use frame_support::migrations::{MigrationId, SteppedMigration, SteppedMigrationError};
use frame_support::pallet_prelude::*;
use frame_support::traits::PalletInfoAccess;
use frame_support::weights::WeightMeter;

/// Longest storage key a walk stops at: two hashes of names, and keys of up
/// to 160 bytes.
pub const KEY_LEN: u32 = 192;

/// What is done to every record of one map.
pub trait Convert {
    /// The beginning of the keys of the map.
    fn prefix() -> [u8; 32];
    /// The most one record costs.
    fn cost() -> Weight;
    /// Converts the record at `key` and answers what it cost. A record that
    /// has the new form already stays as it is: after an interruption, one
    /// may come twice. Never refuses: what cannot be converted is left for
    /// `try_state` to find, for one record must not keep all others waiting.
    fn convert(key: &[u8]) -> Weight;
}

/// Brings the records of pallet `P` from version `FROM` to version `TO` by
/// `C`, over as many blocks as it takes. A chain that has a later version
/// already passes at once.
pub struct OverBlocks<const FROM: u16, const TO: u16, C, P, Db>(PhantomData<(C, P, Db)>);

impl<const FROM: u16, const TO: u16, C, P, Db> SteppedMigration for OverBlocks<FROM, TO, C, P, Db>
where
    C: Convert,
    P: GetStorageVersion<InCodeStorageVersion = StorageVersion> + PalletInfoAccess,
    Db: Get<frame_support::weights::RuntimeDbWeight>,
{
    /// The key of the record converted last.
    type Cursor = BoundedVec<u8, ConstU32<KEY_LEN>>;
    type Identifier = MigrationId<16>;

    fn id() -> Self::Identifier {
        MigrationId {
            pallet_id: P::name_hash(),
            // A pallet with more than 255 versions fails its first rehearsal.
            version_from: FROM.to_le_bytes()[0],
            version_to: TO.to_le_bytes()[0],
        }
    }

    fn migrating_prefixes() -> Option<impl IntoIterator<Item = alloc::vec::Vec<u8>>> {
        Some([C::prefix().to_vec()])
    }

    fn step(
        cursor: Option<Self::Cursor>,
        meter: &mut WeightMeter,
    ) -> Result<Option<Self::Cursor>, SteppedMigrationError> {
        // The version, the look beyond the last record, the new version.
        let around = Db::get().reads_writes(2, 1);
        let one = C::cost().saturating_add(Db::get().reads(1));
        if meter.try_consume(around).is_err() || !meter.can_consume(one) {
            return Err(SteppedMigrationError::InsufficientWeight {
                required: around.saturating_add(one),
            });
        }
        let version = P::on_chain_storage_version();
        if version > StorageVersion::new(FROM) {
            return Ok(None);
        }
        if version < StorageVersion::new(FROM) {
            // The steps before this one did not run: these records may have
            // a form it does not know.
            return Err(SteppedMigrationError::Failed);
        }
        let prefix = C::prefix();
        let mut at = cursor.unwrap_or_else(|| BoundedVec::truncate_from(prefix.to_vec()));
        if !at.starts_with(&prefix) {
            return Err(SteppedMigrationError::InvalidCursor);
        }
        while meter.can_consume(one) {
            let Some(key) = sp_io::storage::next_key(&at).filter(|key| key.starts_with(&prefix))
            else {
                StorageVersion::new(TO).put::<P>();
                return Ok(None);
            };
            meter.consume(
                C::convert(&key)
                    .min(C::cost())
                    .saturating_add(Db::get().reads(1)),
            );
            at = key
                .try_into()
                .map_err(|_| SteppedMigrationError::InvalidCursor)?;
        }
        Ok(Some(at))
    }
}
