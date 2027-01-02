// SPDX-License-Identifier: AGPL-3.0-only
//! What the market reads from the ledger. Hosts ask the node beside them,
//! phones their own light client; both decide for themselves, so a host
//! that lets anything through changes nothing for a buyer.

use std::sync::Arc;

use capita_chat::chain::ChainView as _;
use capita_chat::check::Dalek;
use capita_chat::Denied;
use capita_chat_net::live::{
    entry, entry2, read, twox64_entry, value, LiveChain, ReadRules, Source,
};
use capita_chat_net::Clock;
use capita_core::account::{AccountState, AccountStatus};
use capita_core::escrow::Purchase;
use capita_core::types::Timestamp;
use capita_goods::sanction::{Action, Record};
use capita_keys::check::verify_proof;
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{Decode, Encode};

use crate::hearing::{Desk, Hearing, Subject};
use crate::offer::{Kind, Offer};
use crate::report::Slip;
use crate::rules::MarketRules;
use crate::shelf::SignedShelf;
use crate::word::{Says, Word};
use crate::{Account, Fault, Hash};

/// The answer about a reported offer that takes it down
/// (`runtime/src/deciders.rs`, `Quarrels`).
const TAKEN_DOWN: u8 = 1;

/// A work in the registry, as `pallet-capita-works` writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Decode, Encode)]
pub struct Work {
    /// Who registered it, by the first key of the account.
    pub seller: Account,
    /// When it was offered: the date that counts.
    pub registered: Timestamp,
    /// The hash of its prints.
    pub prints: [u8; 32],
    /// Found to be somebody else's.
    pub stolen: bool,
}

/// Works sold together, as `pallet-capita-works` writes them.
#[derive(Clone, Debug, PartialEq, Eq, Decode, Encode)]
pub struct Package {
    /// Whose, by the first key of the account.
    pub seller: Account,
    /// The works, in ascending order.
    pub works: Vec<[u8; 32]>,
}

/// A case, as `pallet-capita-deciders` writes it. People are named by the
/// first key their account ever had.
#[derive(Clone, Debug, PartialEq, Eq, Decode, Encode)]
pub struct Case {
    /// The shift it was opened in.
    pub opened: u32,
    /// Verified members then.
    pub places: u32,
    /// The hash of what whoever opened it wrote.
    pub file: [u8; 32],
    /// Who never decides it.
    pub parties: Vec<Account>,
    /// How many answers there are.
    pub answers: u8,
    /// Seats of the jury; 0 = the board decides.
    pub seats: u8,
    /// Rounds in which silent members were replaced.
    pub round: u8,
    /// Who was drawn, or who of the board answered, and what they said.
    pub votes: Vec<(Account, Option<u8>)>,
    /// The shift since which a seat is free.
    pub free_since: u32,
    /// The shift something happens in by itself.
    pub due: u32,
    /// The shift in which the board takes over at the latest.
    pub last: u32,
    /// Whose open cases it counts among.
    pub by: Option<Account>,
}

/// Who sells, as [`Ledger::seller`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seller {
    /// The first key of the account.
    pub first: Account,
    /// Has not shown an ID (rule 36): sells in the 1-cent corner alone.
    pub without_id: bool,
}

/// The ledger as the market asks it.
pub struct Ledger {
    source: Arc<dyn Source>,
    chain: LiveChain,
    clock: Clock,
}

impl core::fmt::Debug for Ledger {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Ledger").finish_non_exhaustive()
    }
}

/// A break of the node is no answer.
fn asked<T>(answer: Result<T, String>) -> Result<T, Fault> {
    answer.map_err(|e| {
        tracing::warn!("the ledger was not read: {e}");
        Fault::NotNow
    })
}

impl Ledger {
    /// A view on `source`; the seconds are the rules' (`chat.chain_*`).
    #[must_use]
    pub fn new(source: Arc<dyn Source>, clock: Clock, fresh_secs: u32, stale_secs: u32) -> Self {
        // Any verified person deals here, whatever showed who they are, and
        // of any age (the family rules hold on the chain).
        let rules = ReadRules {
            fresh_secs,
            stale_secs,
            document_level: 1,
            adult_age: 0,
        };
        Self {
            chain: LiveChain::new(source.clone(), clock.clone(), rules),
            source,
            clock,
        }
    }

    /// Now, in seconds since 1970-01-01.
    #[must_use]
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    /// The first key an account ever had: paid orders, violations and works
    /// are kept under it.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn first(&self, account: &Account) -> Result<Account, Fault> {
        let first = asked(read(&*self.source, entry("Market", "First", account)).await)?;
        Ok(first.unwrap_or(*account))
    }

    /// Whether the account may sell (rules 21, 27, 36): a verified person,
    /// in their one account, not locked, no selling ban from the market or
    /// the copyright ladder. While `rules` let people sell without an ID
    /// (`market.corner.without_id`), also an account nobody has shown one
    /// for: in the 1-cent corner.
    ///
    /// # Errors
    /// [`Fault::MayNotSell`], [`Fault::NotNow`].
    pub async fn seller(&self, account: &Account, rules: &MarketRules) -> Result<Seller, Fault> {
        self.chain.refresh(*account).await;
        if !self.chain.knows(account) {
            return Err(Fault::NotNow);
        }
        let now = self.now();
        let today = u32::try_from(now.checked_div(86_400).unwrap_or(0)).unwrap_or(u32::MAX);
        let without_id = match capita_chat::rights::may_post(&self.chain, account, today) {
            // A ban of the chat is none of the market.
            Ok(_) | Err(Denied::PostingBan { .. }) => false,
            Err(Denied::NotVerified) if rules.corner.without_id => true,
            Err(_) => return Err(Fault::MayNotSell),
        };
        // A new member sells as the ledger lets them: freely from the claim on
        // that ends the hold.
        let state: Option<AccountState> =
            asked(read(&*self.source, entry("Capita", "Accounts", account)).await)?;
        let in_hold = state.is_some_and(|s| s.held_until.is_some());
        if in_hold && !rules.corner.without_id {
            return Err(Fault::MayNotSell);
        }
        let without_id = without_id || in_hold;
        let first = self.first(account).await?;
        for (pallet, item) in [("Market", "Sellers"), ("Works", "Records")] {
            let record: Option<Record> =
                asked(read(&*self.source, entry(pallet, item, &first)).await)?;
            if record.is_some_and(|r| !r.allows(Action::Sell, Timestamp::from_secs(now))) {
                return Err(Fault::MayNotSell);
            }
        }
        Ok(Seller { first, without_id })
    }

    /// Whether a shelf is its seller's: signed by a key the account has
    /// now, and the account may sell.
    ///
    /// # Errors
    /// What does not hold.
    pub async fn shelf(
        &self,
        signed: &SignedShelf,
        rules: &MarketRules,
        audience: &Audience,
    ) -> Result<Seller, Fault> {
        let s = &signed.shelf;
        let seller = self.seller(&s.account, rules).await?;
        let challenge = s.challenge(audience)?;
        let info = self.chain.account(&s.account).ok_or(Fault::NotNow)?;
        self.signed(&info.keys, &s.signer, &challenge, &signed.proof)?;
        Ok(seller)
    }

    /// Whether one of these keys signed `challenge`.
    fn signed(
        &self,
        keys: &[DeviceKey],
        signer: &DeviceKey,
        challenge: &[u8; 32],
        proof: &Proof,
    ) -> Result<(), Fault> {
        if !keys.contains(signer) {
            return Err(Fault::KeyNotOnAccount);
        }
        // Read with an account before.
        let trusted = self.chain.trusted().ok_or(Fault::NotNow)?;
        verify_proof::<Dalek>(signer, challenge, proof, &trusted.relying_parties, |o| {
            trusted.origins.iter().any(|t| t.as_slice() == o)
        })
        .map_err(|_| Fault::BadSignature)
    }

    /// Whether the person `of` an account says this, on whichever of their
    /// phones and accounts: signed by a key the account of the word has now,
    /// and both accounts began as the same one.
    ///
    /// Who asks for something needs an account in use: one that moved to a
    /// new phone, or was locked, keeps its keys on the ledger, and they may be
    /// a thief's. (To give is not to ask: the old phone may, after a move.)
    /// All of it is read anew, for what is given on such a word cannot be
    /// taken back.
    ///
    /// # Errors
    /// What does not hold: [`Fault::OtherPurchase`] („person"),
    /// [`Fault::KeyNotOnAccount`], [`Fault::BadSignature`].
    pub async fn says(&self, word: &Word, of: &Account, audience: &Audience) -> Result<(), Fault> {
        let who = &word.account;
        if !self.same_person(who, of).await? {
            return Err(Fault::OtherPurchase("person"));
        }
        let state: Option<AccountState> =
            asked(read(&*self.source, entry("Capita", "Accounts", who)).await)?;
        let in_use = state.is_some_and(|s| s.status == AccountStatus::Active);
        if !in_use && word.says != Says::Give {
            return Err(Fault::KeyNotOnAccount);
        }
        let keys: Option<Vec<DeviceKey>> =
            asked(read(&*self.source, entry("Keys", "Keys", who)).await)?;
        // For the origins a passkey may sign at.
        self.chain.refresh(*who).await;
        let proof = word.proof.as_ref().ok_or(Fault::BadSignature)?;
        let challenge = word.challenge(audience)?;
        self.signed(&keys.unwrap_or_default(), &word.signer, &challenge, proof)
    }

    /// Whether two accounts are one that moved to another key.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn same_person(&self, a: &Account, b: &Account) -> Result<bool, Fault> {
        Ok(a == b || self.first(a).await? == self.first(b).await?)
    }

    /// Whether an offer has just the works the registry has under its name;
    /// one that is no package has none.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn is_as_registered(&self, offer: &Offer) -> Result<bool, Fault> {
        let package: Option<Package> =
            asked(read(&*self.source, entry("Works", "Packages", &offer.id)).await)?;
        let mut works = offer.parts.clone();
        works.sort_unstable();
        Ok(package.map_or_else(Vec::new, |p| p.works) == works)
    }

    /// Whether the registry lets this seller sell the offer: a
    /// digital work has to be registered as theirs (rules 27, 28), and what
    /// is no digital work must not carry the id of one. The ledger itself
    /// takes any id it does not know (ADR 0058), so this check is what keeps
    /// unregistered works out.
    ///
    /// A package has to be registered with just these works. Whether each of
    /// them is still the seller's is asked for its own offer, which is on the
    /// same shelf ([`Offer::goes_with`]), and by the ledger at the purchase.
    ///
    /// A listening ticket is no work: the registry must not know its id, or
    /// a ticket would sell under the name of one. What can be heard with it is
    /// asked for each song ([`Ledger::heard`]).
    ///
    /// Who has shown no ID offers nothing outside the 1-cent corner, and a
    /// work stands there on the place the ledger names (ADR 0153).
    ///
    /// # Errors
    /// [`Fault::NotRegistered`], [`Fault::MayNotSell`], [`Fault::Field`]
    /// („corner"), [`Fault::NotNow`].
    pub async fn work(&self, offer: &Offer, seller: &Seller) -> Result<(), Fault> {
        let first = &seller.first;
        if seller.without_id && offer.corner.is_none() {
            return Err(Fault::MayNotSell);
        }
        if offer.corner.is_some() && !offer.is_package() {
            let place: Option<u16> =
                asked(read(&*self.source, entry2("Works", "Places", first, &offer.id)).await)?;
            if place != offer.corner {
                return Err(Fault::Field("corner"));
            }
        }
        let no_work = offer.kind != Kind::Work || offer.is_ticket();
        let package: Option<Package> = if no_work || offer.is_package() {
            asked(read(&*self.source, entry("Works", "Packages", &offer.id)).await)?
        } else {
            None
        };
        if offer.is_package() {
            let mut works = offer.parts.clone();
            works.sort_unstable();
            return if package.is_some_and(|p| p.seller == *first && p.works == works) {
                Ok(())
            } else {
                Err(Fault::NotRegistered)
            };
        }
        let work: Option<Work> =
            asked(read(&*self.source, entry("Works", "Works", &offer.id)).await)?;
        let fine = match (no_work, work) {
            (false, Some(w)) => {
                let case: Option<u64> =
                    asked(read(&*self.source, entry2("Works", "CaseOf", first, &offer.id)).await)?;
                w.seller == *first && !w.stolen && case.is_none()
            }
            (false, None) | (true, Some(_)) => false,
            (true, None) => package.is_none(),
        };
        if fine {
            Ok(())
        } else {
            Err(Fault::NotRegistered)
        }
    }

    /// Whether a song can be heard with a ticket: it is for sale, nothing is
    /// open about it, and it stands in the registry for `hold` seconds. The
    /// earnings of a new work wait so long, in case it is somebody else's;
    /// those of a ticket do not wait, so new works are left out.
    ///
    /// # Errors
    /// As [`Ledger::work`]; [`Fault::Ticket`] („new").
    pub async fn heard(&self, offer: &Offer, seller: &Seller, hold: u64) -> Result<(), Fault> {
        self.work(offer, seller).await?;
        let work: Option<Work> =
            asked(read(&*self.source, entry("Works", "Works", &offer.id)).await)?;
        let since = work.ok_or(Fault::NotRegistered)?.registered.secs();
        if since.saturating_add(hold) > self.now() {
            return Err(Fault::Ticket("new"));
        }
        Ok(())
    }

    /// Whether those who decide took this version of an offer down. It is
    /// final: the ledger hears no second case about it.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn struck(&self, offer: &Hash) -> Result<bool, Fault> {
        let at = twox64_entry("Deciders", "Offers", offer);
        let said: Option<u8> = asked(read(&*self.source, at).await)?;
        Ok(said == Some(TAKEN_DOWN))
    }

    /// The registry agrees with an offer, and nobody took it down.
    async fn stands(&self, offer: &Offer, seller: &Seller) -> Result<(), Fault> {
        if self.struck(&offer.hash()?).await? {
            return Err(Fault::Gone);
        }
        self.work(offer, seller).await
    }

    /// The same for several offers of one seller, all asked at once.
    ///
    /// # Errors
    /// As [`Ledger::work`]; [`Fault::Gone`].
    pub async fn works(
        &self,
        seller: &Seller,
        offers: impl Iterator<Item = &Offer>,
    ) -> Result<(), Fault> {
        let asked = offers.map(|o| self.stands(o, seller));
        n0_future::try_join_all(asked).await.map(|_| ())
    }

    /// The purchase that pays an order, if it is on the ledger.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn purchase(
        &self,
        seller: &Account,
        order: &[u8; 32],
    ) -> Result<Option<(u64, Purchase)>, Fault> {
        let first = self.first(seller).await?;
        let number: Option<u64> =
            asked(read(&*self.source, entry2("Market", "Orders", &first, order)).await)?;
        let Some(number) = number else {
            return Ok(None);
        };
        let at = twox64_entry("Market", "Purchases", &number.to_le_bytes());
        let sale: Option<Purchase> = asked(read(&*self.source, at).await)?;
        Ok(sale.map(|s| (number, s)))
    }

    /// An open case: who quarrels, who decides, and what was written.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn hearing(&self, subject: &Subject) -> Result<Option<Hearing>, Fault> {
        let key = subject.encode();
        let case: Option<Case> =
            asked(read(&*self.source, entry("Deciders", "Cases", &key)).await)?;
        let Some(case) = case else { return Ok(None) };
        let said = asked(read(&*self.source, entry("Deciders", "Said", &key)).await)?;
        let jury = case.seats > 0;
        let readers = if jury {
            case.votes.iter().map(|(who, _)| *who).collect()
        } else {
            let mut board = self.board().await?;
            board.retain(|who| !case.parties.contains(who));
            board
        };
        Ok(Some(Hearing {
            parties: case.parties,
            readers,
            jury,
            said: said.unwrap_or_default(),
        }))
    }

    /// The members of the board.
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn board(&self) -> Result<Vec<Account>, Fault> {
        let board = asked(read(&*self.source, value("Deciders", "Board")).await)?;
        Ok(board.unwrap_or_default())
    }

    /// The desk of a person (the first key of their account).
    ///
    /// # Errors
    /// [`Fault::NotNow`].
    pub async fn desk(&self, person: &Account) -> Result<Option<Desk>, Fault> {
        asked(read(&*self.source, entry("Deciders", "Desks", person)).await)
    }

    /// Who reports: signed by a key of their account? Answers whether the
    /// account is in use – the key of a locked one says nothing new – and
    /// whether a verified person stands behind it.
    ///
    /// # Errors
    /// [`Fault::KeyNotOnAccount`], [`Fault::BadSignature`], [`Fault::NotNow`].
    pub async fn reporter(&self, slip: &Slip, audience: &Audience) -> Result<(bool, bool), Fault> {
        self.chain.refresh(slip.by).await;
        if !self.chain.knows(&slip.by) {
            return Err(Fault::NotNow);
        }
        let info = self.chain.account(&slip.by);
        let info = info.ok_or(Fault::KeyNotOnAccount)?;
        let proof = slip.proof.as_ref().ok_or(Fault::BadSignature)?;
        self.signed(&info.keys, &slip.signer, &slip.challenge(audience)?, proof)?;
        Ok((info.active, info.active && info.verified))
    }

    /// Everything a buyer's phone asks before it offers „buy": the shelf
    /// holds, the seller may sell, the offer holds, the registry agrees,
    /// and nobody took it down.
    /// (The ledger asks most of it again at the purchase.) Answers who
    /// sells.
    ///
    /// # Errors
    /// What is in the way.
    pub async fn ready(
        &self,
        signed: &SignedShelf,
        offer: &Offer,
        rules: &MarketRules,
        audience: &Audience,
    ) -> Result<Seller, Fault> {
        if !rules.open {
            return Err(Fault::Closed);
        }
        signed.shelf.check(rules, self.now())?;
        offer.check(rules)?;
        let seller = self.shelf(signed, rules, audience).await?;
        self.stands(offer, &seller).await?;
        Ok(seller)
    }
}
