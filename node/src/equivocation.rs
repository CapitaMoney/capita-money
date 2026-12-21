// Capita Money – node of the test chain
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

//! The node's part of node network stage 3 (ADR 0049).
//!
//! - [`watch_block_equivocations`]: every imported block – on any fork – is
//!   noted by slot and writer; a second, different block of the same writer
//!   for the same slot goes into this node's own pool (never over the
//!   network): it reaches a block through a node that writes blocks. (Aura
//!   itself only logs it.
//!   GRANDPA votes signed twice the GRANDPA voter reports by itself.)
//! - [`FinalitySeen`]: the inherent a writer puts in each block it writes –
//!   the last block its node saw final – from which the chain tells that
//!   finality stands still.

use std::collections::BTreeMap;
use std::sync::Arc;

use capita_runtime::opaque::Block;
use futures::StreamExt;
use pallet_capita_writers::{BlockEquivocationApi, BlockEquivocationProof, Slot};
use sc_client_api::{BlockchainEvents, HeaderBackend};
use sc_transaction_pool_api::OffchainTransactionPoolFactory;
use sp_api::{ApiExt, ProvideRuntimeApi};
use sp_consensus_aura::sr25519::{AuthorityId as AuraId, AuthoritySignature};
use sp_consensus_aura::AuraApi;
use sp_runtime::traits::{Block as BlockT, Header as _};

type Header = <Block as BlockT>::Header;

/// Slots the watcher remembers behind the newest it saw: two shifts. A
/// writer's second block for a slot comes within seconds, or not at all.
const KEEP_SLOTS: u64 = 1_200;

/// What the watcher remembers: per slot, the blocks seen and who wrote
/// them. Answers a proof when a writer wrote a second, different block.
#[derive(Default)]
pub struct Seen {
    slots: BTreeMap<Slot, Vec<(AuraId, Header)>>,
}

impl Seen {
    /// Notes `header`, written by `author` for `slot`.
    pub fn note(
        &mut self,
        slot: Slot,
        author: AuraId,
        header: Header,
    ) -> Option<BlockEquivocationProof<Header, AuraId>> {
        let newest = self
            .slots
            .keys()
            .next_back()
            .copied()
            .unwrap_or(slot)
            .max(slot);
        let oldest = Slot::from(newest.saturating_sub(KEEP_SLOTS));
        self.slots = self.slots.split_off(&oldest);
        if slot < oldest {
            return None;
        }
        let seen = self.slots.entry(slot).or_default();
        let earlier = seen
            .iter()
            .find(|(writer, earlier)| *writer == author && earlier.hash() != header.hash())
            .map(|(_, earlier)| earlier.clone());
        if !seen.iter().any(|(_, known)| known.hash() == header.hash()) {
            seen.push((author.clone(), header.clone()));
        }
        earlier.map(|first_header| BlockEquivocationProof {
            offender: author,
            slot,
            first_header,
            second_header: header,
        })
    }
}

/// Watches every imported block and reports a writer that wrote two blocks
/// for one slot: the proof of the key's shift is made at the parent of the
/// first block (whose writers chose it), the report goes into this node's
/// pool at the best block.
pub async fn watch_block_equivocations<C>(
    client: Arc<C>,
    pool: OffchainTransactionPoolFactory<Block>,
) where
    C: ProvideRuntimeApi<Block> + BlockchainEvents<Block> + HeaderBackend<Block>,
    C::Api: AuraApi<Block, AuraId> + BlockEquivocationApi<Block, AuraId>,
{
    let mut seen = Seen::default();
    let mut imports = client.every_import_notification_stream();
    while let Some(import) = imports.next().await {
        let header = import.header;
        let Ok(slot) =
            sc_consensus_aura::standalone::find_pre_digest::<Block, AuthoritySignature>(&header)
        else {
            continue;
        };
        let Ok(authorities) = client.runtime_api().authorities(*header.parent_hash()) else {
            continue;
        };
        let Some(author) = authorities
            .get(usize::try_from(*slot % authorities.len().max(1) as u64).unwrap_or(0))
            .cloned()
        else {
            continue;
        };
        let Some(proof) = seen.note(slot, author.clone(), header) else {
            continue;
        };
        log::warn!(
            target: "capita-writers",
            "writer {author:?} wrote two blocks for slot {slot}: reporting it"
        );
        // the writer of a block is of the shift of its parent's state: the
        // first block of a shift is still written by the shift before
        let parent = *proof.first_header.parent_hash();
        let key_owner_proof = match client
            .runtime_api()
            .generate_block_key_ownership_proof(parent, author)
        {
            Ok(Some(key_owner_proof)) => key_owner_proof,
            _ => {
                log::warn!(target: "capita-writers", "no proof of the writer's shift");
                continue;
            }
        };
        let best = client.info().best_hash;
        let mut api = client.runtime_api();
        api.register_extension(pool.offchain_transaction_pool(best));
        match api.submit_report_block_equivocation_unsigned_extrinsic(best, proof, key_owner_proof)
        {
            Ok(Some(())) => log::info!(target: "capita-writers", "equivocation reported"),
            _ => log::warn!(target: "capita-writers", "the report was not taken"),
        }
    }
}

/// The inherent data of the finality report: the last block this node saw
/// final (`pallet_capita_writers::INHERENT_IDENTIFIER`).
pub struct FinalitySeen(pub capita_runtime::BlockNumber);

#[async_trait::async_trait]
impl sp_inherents::InherentDataProvider for FinalitySeen {
    async fn provide_inherent_data(
        &self,
        data: &mut sp_inherents::InherentData,
    ) -> Result<(), sp_inherents::Error> {
        data.put_data(pallet_capita_writers::INHERENT_IDENTIFIER, &self.0)
    }

    async fn try_handle_error(
        &self,
        _identifier: &sp_inherents::InherentIdentifier,
        _error: &[u8],
    ) -> Option<Result<(), sp_inherents::Error>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sp_core::crypto::UncheckedFrom;
    use sp_runtime::Digest;

    fn header(number: u32) -> Header {
        Header::new(
            number,
            Default::default(),
            Default::default(),
            Default::default(),
            Digest::default(),
        )
    }

    fn writer(byte: u8) -> AuraId {
        AuraId::unchecked_from([byte; 32])
    }

    #[test]
    fn a_second_block_of_one_writer_for_one_slot_is_caught_once_per_pair() {
        let mut seen = Seen::default();
        let slot = Slot::from(5_000);
        assert!(seen.note(slot, writer(1), header(1)).is_none());
        // the same block again (another peer sent it): nothing
        assert!(seen.note(slot, writer(1), header(1)).is_none());
        // another writer's block for the slot: nothing to report of writer 1
        assert!(seen.note(slot, writer(2), header(3)).is_none());
        // writer 1's second block: the proof of both
        let proof = seen.note(slot, writer(1), header(2)).expect("caught");
        assert_eq!(proof.offender, writer(1));
        assert_eq!(proof.slot, slot);
        assert_eq!(proof.first_header, header(1));
        assert_eq!(proof.second_header, header(2));
    }

    #[test]
    fn old_slots_are_forgotten() {
        let mut seen = Seen::default();
        assert!(seen.note(Slot::from(10), writer(1), header(1)).is_none());
        assert!(seen
            .note(Slot::from(10 + KEEP_SLOTS + 1), writer(1), header(2))
            .is_none());
        // slot 10 is gone: a late second block of it is not kept nor reported
        assert!(seen.note(Slot::from(10), writer(1), header(3)).is_none());
        assert_eq!(seen.slots.len(), 1);
    }
}
