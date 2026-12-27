// Capita Money – pallet-capita-market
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

//! # pallet-capita-market
//!
//! Every sale is held until the goods are there (rule 42), and sellers of
//! what is not as described go up a ladder (rule 36); ADR 0057. The rules
//! are `capita_core::escrow` and `capita_goods::sanction`; this pallet
//! keeps the sales and lets time pass.
//!
//! - The price stays in the buyer's own account, locked: the ledger
//!   (`pallet-capita`) asks [`Pallet::held`] before a key spends. There is
//!   no account in the middle.
//! - A purchase names its order: 32 bytes the shop made for it. The shop
//!   finds it under [`Orders`] and sees price and stage.
//! - What is due is settled by the block hook, a few per block, so nobody
//!   has to send anything for "no complaint in time" to count.
//! - Complaints are decided by [`Config::DeciderOrigin`]. What a complaint
//!   says stays off the ledger; only its hash is recorded.
//!
//! The runtime wires the ledger in through [`Ledger`]; neither pallet knows
//! the other.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
// See `pallet-capita`: clippy looks into the code FRAME derives.
#![allow(clippy::clone_on_copy)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::dispatch::DispatchResult;
use frame_support::weights::Weight;

/// What the pallet needs of the ledger.
pub trait Ledger {
    /// The time of the chain.
    fn now() -> Timestamp;
    /// Whether payments can be made now at all. After a halt of the chain it
    /// takes a few blocks.
    fn ready() -> bool;
    /// What `account` could give away now: its balance less every hold
    /// (this pallet's included), never credit; nothing unless active and
    /// not lapsed.
    fn spendable(account: &CoreId) -> Amount;
    /// The account `account` moved to, or itself.
    fn resolve(account: &CoreId) -> CoreId;
    /// Whether `account` is closed for good (or was never opened).
    fn gone(account: &CoreId) -> bool;
    /// Whether `account` is in normal operation: not locked, not closed.
    fn active(account: &CoreId) -> bool;
    /// Whether a verified person stands behind `account`, a new member after
    /// the claim that ends the hold: who may sell freely.
    fn verified(account: &CoreId) -> bool;
    /// Whether `account` may be paid for a sale: its holder has shown an ID,
    /// and the time of the hold is over, claimed since or not.
    fn receives(account: &CoreId) -> bool;
    /// Whether its holder has shown an ID, also while the hold of a new
    /// member still runs: then the earnings wait for its end.
    fn known(account: &CoreId) -> bool;
    /// Pays `amount` from `from` to `to`, with the checks of a payment.
    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult;
    /// A paid sale, for the market revenue of the payout schedule.
    fn sold(buyer: CoreId, seller: CoreId, item: [u8; 32], amount: Amount);
    /// The most [`Ledger::pay`] and [`Ledger::sold`] cost together.
    fn pay_weight() -> Weight;
}

/// What the pallet asks about the thing sold and about other bans: the
/// registry of works (rules 27 and 28). `()`: nothing special about any.
pub trait Goods {
    /// Whether `seller` (first key) may sell `item`: not somebody else's
    /// work, not one that is held.
    fn for_sale(item: &[u8; 32], seller: &CoreId) -> bool;
    /// Whether `item` was found not to be `seller`'s (first key): what is
    /// not paid yet goes back to the buyers.
    fn taken(item: &[u8; 32], seller: &CoreId) -> bool;
    /// Until when the earnings of `item` are held, if it is a new work.
    fn free_from(item: &[u8; 32]) -> Option<Timestamp>;
    /// The most `item` of `seller` (first key) may cost in the 1-cent corner,
    /// if it stands there (ADR 0153).
    fn corner(item: &[u8; 32], seller: &CoreId) -> Option<Amount>;
    /// `buyer`, a verified person, has `item` of `seller` (first keys) for
    /// `amount`: that may open the seller's next place there.
    fn bought(item: &[u8; 32], seller: &CoreId, buyer: &CoreId, amount: Amount, sale: u64);
    /// `seller` (first key) delivered the file `item` for `amount`.
    fn sent(item: &[u8; 32], seller: &CoreId, amount: Amount);
    /// The buyer has the Capita of `sale` back after all: the place it opened
    /// closes again.
    fn returned(seller: &CoreId, buyer: &CoreId, sale: u64);
    /// Whether another ladder allows `account` to do `action` at `now`.
    /// `account` is the first key it had: one person, one account, so a ban
    /// survives a new key and a new verification.
    fn allows(account: &CoreId, action: capita_goods::sanction::Action, now: Timestamp) -> bool;
    /// The most [`Goods::allows`] costs.
    fn weight() -> Weight;
    /// The most [`Goods::for_sale`] and [`Goods::corner`] cost together, or
    /// [`Goods::taken`], [`Goods::free_from`], [`Goods::bought`] and
    /// [`Goods::sent`]: one item may stand for many works.
    fn item_weight() -> Weight;
}

impl Goods for () {
    fn for_sale(_: &[u8; 32], _: &CoreId) -> bool {
        true
    }
    fn taken(_: &[u8; 32], _: &CoreId) -> bool {
        false
    }
    fn free_from(_: &[u8; 32]) -> Option<Timestamp> {
        None
    }
    fn corner(_: &[u8; 32], _: &CoreId) -> Option<Amount> {
        None
    }
    fn bought(_: &[u8; 32], _: &CoreId, _: &CoreId, _: Amount, _: u64) {}
    fn sent(_: &[u8; 32], _: &CoreId, _: Amount) {}
    fn returned(_: &CoreId, _: &CoreId, _: u64) {}
    fn allows(_: &CoreId, _: capita_goods::sanction::Action, _: Timestamp) -> bool {
        true
    }
    fn weight() -> Weight {
        Weight::zero()
    }
    fn item_weight() -> Weight {
        Weight::zero()
    }
}

/// Finders waiting for a reward out of one seller's earnings, at most. What
/// is held for them seldom covers more; the oldest makes room.
pub const MOST_REWARDS: u32 = 20;
/// Seconds of a day: what is due is sorted by day.
const DAY: u64 = 86_400;
/// Sales one block settles by itself.
pub const SETTLED_PER_BLOCK: u32 = 5;
/// Sales one call can settle ([`Pallet::settle_many`]).
pub const MOST_AT_ONCE: u32 = 20;
/// Empty days one block looks through at most (after a standstill).
const DAYS_PER_BLOCK: u32 = 10;

#[frame_support::pallet]
pub mod pallet {
    use super::{
        Goods, Ledger, DAY, DAYS_PER_BLOCK, MOST_AT_ONCE, MOST_REWARDS, SETTLED_PER_BLOCK,
    };
    use capita_core::escrow::{Delivery, EscrowError, EscrowRules, Purchase, Stage, Step, Verdict};
    use capita_core::types::{AccountId as CoreId, Amount, Duration, Timestamp};
    use capita_goods::sanction::{Action, Ladder, Offence, Record, Sanction};
    use frame_support::pallet_prelude::*;
    use frame_support::storage::with_storage_layer;
    use frame_system::pallet_prelude::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// The values of rule namespace `market` (`rules/alpha.toml`), the
    /// ledger and the registry of works.
    #[pallet::config]
    pub trait Config:
        frame_system::Config<RuntimeEvent: From<Event<Self>>, AccountId: Into<[u8; 32]>>
    {
        /// The ledger: balances, payments, persons.
        type Ledger: Ledger;
        /// The registry of works; `()` for none.
        type Goods: Goods;
        /// Who decides complaints and takes back a wrong sanction.
        type DeciderOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Whether anything can be bought (`market.open`).
        type Open: Get<bool>;
        /// Whether paid sales count as market revenue
        /// (`market.count_sales`).
        type CountSales: Get<bool>;
        /// Whether somebody who has not shown an ID may sell in the 1-cent
        /// corner (`market.corner.without_id`).
        type WithoutId: Get<bool>;
        /// How long after a purchase their earnings wait for the ID
        /// (`market.corner.show_id_within`).
        type ShowIdWithin: Get<Duration>;
        /// The times of a sale (`market.escrow.*`).
        type Escrow: Get<EscrowRules>;
        /// The ladder of sellers (`market.seller.*`).
        type Seller: Get<Ladder>;
    }

    /// Every sale on the ledger, by its number: running, or ended less than
    /// `market.escrow.keep_ended` ago.
    #[pallet::storage]
    pub type Purchases<T: Config> = StorageMap<_, Twox64Concat, u64, Purchase>;

    /// The number of the next sale.
    #[pallet::storage]
    pub type NextNumber<T: Config> = StorageValue<_, u64, ValueQuery>;

    /// How many sales were paid, by way of delivery: downloads, handed over,
    /// sent. A public sum for the statistics page (ADR 0184); no account in
    /// it, and nothing about what was bought.
    #[pallet::storage]
    pub type PaidBy<T: Config> = StorageValue<_, [u64; 3], ValueQuery>;

    /// Per seller (the first key of the account, see [`First`]) and order:
    /// the sale that pays it. Free again once refunded.
    #[pallet::storage]
    pub type Orders<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, CoreId, Blake2_128Concat, [u8; 32], u64>;

    /// The sales of an account, bought and sold, under the key it had then.
    #[pallet::storage]
    pub type SalesOf<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, CoreId, Twox64Concat, u64, ()>;

    /// Per account that moved to a new key: the key before, so that its app
    /// finds the older entries of [`SalesOf`].
    #[pallet::storage]
    pub type Before<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, CoreId>;

    /// Per account that moved to a new key: the first key it ever had. What
    /// must outlast every new key (paid orders, violations) is kept under
    /// it.
    #[pallet::storage]
    pub type First<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, CoreId>;

    /// What is held in each buyer's account.
    #[pallet::storage]
    pub type Held<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Amount, ValueQuery>;

    /// Sales by the first day whose beginning is not before their due time.
    #[pallet::storage]
    pub type DueOn<T: Config> = StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, u64, ()>;

    /// Sales that could not be paid (an account is locked or banned, a
    /// verification ran out), and how often it was tried in vain.
    #[pallet::storage]
    pub type Unpaid<T: Config> = StorageMap<_, Twox64Concat, u64, u8>;

    /// The day the block hook works on.
    #[pallet::storage]
    pub type DueFrom<T: Config> = StorageValue<_, u32>;

    /// Per seller (the first key of the account, see [`First`]): the record
    /// on the ladder of sellers.
    #[pallet::storage]
    pub type Sellers<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Record>;

    /// What a finder of a stolen work gets out of the earnings of its seller
    /// (rule 28, ADR 0192).
    #[derive(
        Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
    )]
    pub struct Reward {
        /// The finder, by the first key of the account.
        pub finder: CoreId,
        /// What they have not had yet.
        pub left: Amount,
        /// When it was decided. Only sales from before count: what comes
        /// later is not held yet, and nobody owes anything (rule 10).
        pub decided: Timestamp,
        /// The case of the registry of works.
        pub case: u64,
    }

    /// Per seller (first key): the rewards that come out of their sales, in
    /// turn.
    #[pallet::storage]
    pub type Rewards<T: Config> = StorageMap<
        _,
        Blake2_128Concat,
        CoreId,
        BoundedVec<Reward, ConstU32<MOST_REWARDS>>,
        ValueQuery,
    >;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// Bought, and held in the buyer's account.
        Bought {
            number: u64,
            buyer: CoreId,
            seller: CoreId,
            order: [u8; 32],
            amount: Amount,
        },
        /// A sale entered a new stage, which ends by itself at `due`.
        Changed {
            number: u64,
            stage: Stage,
            due: Timestamp,
        },
        /// The hash of what the buyer wrote to the decider.
        Complaint { number: u64, reason: [u8; 32] },
        /// The sale could not be settled now: tried again at `due`.
        Postponed { number: u64, due: Timestamp },
        /// The buyer's account was closed under the sale: it ends unpaid.
        BuyerGone { number: u64 },
        /// One sale of many was not settled; `why` is what
        /// [`Pallet::settle`] would have said.
        NotSettled { number: u64, why: DispatchError },
        /// The finder of a stolen work gets up to `amount` out of what is
        /// held for its seller now.
        RewardDue {
            seller: CoreId,
            finder: CoreId,
            amount: Amount,
            case: u64,
        },
        /// `amount` of this sale went to a finder instead of the seller.
        Rewarded {
            number: u64,
            finder: CoreId,
            amount: Amount,
        },
        /// The decider put a violation on the record of a seller.
        Sanctioned { seller: CoreId, sanction: Sanction },
        /// The decider took the last violation back.
        Forgiven { seller: CoreId },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The market is not open (`market.open`).
        Closed,
        /// The price is zero.
        NothingToPay,
        /// The buyer's free Capita do not cover the price.
        NotEnough,
        /// Buyer and seller are the same.
        OwnGoods,
        /// Only a verified person sells, or somebody without an ID what stands
        /// in their 1-cent corner.
        SellerNotVerified,
        /// The seller has not shown an ID: a download, and for no more than
        /// its place in the 1-cent corner allows.
        AboveStep,
        /// The seller may not sell now.
        SellerBanned,
        /// The buyer may not buy now.
        BuyerBanned,
        /// The work is somebody else's, or held.
        NotForSale,
        /// That order is paid already, or was lately.
        OrderTaken,
        /// No such sale.
        UnknownSale,
        /// Not the caller's to do in this sale.
        NotYours,
        /// The sale has ended.
        Ended,
        /// Not possible at this stage.
        WrongStage,
        /// Not payable yet: buyer or seller are locked, or not verified, or the
        /// earnings are still held.
        StillUnpaid,
        /// The caller's account is locked.
        Locked,
        /// The time for it has not come.
        TooEarly,
        /// The time to complain is over.
        TooLate,
        /// No violation on record.
        NoRecord,
        /// A number or time beyond all bounds.
        Overflow,
    }

    impl<T> From<EscrowError> for Error<T> {
        fn from(e: EscrowError) -> Self {
            match e {
                EscrowError::Ended => Self::Ended,
                EscrowError::WrongStage => Self::WrongStage,
                EscrowError::TooEarly => Self::TooEarly,
                EscrowError::TooLate => Self::TooLate,
                EscrowError::Arithmetic(_) => Self::Overflow,
            }
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Buy: `amount` for `item` of `seller` is held in the caller's
        /// account. `order`: the 32 bytes the seller's shop made for this
        /// one order (random, or a hash nobody can guess: the ledger is
        /// public).
        ///
        /// The buyer alone writes all of this. Before it delivers, a shop
        /// compares item, price and way of delivery with its order.
        #[pallet::call_index(0)]
        #[pallet::weight(Pallet::<T>::buy_weight())]
        pub fn buy(
            origin: OriginFor<T>,
            seller: T::AccountId,
            item: [u8; 32],
            order: [u8; 32],
            amount: Amount,
            delivery: Delivery,
        ) -> DispatchResult {
            let buyer = CoreId(ensure_signed(origin)?.into());
            ensure!(T::Open::get(), Error::<T>::Closed);
            ensure!(!amount.is_zero(), Error::<T>::NothingToPay);
            let seller = T::Ledger::resolve(&CoreId(seller.into()));
            ensure!(buyer != seller, Error::<T>::OwnGoods);
            let now = T::Ledger::now();
            let shop = Self::first(&seller);
            if !T::Ledger::verified(&seller) {
                // Rule 36: everyone can sell, in the corner; only the
                // verified receive (`step`).
                let most = T::WithoutId::get()
                    .then(|| T::Goods::corner(&item, &shop))
                    .flatten()
                    .ok_or(Error::<T>::SellerNotVerified)?;
                ensure!(
                    amount <= most && delivery == Delivery::Digital,
                    Error::<T>::AboveStep
                );
            }
            ensure!(
                !T::Ledger::gone(&seller) && Self::allows(&shop, Action::Sell, now),
                Error::<T>::SellerBanned
            );
            ensure!(T::Goods::for_sale(&item, &shop), Error::<T>::NotForSale);
            ensure!(
                Self::allows(&Self::first(&buyer), Action::Buy, now),
                Error::<T>::BuyerBanned
            );
            ensure!(
                T::Ledger::spendable(&buyer) >= amount,
                Error::<T>::NotEnough
            );
            ensure!(
                !Orders::<T>::contains_key(shop, order),
                Error::<T>::OrderTaken
            );
            let sale = Purchase::new(
                buyer,
                seller,
                item,
                order,
                amount,
                delivery,
                &T::Escrow::get(),
                now,
            )
            .map_err(Error::<T>::from)?;
            let number = NextNumber::<T>::get();
            NextNumber::<T>::put(number.checked_add(1).ok_or(Error::<T>::Overflow)?);
            let held = Held::<T>::get(buyer)
                .checked_add(amount)
                .map_err(|_| Error::<T>::Overflow)?;
            Held::<T>::insert(buyer, held);
            Orders::<T>::insert(shop, order, number);
            SalesOf::<T>::insert(buyer, number, ());
            SalesOf::<T>::insert(seller, number, ());
            DueOn::<T>::insert(Self::day_after(sale.due)?, number, ());
            Purchases::<T>::insert(number, sale);
            Self::deposit_event(Event::Bought {
                number,
                buyer,
                seller,
                order,
                amount,
            });
            Ok(())
        }

        /// The seller: "sent", or "the download is ready".
        #[pallet::call_index(1)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn sent(origin: OriginFor<T>, number: u64) -> DispatchResult {
            Self::by_seller(origin, number, Step::Send)
        }

        /// The buyer: "received, all fine". The seller is paid at once; a
        /// complaint of the buyer ends with it.
        #[pallet::call_index(2)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn confirm(origin: OriginFor<T>, number: u64) -> DispatchResult {
            // A thief with the key of a locked account gives nothing away.
            let who = CoreId(ensure_signed(origin.clone())?.into());
            ensure!(T::Ledger::active(&who), Error::<T>::Locked);
            Self::by_buyer(origin, number, Step::Confirm)
        }

        /// The buyer: "something is wrong", before the time is over. What
        /// is wrong goes to the decider outside the ledger; `reason` is its
        /// hash.
        #[pallet::call_index(3)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn complain(origin: OriginFor<T>, number: u64, reason: [u8; 32]) -> DispatchResult {
            Self::by_buyer(origin, number, Step::Complain)?;
            Self::deposit_event(Event::Complaint { number, reason });
            Ok(())
        }

        /// The buyer: "it was not sent in time".
        #[pallet::call_index(4)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn cancel(origin: OriginFor<T>, number: u64) -> DispatchResult {
            Self::by_buyer(origin, number, Step::Cancel)
        }

        /// The seller gives the Capita back, at any time before being paid.
        #[pallet::call_index(5)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn give_back(origin: OriginFor<T>, number: u64) -> DispatchResult {
            Self::by_seller(origin, number, Step::GiveBack)
        }

        /// The decider ends a complaint. `violation`: the goods were not as
        /// described, or junk, and it goes on the seller's record.
        #[pallet::call_index(6)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn decide(
            origin: OriginFor<T>,
            number: u64,
            verdict: Verdict,
            violation: bool,
        ) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            // Who is paid did nothing wrong.
            ensure!(
                !violation || verdict == Verdict::Refund,
                Error::<T>::WrongStage
            );
            let sale = Purchases::<T>::get(number).ok_or(Error::<T>::UnknownSale)?;
            Self::step(number, sale, Step::Decide(verdict))?;
            if violation {
                Self::violation(number)?;
            }
            Ok(())
        }

        /// The decider takes a seller's last violation back: an objection
        /// was right.
        #[pallet::call_index(7)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn forgive(origin: OriginFor<T>, seller: T::AccountId) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            let seller = Self::first(&CoreId(seller.into()));
            let record = Sellers::<T>::get(seller).ok_or(Error::<T>::NoRecord)?;
            let record = record.forgiven();
            if record == Record::CLEAN {
                Sellers::<T>::remove(seller);
            } else {
                Sellers::<T>::insert(seller, record);
            }
            Self::deposit_event(Event::Forgiven { seller });
            Ok(())
        }

        /// Settle a sale whose time is over now, instead of waiting for the
        /// block hook of the next day – also one that is the seller's already
        /// and could not be paid: an account was locked, or the seller had
        /// not shown an ID. Anybody may.
        #[pallet::call_index(8)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn settle(origin: OriginFor<T>, number: u64) -> DispatchResult {
            ensure_signed(origin)?;
            Self::settle_one(number)
        }

        /// The decider finds a violation in a complaint the seller ended by
        /// giving the Capita back: paying off whoever complains does not
        /// keep the record clean. While the sale is readable, once.
        #[pallet::call_index(9)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn sanction(origin: OriginFor<T>, number: u64) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            Self::violation(number)
        }

        /// Settle many sales, each as [`Pallet::settle`] would: what a seller
        /// sends who has just shown an ID. One that cannot be settled is
        /// named in an event and stops none of the others.
        #[pallet::call_index(10)]
        #[pallet::weight(Pallet::<T>::step_weight()
            .saturating_mul(u64::try_from(numbers.len()).unwrap_or(u64::MAX).max(1)))]
        pub fn settle_many(
            origin: OriginFor<T>,
            numbers: BoundedVec<u64, ConstU32<MOST_AT_ONCE>>,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            for number in numbers {
                if let Err(why) = with_storage_layer(|| Self::settle_one(number)) {
                    Self::deposit_event(Event::NotSettled { number, why });
                }
            }
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        fn by_buyer(origin: OriginFor<T>, number: u64, step: Step) -> DispatchResult {
            let who = CoreId(ensure_signed(origin)?.into());
            let sale = Purchases::<T>::get(number).ok_or(Error::<T>::UnknownSale)?;
            ensure!(T::Ledger::resolve(&sale.buyer) == who, Error::<T>::NotYours);
            Self::step(number, sale, step)
        }

        fn by_seller(origin: OriginFor<T>, number: u64, step: Step) -> DispatchResult {
            let who = CoreId(ensure_signed(origin)?.into());
            let sale = Purchases::<T>::get(number).ok_or(Error::<T>::UnknownSale)?;
            ensure!(
                T::Ledger::resolve(&sale.seller) == who,
                Error::<T>::NotYours
            );
            // A thief with the key of a locked account gives nothing away.
            ensure!(T::Ledger::active(&who), Error::<T>::Locked);
            Self::step(number, sale, step)
        }

        /// The first key `account` ever had: its name for what outlasts
        /// every new key. One person has one account for good, so nobody
        /// gets another.
        pub fn first(account: &CoreId) -> CoreId {
            First::<T>::get(account).unwrap_or(*account)
        }

        /// Whether an account, named by its [`Pallet::first`] key, may do
        /// `action` now: neither the ladder of sellers nor another one
        /// forbids it.
        pub fn allows(first: &CoreId, action: Action, now: Timestamp) -> bool {
            Sellers::<T>::get(first).is_none_or(|record| record.allows(action, now))
                && T::Goods::allows(first, action, now)
        }

        /// `account` (first key) has shown an ID: violations of the time
        /// before are the person's now, and their bans begin (ADR 0153).
        pub fn known(account: &CoreId) {
            let Some(record) = Sellers::<T>::get(account) else {
                return;
            };
            if let Ok(record) = record.known_from(T::Seller::get(), T::Ledger::now()) {
                Sellers::<T>::insert(account, record);
            }
        }

        /// The person behind `account` moves here from another one, `person`
        /// (first keys): one person, one record.
        pub fn joined(person: &CoreId, account: &CoreId) {
            Self::known(account);
            let Some(more) = Sellers::<T>::take(account) else {
                return;
            };
            let (ladder, now) = (T::Seller::get(), T::Ledger::now());
            Sellers::<T>::mutate(person, |record| {
                *record = Some(record.unwrap_or(Record::CLEAN).with(&more, ladder, now));
            });
        }

        /// The most [`Pallet::known`] or [`Pallet::joined`] costs.
        pub fn known_weight() -> Weight {
            T::DbWeight::get().reads_writes(3, 3)
        }

        /// Puts the violation found in a sale on the seller's record.
        fn violation(number: u64) -> DispatchResult {
            let sale = Purchases::<T>::get(number).ok_or(Error::<T>::UnknownSale)?;
            Purchases::<T>::insert(number, sale.violated().map_err(Error::<T>::from)?);
            let seller = Self::first(&sale.seller);
            let mut record = Sellers::<T>::get(seller).unwrap_or(Record::CLEAN);
            let sanction = record
                .apply(T::Seller::get(), Offence::NotAsDescribed, T::Ledger::now())
                .map_err(|_| Error::<T>::Overflow)?;
            Sellers::<T>::insert(seller, record);
            Self::deposit_event(Event::Sanctioned { seller, sanction });
            Ok(())
        }

        /// What is due by its time, or already the seller's.
        fn settle_one(number: u64) -> DispatchResult {
            let sale = Purchases::<T>::get(number).ok_or(Error::<T>::UnknownSale)?;
            if sale.stage != Stage::Accepted {
                return Self::time_up(number);
            }
            // Its time was over long ago: `due` is only the next try.
            let due = T::Ledger::now();
            Self::write(number, &sale, Purchase { due, ..sale })?;
            Self::time_up(number)?;
            // Refused as a whole: asking uses up none of the ledger's tries.
            ensure!(
                Purchases::<T>::get(number).is_none_or(|s| s.stage != Stage::Accepted),
                Error::<T>::StillUnpaid
            );
            Ok(())
        }

        /// One step of a sale, with the money that moves in it.
        fn step(number: u64, sale: Purchase, step: Step) -> DispatchResult {
            let free = T::Goods::free_from(&sale.item);
            let now = T::Ledger::now();
            let shop = Self::first(&sale.seller);
            let rules = T::Escrow::get();
            let mut next = sale
                .after(step, &rules, free, now)
                .map_err(Error::<T>::from)?;
            if next.stage == Stage::Paid {
                let seller = T::Ledger::resolve(&sale.seller);
                if T::Goods::taken(&sale.item, &shop) {
                    // Nobody is paid for somebody else's work.
                    next = sale
                        .after(Step::GiveBack, &rules, None, now)
                        .map_err(Error::<T>::from)?;
                } else if !T::Ledger::receives(&seller) {
                    // Everyone can sell, only the verified receive (rule 36).
                    next = sale
                        .without_id(T::ShowIdWithin::get(), &rules, now)
                        .map_err(Error::<T>::from)?;
                    // The ID came in time, only the hold of a new member
                    // still runs: that takes nothing from the seller.
                    if next.stage == Stage::Refunded && T::Ledger::known(&seller) {
                        next = sale
                            .unpaid(Duration::from_secs(0), now)
                            .map_err(Error::<T>::from)?;
                        Self::count(number, &sale, &shop);
                        return Self::again(number, &sale, next);
                    }
                }
            }
            if next.stage == Stage::Sent && sale.delivery == Delivery::Digital {
                T::Goods::sent(&sale.item, &shop, sale.amount);
            }
            if matches!(next.stage, Stage::Accepted | Stage::Paid) {
                Self::count(number, &sale, &shop);
            }
            // No fault of buyer or seller: nothing happens until it can.
            ensure!(
                next.stage != Stage::Paid || T::Ledger::ready(),
                Error::<T>::TooEarly
            );
            // Refused: an account is locked, or its verification ran out.
            // The hold stays, and so does the word that the seller is paid.
            if next.stage == Stage::Paid
                && with_storage_layer(|| Self::pay(number, &sale, &shop)).is_err()
            {
                next = sale
                    .unpaid(Duration::from_secs(0), now)
                    .map_err(Error::<T>::from)?;
                return Self::again(number, &sale, next);
            }
            Unpaid::<T>::remove(number);
            if next.stage == Stage::Paid {
                PaidBy::<T>::mutate(|paid| {
                    let [digital, pick_up, shipping] = paid;
                    let sum = match sale.delivery {
                        Delivery::Digital => digital,
                        Delivery::PickUp => pick_up,
                        Delivery::Shipping => shipping,
                    };
                    *sum = sum.saturating_add(1);
                });
            }
            if next.stage == Stage::Refunded {
                Self::release(&T::Ledger::resolve(&sale.buyer), sale.amount);
                // Nobody paid this order: somebody else may.
                Orders::<T>::remove(shop, sale.order);
                if sale.stage == Stage::Accepted {
                    let buyer = T::Ledger::resolve(&sale.buyer);
                    T::Goods::returned(&shop, &Self::first(&buyer), number);
                }
            }
            Self::write(number, &sale, next)?;
            Self::deposit_event(Event::Changed {
                number,
                stage: next.stage,
                due: next.due,
            });
            Ok(())
        }

        /// The goods are the buyer's for good: a sale of the corner may open
        /// the seller's next place, once per verified buyer.
        fn count(number: u64, sale: &Purchase, shop: &CoreId) {
            let buyer = T::Ledger::resolve(&sale.buyer);
            if sale.stage != Stage::Accepted && T::Ledger::verified(&buyer) {
                T::Goods::bought(&sale.item, shop, &Self::first(&buyer), sale.amount, number);
            }
        }

        /// `next` could not be settled now. The ledger tries again, each time
        /// after a longer wait ([`Purchase::patience`]); whoever does not
        /// want to wait asks ([`Pallet::settle`]). The Capita stay held.
        fn again(number: u64, old: &Purchase, next: Purchase) -> DispatchResult {
            let tries = Unpaid::<T>::get(number).unwrap_or(0);
            let due = T::Ledger::now()
                .checked_add(Purchase::patience(tries))
                .map_err(|_| Error::<T>::Overflow)?;
            Self::write(number, old, Purchase { due, ..next })?;
            Unpaid::<T>::insert(number, tries.saturating_add(1));
            Self::deposit_event(if next.stage == old.stage {
                Event::Postponed { number, due }
            } else {
                let stage = next.stage;
                Event::Changed { number, stage, due }
            });
            Ok(())
        }

        /// Pays a sale out of its hold: a finder's reward first, the rest to
        /// the seller.
        fn pay(number: u64, sale: &Purchase, shop: &CoreId) -> DispatchResult {
            let buyer = T::Ledger::resolve(&sale.buyer);
            let seller = T::Ledger::resolve(&sale.seller);
            Self::release(&buyer, sale.amount);
            let rewarded = Self::pay_finder(number, sale, shop, &buyer);
            let rest = sale
                .amount
                .checked_sub(rewarded)
                .map_err(|_| Error::<T>::Overflow)?;
            if rest.is_zero() {
                return Ok(());
            }
            T::Ledger::pay(buyer, seller, rest)?;
            if T::CountSales::get() {
                T::Ledger::sold(buyer, seller, sale.item, rest);
            }
            Ok(())
        }

        /// What the next finder gets of a sale that is being paid. One sale
        /// pays one finder at most, so that every sale costs the ledger the
        /// same. Whoever had their turn stands at the end of the line, paid or
        /// not. An account that is locked now costs the next one nothing: two
        /// are asked.
        fn pay_finder(number: u64, sale: &Purchase, shop: &CoreId, buyer: &CoreId) -> Amount {
            let mut rewards = Rewards::<T>::get(shop);
            let mut rewarded = Amount::ZERO;
            for _ in 0..2 {
                let Some(at) = rewards.iter().position(|r| sale.bought <= r.decided) else {
                    break;
                };
                let mut reward = rewards.remove(at);
                let part = reward.left.min(sale.amount);
                let finder = T::Ledger::resolve(&reward.finder);
                // A buyer who found it keeps that part of the price.
                let paid = finder == *buyer
                    || with_storage_layer(|| T::Ledger::pay(*buyer, finder, part)).is_ok();
                if paid {
                    rewarded = part;
                    reward.left = reward.left.checked_sub(part).unwrap_or(Amount::ZERO);
                    Self::deposit_event(Event::Rewarded {
                        number,
                        finder,
                        amount: part,
                    });
                }
                if !reward.left.is_zero() && !T::Ledger::gone(&finder) {
                    let _ = rewards.try_push(reward);
                }
                if paid {
                    break;
                }
            }
            Self::keep_rewards(shop, rewards);
            rewarded
        }

        fn keep_rewards(shop: &CoreId, rewards: BoundedVec<Reward, ConstU32<MOST_REWARDS>>) {
            if rewards.is_empty() {
                Rewards::<T>::remove(shop);
            } else {
                Rewards::<T>::insert(shop, rewards);
            }
        }

        /// `finder` found a stolen work of `seller` (first keys): up to
        /// `amount` of every sale from before that is still to be paid.
        pub fn owe(seller: &CoreId, finder: &CoreId, amount: Amount, case: u64) {
            let mut rewards = Rewards::<T>::get(seller);
            if rewards.is_full() {
                // The oldest: most of its sales are settled by now.
                let oldest = rewards.iter().enumerate().min_by_key(|(_, r)| r.decided);
                if let Some(at) = oldest.map(|(at, _)| at) {
                    rewards.remove(at);
                }
            }
            let _ = rewards.try_push(Reward {
                finder: *finder,
                left: amount,
                decided: T::Ledger::now(),
                case,
            });
            Self::keep_rewards(seller, rewards);
            Self::deposit_event(Event::RewardDue {
                seller: *seller,
                finder: *finder,
                amount,
                case,
            });
        }

        /// That `case` was decided otherwise after all: what is not paid yet
        /// stays the seller's.
        pub fn withdraw(seller: &CoreId, case: u64) {
            let mut rewards = Rewards::<T>::get(seller);
            rewards.retain(|reward| reward.case != case);
            Self::keep_rewards(seller, rewards);
        }

        /// The most [`Pallet::owe`] or [`Pallet::withdraw`] costs.
        pub fn reward_weight() -> Weight {
            T::DbWeight::get().reads_writes(2, 1)
        }

        /// The time of a sale is over.
        fn time_up(number: u64) -> DispatchResult {
            let sale = Purchases::<T>::get(number).ok_or(Error::<T>::UnknownSale)?;
            ensure!(sale.due <= T::Ledger::now(), Error::<T>::TooEarly);
            if !sale.stage.open() {
                Self::forget(number, &sale);
                return Ok(());
            }
            if T::Ledger::gone(&T::Ledger::resolve(&sale.buyer)) {
                // Closed by the authority: nothing is left that was held.
                Self::forget(number, &sale);
                Self::deposit_event(Event::BuyerGone { number });
                return Ok(());
            }
            if T::Ledger::gone(&T::Ledger::resolve(&sale.seller)) {
                return Self::step_back(number, sale);
            }
            Self::step(number, sale, Step::TimeUp)
        }

        /// Nobody is left to be paid: the buyer has the Capita back.
        fn step_back(number: u64, sale: Purchase) -> DispatchResult {
            Self::step(number, sale, Step::GiveBack)
        }

        /// Stores a sale and sorts it under its new due day.
        fn write(number: u64, old: &Purchase, new: Purchase) -> DispatchResult {
            DueOn::<T>::remove(Self::day_after(old.due)?, number);
            DueOn::<T>::insert(Self::day_after(new.due)?, number, ());
            Purchases::<T>::insert(number, new);
            Ok(())
        }

        fn forget(number: u64, sale: &Purchase) {
            Purchases::<T>::remove(number);
            Unpaid::<T>::remove(number);
            // A refunded sale gave its order free; another may have it now.
            if sale.stage != Stage::Refunded {
                Orders::<T>::remove(Self::first(&sale.seller), sale.order);
            }
            SalesOf::<T>::remove(sale.buyer, number);
            SalesOf::<T>::remove(sale.seller, number);
            if let Ok(day) = Self::day_after(sale.due) {
                DueOn::<T>::remove(day, number);
            }
        }

        /// `amount` is no longer held in `buyer`.
        fn release(buyer: &CoreId, amount: Amount) {
            let left = Held::<T>::get(buyer)
                .checked_sub(amount)
                .unwrap_or(Amount::ZERO);
            if left.is_zero() {
                Held::<T>::remove(buyer);
            } else {
                Held::<T>::insert(buyer, left);
            }
        }

        /// The first day that begins at `due` or later.
        fn day_after(due: Timestamp) -> Result<u32, Error<T>> {
            u32::try_from(due.secs().div_ceil(DAY)).map_err(|_| Error::<T>::Overflow)
        }

        /// What `account` holds back for its purchases.
        pub fn held(account: &CoreId) -> Amount {
            Held::<T>::get(account)
        }

        /// `from` moved to the new key `to`: the holds follow.
        pub fn moved(from: &CoreId, to: &CoreId) {
            let held = Held::<T>::take(from);
            if !held.is_zero() {
                let sum = Held::<T>::get(to).checked_add(held);
                // Beyond all money: cannot be, each hold was covered.
                Held::<T>::insert(to, sum.unwrap_or(Amount::from_cents(u64::MAX)));
            }
            Before::<T>::insert(to, from);
            First::<T>::insert(to, Self::first(from));
        }

        /// `account` was closed: nothing is held in it any more. Its sales
        /// end when their time is up.
        pub fn closed(account: &CoreId) {
            Held::<T>::remove(account);
        }

        /// The most [`Pallet::held`], [`Pallet::moved`] or
        /// [`Pallet::closed`] costs.
        pub fn weight() -> Weight {
            T::DbWeight::get().reads_writes(3, 4)
        }

        /// Rounded up from what was measured on the runtime
        /// (`runtime/src/costs.rs`, ADR 0082): the ledger's view of both
        /// accounts, the two records, the order, the number and the hold
        /// read; eight entries written.
        pub fn buy_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(16, 8)
                .saturating_add(T::Goods::weight().saturating_mul(2))
                .saturating_add(T::Goods::item_weight())
                .saturating_add(Weight::from_parts(620_000_000, 6_656))
        }

        /// Like [`Pallet::buy_weight`]: the sale, both
        /// accounts, the hold and the record read, up to six entries
        /// written, and three payments: the seller's, and two finders asked.
        pub fn step_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(24, 14)
                .saturating_add(T::Goods::item_weight())
                .saturating_add(Weight::from_parts(300_000_000, 5_120))
                .saturating_add(T::Ledger::pay_weight().saturating_mul(3))
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        /// Settles what is due: at most [`SETTLED_PER_BLOCK`] sales.
        fn on_initialize(_: BlockNumberFor<T>) -> Weight {
            let look = T::DbWeight::get().reads(3);
            let now = T::Ledger::now();
            let Ok(today) = u32::try_from(now.secs() / DAY) else {
                return look;
            };
            // No clock yet, or the ledger still catches up after a halt.
            if today == 0 || !T::Ledger::ready() {
                return look;
            }
            let mut spent = look;
            let start = DueFrom::<T>::get();
            let mut day = start.unwrap_or(today);
            let (mut left, mut days) = (SETTLED_PER_BLOCK, DAYS_PER_BLOCK);
            while day <= today && left > 0 && days > 0 {
                spent = spent.saturating_add(T::DbWeight::get().reads(1));
                let Some(number) = DueOn::<T>::iter_key_prefix(day).next() else {
                    day = day.saturating_add(1);
                    days = days.saturating_sub(1);
                    continue;
                };
                left = left.saturating_sub(1);
                spent = spent.saturating_add(Self::step_weight());
                if with_storage_layer(|| Self::time_up(number)).is_err() {
                    Self::postpone(day, number);
                }
            }
            if start != Some(day) {
                DueFrom::<T>::put(day);
                spent = spent.saturating_add(T::DbWeight::get().writes(1));
            }
            spent
        }

        #[cfg(feature = "try-runtime")]
        fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    impl<T: Config> Pallet<T> {
        /// A sale could not be settled today, for a reason nobody foresaw.
        /// Again later; the Capita stay held.
        fn postpone(day: u32, number: u64) {
            DueOn::<T>::remove(day, number);
            if let Some(sale) = Purchases::<T>::get(number) {
                let _ = with_storage_layer(|| Self::again(number, &sale, sale));
            }
        }

        /// The holds are the sums of the running sales, and every sale is
        /// sorted under its order, its two accounts and its due day.
        pub fn do_try_state() -> Result<(), &'static str> {
            let mut held = alloc::collections::BTreeMap::<CoreId, u128>::new();
            let (mut sales, mut orders) = (0_usize, 0_usize);
            for (number, sale) in Purchases::<T>::iter() {
                sales = sales.saturating_add(1);
                if number >= NextNumber::<T>::get() {
                    return Err("a sale with a number still to come");
                }
                if sale.stage != Stage::Refunded {
                    orders = orders.saturating_add(1);
                    if Orders::<T>::get(Self::first(&sale.seller), sale.order) != Some(number) {
                        return Err("a sale not found under its order");
                    }
                }
                if !SalesOf::<T>::contains_key(sale.buyer, number)
                    || !SalesOf::<T>::contains_key(sale.seller, number)
                {
                    return Err("a sale not found under its accounts");
                }
                let day = Self::day_after(sale.due).map_err(|_| "a due time beyond bounds")?;
                if !DueOn::<T>::contains_key(day, number) {
                    return Err("a sale not found under its due day");
                }
                let buyer = T::Ledger::resolve(&sale.buyer);
                if sale.stage.open() && !T::Ledger::gone(&buyer) {
                    let sum = held.entry(buyer).or_default();
                    *sum = sum.saturating_add(u128::from(sale.amount.cents()));
                }
            }
            if Orders::<T>::iter().count() != orders || DueOn::<T>::iter().count() != sales {
                return Err("an order or a due day without its sale");
            }
            for number in Unpaid::<T>::iter_keys() {
                if Purchases::<T>::get(number).is_none_or(|sale| !sale.stage.open()) {
                    return Err("tries kept of a sale that is over");
                }
            }
            let kept: alloc::collections::BTreeMap<CoreId, u128> = Held::<T>::iter()
                .map(|(account, amount)| (account, u128::from(amount.cents())))
                .collect();
            if Rewards::<T>::iter_values()
                .any(|list| list.is_empty() || list.iter().any(|r| r.left.is_zero()))
            {
                return Err("a reward of nothing");
            }
            if kept != held {
                return Err("what is held differs from the running sales");
            }
            Ok(())
        }
    }
}
