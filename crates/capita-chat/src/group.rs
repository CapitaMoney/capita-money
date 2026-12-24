// SPDX-License-Identifier: AGPL-3.0-only
//! Direct and group chats, end-to-end encrypted with MLS (RFC 9420,
//! OpenMLS). One MLS leaf per device; its credential is the device's
//! [`Identity`] (chat certificate + name card).
//!
//! The checks sit around OpenMLS, in every app:
//! - adding a member: identity holds and the member may write;
//! - a message: the sender's identity holds and the sender may write
//!   *today* – a ban or a closed account takes effect at once, without any
//!   server.
//!
//! A chat of **two** ([`ChatDevice::create_pair`], [`ChatDevice::join_pair`],
//! [`ChatGroup::take`]) never changes: there is no server that puts commits
//! in order, and two commits at once would tear a chat apart for good. So
//! neither side commits and neither takes a commit – which also means that
//! nobody can slip a third reader into it. The certificates and name cards
//! of the two are renewed beside the group: the leaf pins the chat key, and
//! whoever checks a message brings the newest identity of that key (ADR
//! 0070).
//!
//! A **room** ([`ChatDevice::create_room`], [`ChatDevice::join_room`], ADR
//! 0110) changes, but only one phone changes it: the one that opened it. So
//! there is still no order to agree on. Every app takes a change only from
//! the opener, and only people coming and going. Whether everybody in the
//! room may be there ([`ChatGroup::misfits`]) each app checks where it counts:
//! before it writes something for them to read, and with every message it
//! reads. A change is taken even if somebody who came with it may not be
//! here (any more) – not taking it would tear the room apart.

use std::collections::BTreeMap;

use capita_keys::types::AccountBytes;
use openmls::prelude::tls_codec::{Deserialize as _, Serialize as _};
use openmls::prelude::{
    BasicCredential, Ciphersuite, CredentialWithKey, GroupId, KeyPackage, KeyPackageIn, LeafNode,
    MlsGroup, MlsGroupCreateConfig, MlsGroupJoinConfig, MlsMessageBodyIn, MlsMessageIn,
    OpenMlsProvider as _, ProcessedMessageContent, Proposal, ProtocolVersion,
    SenderRatchetConfiguration, StagedWelcome,
};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;

use crate::chain::ChainView;
use crate::check::{Checked, Context, Identity};
use crate::message::{message_id, Body, ChatMessage};
use crate::name::{clean, ChosenName, MAX_CHOSEN};
use crate::reach::{Reach, SignedReach};
use crate::rights::Writer;
use crate::room::Room;
use crate::ChatError;

/// The one MLS cipher suite: X25519, AES-128-GCM, SHA-256, Ed25519 (the
/// mandatory suite of RFC 9420). Vermutung (Claude, ungeprüft): a
/// post-quantum suite later, once OpenMLS ships one as stable.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;

/// Messages of one sender that may overtake each other (one came directly,
/// the one before it through a mailbox) and still be read.
const OUT_OF_ORDER: u32 = 64;
/// Messages of one sender that may be missing before the next one.
const SKIPPED: u32 = 4096;
/// Changes of a room after which a message written before them can still be
/// read.
const PAST_CHANGES: usize = 8;

fn ratchet() -> SenderRatchetConfiguration {
    SenderRatchetConfiguration::new(OUT_OF_ORDER, SKIPPED)
}

fn mls<E: core::fmt::Debug>(e: E) -> ChatError {
    ChatError::Mls(format!("{e:?}"))
}

/// One device of a member: its MLS state, its chat key, its identity.
pub struct ChatDevice {
    provider: OpenMlsRustCrypto,
    signer: SignatureKeyPair,
    identity: Option<Identity>,
}

impl ChatDevice {
    /// A device with a fresh chat key and no identity yet.
    ///
    /// # Errors
    /// The key could not be made or stored.
    pub fn new() -> Result<Self, ChatError> {
        let provider = OpenMlsRustCrypto::default();
        let signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).map_err(mls)?;
        signer.store(provider.storage()).map_err(mls)?;
        Ok(Self {
            provider,
            signer,
            identity: None,
        })
    }

    /// A device whose chat key comes from a 32-byte seed it keeps (the
    /// Ed25519 secret key). For a device that keeps its chat key over a
    /// restart – a mailbox test device, later the app's own store; the MLS
    /// state of its groups is not in the seed.
    ///
    /// # Errors
    /// The key could not be stored.
    pub fn from_seed(seed: &[u8; 32]) -> Result<Self, ChatError> {
        let public = ed25519_dalek::SigningKey::from_bytes(seed)
            .verifying_key()
            .to_bytes();
        let provider = OpenMlsRustCrypto::default();
        let signer = SignatureKeyPair::from_raw(
            CIPHERSUITE.signature_algorithm(),
            seed.to_vec(),
            public.to_vec(),
        );
        signer.store(provider.storage()).map_err(mls)?;
        Ok(Self {
            provider,
            signer,
            identity: None,
        })
    }

    /// The chat key the Capita key is to sign.
    ///
    /// # Errors
    /// A key of another length (never with [`CIPHERSUITE`]).
    pub fn chat_key(&self) -> Result<[u8; 32], ChatError> {
        <[u8; 32]>::try_from(self.signer.public()).map_err(|_| ChatError::Malformed("chat key"))
    }

    /// Signs bytes with the chat key (forum posts).
    pub(crate) fn sign(&self, payload: &[u8]) -> Result<[u8; 64], ChatError> {
        use openmls_traits::signatures::Signer as _;
        let sig = self.signer.sign(payload).map_err(mls)?;
        <[u8; 64]>::try_from(sig.as_slice()).map_err(|_| ChatError::Malformed("signature"))
    }

    /// Signs this device's reach card (ADR 0039) with the chat key: where
    /// it waits on the network and the key letters to it are sealed to.
    ///
    /// # Errors
    /// Addresses that are no addresses; the signer failed.
    pub fn sign_reach(&self, reach: Reach) -> Result<SignedReach, ChatError> {
        let chat_key = self.chat_key()?;
        let signature = self.sign(&reach.signed_message(&chat_key)?)?;
        Ok(SignedReach {
            reach,
            chat_key,
            signature,
        })
    }

    /// Sets the identity: the certificate signed by the Capita key, and the
    /// name card.
    pub fn set_identity(&mut self, identity: Identity) {
        self.identity = Some(identity);
    }

    /// The identity, if set.
    #[must_use]
    pub fn identity(&self) -> Option<&Identity> {
        self.identity.as_ref()
    }

    fn credential(&self) -> Result<CredentialWithKey, ChatError> {
        let identity = self.identity.as_ref().ok_or(ChatError::NoIdentity)?;
        Ok(CredentialWithKey {
            credential: BasicCredential::new(identity.to_bytes()?).into(),
            signature_key: self.signer.to_public_vec().into(),
        })
    }

    /// Whether this device may write today: its identity holds and the
    /// account has the right to (the app greys out what this refuses).
    ///
    /// # Errors
    /// Why not.
    pub fn own_right<C: ChainView>(&self, ctx: &Context<'_, C>) -> Result<Writer, ChatError> {
        let identity = self.identity.as_ref().ok_or(ChatError::NoIdentity)?;
        ctx.writer(&ctx.identity(identity, self.signer.public())?)
    }

    /// Signs what the member calls themselves, cleaned
    /// ([`crate::name::clean`]).
    ///
    /// # Errors
    /// Nothing is left of the name; the signer failed.
    pub fn sign_name(&self, account: &AccountBytes, name: &str) -> Result<ChosenName, ChatError> {
        let name = clean(name, MAX_CHOSEN).ok_or(ChatError::Malformed("chosen name"))?;
        let signature = self.sign(&ChosenName::message(account, &name))?;
        Ok(ChosenName { name, signature })
    }

    /// A key package: what others need to add this device to a chat.
    ///
    /// # Errors
    /// No identity, or an MLS error.
    pub fn key_package(&self) -> Result<Vec<u8>, ChatError> {
        let bundle = KeyPackage::builder()
            .build(
                CIPHERSUITE,
                &self.provider,
                &self.signer,
                self.credential()?,
            )
            .map_err(mls)?;
        bundle.key_package().tls_serialize_detached().map_err(mls)
    }

    /// Starts a chat with this device as its only member and admin.
    ///
    /// # Errors
    /// The own identity does not hold or may not write; an MLS error.
    pub fn create_group<C: ChainView>(&self, ctx: &Context<'_, C>) -> Result<ChatGroup, ChatError> {
        self.own_right(ctx)?;
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(CIPHERSUITE)
            .use_ratchet_tree_extension(true)
            .sender_ratchet_configuration(ratchet())
            .build();
        let group = MlsGroup::new(&self.provider, &self.signer, &config, self.credential()?)
            .map_err(mls)?;
        Ok(ChatGroup { group })
    }

    /// Opens a room with this device as its opener and only member.
    ///
    /// # Errors
    /// The room names another device or account; the own right to write, or
    /// to be in such a room; an MLS error.
    pub fn create_room<C: ChainView>(
        &self,
        ctx: &Context<'_, C>,
        room: &Room,
    ) -> Result<ChatGroup, ChatError> {
        room.kind.fits(&self.own_right(ctx)?)?;
        let me = self.identity.as_ref().map(|i| i.cert.cert.account);
        if room.opener != self.chat_key()? || Some(room.account) != me {
            return Err(ChatError::KeyMismatch);
        }
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(CIPHERSUITE)
            .use_ratchet_tree_extension(true)
            .sender_ratchet_configuration(ratchet())
            .max_past_epochs(PAST_CHANGES)
            .build();
        let group = MlsGroup::new_with_group_id(
            &self.provider,
            &self.signer,
            &config,
            GroupId::from_slice(&room.id()?),
            self.credential()?,
        )
        .map_err(mls)?;
        Ok(ChatGroup { group })
    }

    /// Joins `room` from the welcome its opener sent. Who is in it is
    /// checked before something is written ([`ChatGroup::misfits`]).
    ///
    /// # Errors
    /// [`ChatError::Malformed`] for a welcome into anything else, from
    /// somebody else, or into a room of more than `max`; the own right to
    /// write, or to be in such a room; an MLS error.
    pub fn join_room<C: ChainView>(
        &self,
        ctx: &Context<'_, C>,
        welcome: &[u8],
        room: &Room,
        max: usize,
    ) -> Result<ChatGroup, ChatError> {
        room.kind.fits(&self.own_right(ctx)?)?;
        let staged = self.stage(welcome, PAST_CHANGES)?;
        let sender = staged.welcome_sender().map_err(mls)?;
        if staged.group_context().group_id().as_slice() != room.id()?
            || sender.signature_key().as_slice() != room.opener
            || pinned(sender.credential().serialized_content(), &room.opener)?
                .cert
                .cert
                .account
                != room.account
            || staged.members().count() > max
        {
            return Err(ChatError::Malformed("not the room asked for"));
        }
        for m in staged.members() {
            pinned(m.credential.serialized_content(), &m.signature_key)?;
        }
        let group = staged.into_group(&self.provider).map_err(mls)?;
        Ok(ChatGroup { group })
    }

    /// Whose message this is, without taking it: for looking up the account
    /// before the message is checked. `None`: it cannot be read (now).
    #[must_use]
    pub fn account_of(&self, wire: &[u8]) -> Option<AccountBytes> {
        let mut chat = self.chat(&chat_of(wire).ok()?).ok()??;
        let before = self.kept();
        let from = chat.open(self, wire).ok().map(|(from, _)| from);
        self.put_back(before);
        Some(from?.cert.cert.account)
    }

    fn stage(&self, welcome: &[u8], past: usize) -> Result<StagedWelcome, ChatError> {
        let message = MlsMessageIn::tls_deserialize_exact(welcome).map_err(mls)?;
        let MlsMessageBodyIn::Welcome(welcome) = message.extract() else {
            return Err(ChatError::Malformed("not a welcome"));
        };
        let config = MlsGroupJoinConfig::builder()
            .use_ratchet_tree_extension(true)
            .sender_ratchet_configuration(ratchet())
            .max_past_epochs(past)
            .build();
        // How long somebody's key package holds was checked when they came
        // in. A room lives longer than that: whoever comes later must not
        // be stopped by it.
        StagedWelcome::build_from_welcome(&self.provider, &config, welcome)
            .map_err(mls)?
            .skip_lifetime_validation()
            .build()
            .map_err(mls)
    }

    /// Starts a chat of two with the member whose key package this is, and
    /// makes the welcome for them.
    ///
    /// # Errors
    /// As [`ChatDevice::create_group`] and [`ChatGroup::add`].
    pub fn create_pair<C: ChainView>(
        &self,
        ctx: &Context<'_, C>,
        key_package: &[u8],
    ) -> Result<(ChatGroup, Vec<u8>), ChatError> {
        let mut chat = self.create_group(ctx)?;
        let added = chat.add(self, ctx, key_package)?;
        Ok((chat, added.welcome))
    }

    /// Joins a chat of two from a welcome – only one that this device and
    /// exactly one other are in, and only when `expected` says yes to the
    /// other's account and chat key (this device asked them). Answers the
    /// chat and the other.
    ///
    /// # Errors
    /// [`ChatError::Malformed`] for a welcome into anything else; as
    /// [`ChatDevice::join`].
    pub fn join_pair<C: ChainView>(
        &self,
        ctx: &Context<'_, C>,
        welcome: &[u8],
        expected: impl Fn(&AccountBytes, &[u8; 32]) -> bool,
    ) -> Result<(ChatGroup, Partner), ChatError> {
        self.own_right(ctx)?;
        let staged = self.stage(welcome, 0)?;
        // An id like a room's: it would take the place of a room.
        if staged.group_context().group_id().as_slice().len() == 32 {
            return Err(ChatError::Malformed("not a chat of two"));
        }
        let mut others = staged
            .members()
            .filter(|m| m.signature_key != self.signer.public())
            .collect::<Vec<_>>();
        let (Some(other), 0, 2) = (others.pop(), others.len(), staged.members().count()) else {
            return Err(ChatError::Malformed("not a chat of two"));
        };
        let partner = partner(
            ctx,
            other.credential.serialized_content(),
            &other.signature_key,
        )?;
        if !expected(&partner.checked.account, &partner.chat_key) {
            return Err(ChatError::Malformed("a welcome nobody asked for"));
        }
        let group = staged.into_group(&self.provider).map_err(mls)?;
        Ok((ChatGroup { group }, partner))
    }

    /// Who a key package belongs to: its identity must hold.
    ///
    /// # Errors
    /// No valid key package; an identity that does not hold.
    pub fn owner_of<C: ChainView>(
        &self,
        ctx: &Context<'_, C>,
        key_package: &[u8],
    ) -> Result<Partner, ChatError> {
        let package = self.package(key_package)?;
        let leaf = package.leaf_node();
        partner(
            ctx,
            leaf.credential().serialized_content(),
            leaf.signature_key().as_slice(),
        )
    }

    /// The account a key package says it belongs to – not checked, only to
    /// look it up before [`ChatDevice::owner_of`].
    ///
    /// # Errors
    /// No valid key package.
    pub fn account_in(&self, key_package: &[u8]) -> Result<AccountBytes, ChatError> {
        let package = self.package(key_package)?;
        let identity = Identity::from_bytes(package.leaf_node().credential().serialized_content())?;
        Ok(identity.cert.cert.account)
    }

    /// When a key package was made (seconds since 1970-01-01), by the clock
    /// of its owner and signed by them.
    ///
    /// # Errors
    /// No valid key package.
    pub fn made_at(&self, key_package: &[u8]) -> Result<u64, ChatError> {
        // MLS dates it back by an hour, for clocks that are behind.
        Ok(self
            .package(key_package)?
            .life_time()
            .not_before()
            .saturating_add(3600))
    }

    /// Whether a key package still holds at `then` (seconds since
    /// 1970-01-01). Every member checks it on the day the change reaches
    /// them: one that ends sooner would leave them behind for good.
    ///
    /// # Errors
    /// No valid key package.
    pub fn lasts(&self, key_package: &[u8], then: u64) -> Result<bool, ChatError> {
        Ok(self.package(key_package)?.life_time().not_after() >= then)
    }

    fn package(&self, key_package: &[u8]) -> Result<KeyPackage, ChatError> {
        KeyPackageIn::tls_deserialize_exact(key_package)
            .map_err(mls)?
            .validate(self.provider.crypto(), ProtocolVersion::Mls10)
            .map_err(mls)
    }

    // ---------------------------------------------------- over a restart

    /// Everything MLS keeps on this device – keys and the state of every
    /// chat – as pairs of key and value, for the app's own encrypted store.
    #[must_use]
    pub fn kept(&self) -> BTreeMap<Vec<u8>, Vec<u8>> {
        self.provider
            .storage()
            .values
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Puts back what [`ChatDevice::kept`] gave: after a restart, or to undo
    /// a step that did not count. Chats already loaded are stale after it:
    /// load them again ([`ChatDevice::chat`]).
    pub fn put_back(&self, kept: BTreeMap<Vec<u8>, Vec<u8>>) {
        *self
            .provider
            .storage()
            .values
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = kept.into_iter().collect();
    }

    /// The chat with this id ([`ChatGroup::id`]), if this device is in it.
    ///
    /// # Errors
    /// What was kept cannot be read.
    pub fn chat(&self, id: &[u8]) -> Result<Option<ChatGroup>, ChatError> {
        let group =
            MlsGroup::load(self.provider.storage(), &GroupId::from_slice(id)).map_err(mls)?;
        Ok(group.map(|group| ChatGroup { group }))
    }
}

/// The chat a message from the network belongs to ([`ChatGroup::id`]).
///
/// # Errors
/// Bytes that are no message of a chat.
pub fn chat_of(wire: &[u8]) -> Result<Vec<u8>, ChatError> {
    let message = MlsMessageIn::tls_deserialize_exact(wire).map_err(mls)?;
    let protocol = message
        .try_into_protocol_message()
        .map_err(|_| ChatError::Malformed("not a group message"))?;
    Ok(protocol.group_id().as_slice().to_vec())
}

/// The other one of a chat of two, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partner {
    /// The account and the shown name.
    pub checked: Checked,
    /// The device's chat key.
    pub chat_key: [u8; 32],
    /// The identity as it was shown.
    pub identity: Identity,
}

fn partner<C: ChainView>(
    ctx: &Context<'_, C>,
    credential: &[u8],
    key: &[u8],
) -> Result<Partner, ChatError> {
    let identity = Identity::from_bytes(credential)?;
    Ok(Partner {
        checked: ctx.identity(&identity, key)?,
        chat_key: <[u8; 32]>::try_from(key).map_err(|_| ChatError::Malformed("chat key"))?,
        identity,
    })
}

/// The identity in a leaf of the group: its certificate must be for the very
/// key that signs there. So the identity says for good whose message it is.
fn pinned(credential: &[u8], key: &[u8]) -> Result<Identity, ChatError> {
    let identity = Identity::from_bytes(credential)?;
    if identity.cert.cert.chat_key == key {
        Ok(identity)
    } else {
        Err(ChatError::KeyMismatch)
    }
}

/// What a change of a room did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// These came; others may have gone.
    Members(Vec<Identity>),
    /// This device was taken out.
    Out,
}

/// A chat message as the app shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    /// Its id ([`message_id`]), for comments.
    pub id: [u8; 32],
    /// The sender.
    pub from: Checked,
    /// The sender's chat key.
    pub chat_key: [u8; 32],
    /// The message.
    pub message: Body,
}

/// What [`ChatGroup::send`] gives: the bytes to send and their id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    /// The id ([`message_id`]).
    pub id: [u8; 32],
    /// The encrypted message, to every member.
    pub wire: Vec<u8>,
}

/// What [`ChatGroup::add`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    /// The commit, to the members already in the chat.
    pub commit: Vec<u8>,
    /// The welcome, to the new member.
    pub welcome: Vec<u8>,
}

/// One chat as one device sees it.
pub struct ChatGroup {
    group: MlsGroup,
}

fn check_leaf<C: ChainView>(ctx: &Context<'_, C>, leaf: &LeafNode) -> Result<Checked, ChatError> {
    ctx.identity_bytes(
        leaf.credential().serialized_content(),
        leaf.signature_key().as_slice(),
    )
}

impl ChatGroup {
    /// The accounts in the chat, one per device.
    #[must_use]
    pub fn members(&self) -> Vec<AccountBytes> {
        self.identities()
            .iter()
            .map(|i| i.cert.cert.account)
            .collect()
    }

    /// The identities of the devices in the chat, as they came into it.
    #[must_use]
    pub fn identities(&self) -> Vec<Identity> {
        self.group
            .members()
            .filter_map(|m| pinned(m.credential.serialized_content(), &m.signature_key).ok())
            .collect()
    }

    /// Whether everybody in the room may be in it today, as far as the
    /// chain says: the chat keys of those who may not. A certificate that
    /// ran out does not count here (a phone that was off is no stranger);
    /// an account that is frozen or banned writes nothing, but may read.
    /// `newest` gives the newest identity known of a chat key: somebody who
    /// changed the key of their account since they came in vouches for the
    /// same phone with the new one.
    #[must_use]
    pub fn misfits<C: ChainView>(
        &self,
        ctx: &Context<'_, C>,
        room: &Room,
        newest: impl Fn(&[u8; 32]) -> Option<Identity>,
    ) -> Vec<[u8; 32]> {
        self.identities()
            .iter()
            .map(|i| (i, i.cert.cert.chat_key))
            .filter(|(i, key)| {
                let who = ctx.who(i, key).or_else(|e| {
                    let account = |n: &Identity| n.cert.cert.account == i.cert.cert.account;
                    ctx.who(&newest(key).filter(account).ok_or(e)?, key)
                });
                let fits = who.and_then(|who| {
                    let info = ctx.chain.account(&who.account);
                    let info = info.ok_or(crate::Denied::UnknownAccount)?;
                    let writer = Writer {
                        counted: who.account,
                        verified: info.verified && info.person.is_some(),
                        minor: info.minor,
                    };
                    Ok(room.kind.fits(&writer)?)
                });
                fits.is_err()
            })
            .map(|(_, key)| key)
            .collect()
    }

    /// Lets somebody into the room (the opener only), from the key package
    /// of their request.
    ///
    /// # Errors
    /// They may not write, or not be in such a room; the room is full; an
    /// MLS error.
    pub fn admit<C: ChainView>(
        &mut self,
        device: &ChatDevice,
        ctx: &Context<'_, C>,
        room: &Room,
        key_package: &[u8],
        max: usize,
    ) -> Result<Added, ChatError> {
        let guest = device.owner_of(ctx, key_package)?;
        room.kind.fits(&ctx.writer(&guest.checked)?)?;
        if self.group.members().count() >= max {
            return Err(ChatError::Full);
        }
        self.add(device, ctx, key_package)
    }

    /// Takes the devices with these chat keys out of the room (the opener
    /// only); the commit for everybody, them included. `None`: none of them
    /// is in it.
    ///
    /// # Errors
    /// An MLS error.
    pub fn remove(
        &mut self,
        device: &ChatDevice,
        keys: &[[u8; 32]],
    ) -> Result<Option<Vec<u8>>, ChatError> {
        let own = self.group.own_leaf_index();
        let leaves: Vec<_> = self
            .group
            .members()
            .filter(|m| m.index != own && keys.iter().any(|k| k.as_slice() == m.signature_key))
            .map(|m| m.index)
            .collect();
        if leaves.is_empty() {
            return Ok(None);
        }
        let (commit, _, _) = self
            .group
            .remove_members(&device.provider, &device.signer, &leaves)
            .map_err(mls)?;
        self.group
            .merge_pending_commit(&device.provider)
            .map_err(mls)?;
        commit.to_bytes().map(Some).map_err(mls)
    }

    /// Takes a change of the room: from its opener, and only people who
    /// come or go.
    ///
    /// # Errors
    /// [`ChatError::Early`]; [`ChatError::Malformed`] for any other change
    /// or one of somebody else; an MLS error.
    pub fn take_change(
        &mut self,
        device: &ChatDevice,
        room: &Room,
        wire: &[u8],
        max: usize,
    ) -> Result<Change, ChatError> {
        let (from, content) = self.open(device, wire)?;
        let ProcessedMessageContent::StagedCommitMessage(staged) = content else {
            return Err(ChatError::Malformed("no change of a room"));
        };
        if from.cert.cert.chat_key != room.opener {
            return Err(ChatError::Malformed("a change by somebody else"));
        }
        let (mut came, mut gone) = (Vec::new(), 0usize);
        for p in staged.queued_proposals() {
            match p.proposal() {
                Proposal::Add(add) => {
                    let leaf = add.key_package().leaf_node();
                    came.push(pinned(
                        leaf.credential().serialized_content(),
                        leaf.signature_key().as_slice(),
                    )?);
                }
                Proposal::Remove(_) => gone = gone.saturating_add(1),
                _ => return Err(ChatError::Malformed("a change of another kind")),
            }
        }
        // The opener's own leaf is renewed with it; they stay who they are.
        if let Some(leaf) = staged.update_path_leaf_node() {
            let new = pinned(leaf.credential().serialized_content(), &room.opener)?;
            if leaf.signature_key().as_slice() != room.opener
                || new.cert.cert.account != room.account
            {
                return Err(ChatError::KeyMismatch);
            }
        }
        let now = self.group.members().count().saturating_add(came.len());
        if now.saturating_sub(gone) > max {
            return Err(ChatError::Full);
        }
        let out = staged.self_removed();
        self.group
            .merge_staged_commit(&device.provider, *staged)
            .map_err(mls)?;
        Ok(if out {
            Change::Out
        } else {
            Change::Members(came)
        })
    }

    /// Adds a device of a member, from its key package. The member's
    /// identity must hold and the member must be allowed to write.
    ///
    /// # Errors
    /// Why the member may not be added; an MLS error.
    pub fn add<C: ChainView>(
        &mut self,
        device: &ChatDevice,
        ctx: &Context<'_, C>,
        key_package: &[u8],
    ) -> Result<Added, ChatError> {
        device.own_right(ctx)?;
        let package = device.package(key_package)?;
        let member = check_leaf(ctx, package.leaf_node())?;
        ctx.writer(&member)?;
        let (commit, welcome, _info) = self
            .group
            .add_members(
                &device.provider,
                &device.signer,
                core::slice::from_ref(&package),
            )
            .map_err(mls)?;
        self.group
            .merge_pending_commit(&device.provider)
            .map_err(mls)?;
        Ok(Added {
            commit: commit.to_bytes().map_err(mls)?,
            welcome: welcome.to_bytes().map_err(mls)?,
        })
    }

    /// Encrypts a message to all members. Refused when the own account may
    /// not write today.
    ///
    /// # Errors
    /// No right to write; a message that is too long; an MLS error.
    pub fn send<C: ChainView>(
        &mut self,
        device: &ChatDevice,
        ctx: &Context<'_, C>,
        message: &ChatMessage,
    ) -> Result<Outgoing, ChatError> {
        self.send_body(device, ctx, &Body::Text(message.clone()))
    }

    /// Encrypts a letter of a chat of two: a message or a step of a call.
    ///
    /// # Errors
    /// As [`ChatGroup::send`].
    pub fn send_body<C: ChainView>(
        &mut self,
        device: &ChatDevice,
        ctx: &Context<'_, C>,
        body: &Body,
    ) -> Result<Outgoing, ChatError> {
        device.own_right(ctx)?;
        let out = self
            .group
            .create_message(&device.provider, &device.signer, &body.to_bytes()?)
            .map_err(mls)?;
        let wire = out.to_bytes().map_err(mls)?;
        Ok(Outgoing {
            id: message_id(&wire),
            wire,
        })
    }

    /// The chat's id, to find it again ([`ChatDevice::chat`]).
    #[must_use]
    pub fn id(&self) -> Vec<u8> {
        self.group.group_id().as_slice().to_vec()
    }

    /// Forgets the chat: its keys are deleted, nothing in it can be read
    /// any more.
    ///
    /// # Errors
    /// An MLS error.
    pub fn forget(mut self, device: &ChatDevice) -> Result<(), ChatError> {
        self.group.delete(device.provider.storage()).map_err(mls)
    }

    /// Opens what came: the identity of its sender as it is in the group,
    /// and the content.
    fn open(
        &mut self,
        device: &ChatDevice,
        wire: &[u8],
    ) -> Result<(Identity, ProcessedMessageContent), ChatError> {
        let message = MlsMessageIn::tls_deserialize_exact(wire).map_err(mls)?;
        let protocol = message
            .try_into_protocol_message()
            .map_err(|_| ChatError::Malformed("not a group message"))?;
        if protocol.epoch() > self.group.epoch() {
            return Err(ChatError::Early);
        }
        let processed = self
            .group
            .process_message(&device.provider, protocol)
            .map_err(mls)?;
        // The leaf's place may belong to somebody else by now: who wrote a
        // message from before a change is in the message's own state.
        let from = Identity::from_bytes(processed.credential().serialized_content())?;
        Ok((from, processed.into_content()))
    }

    /// Takes a message: decrypts it and checks the sender by `newest`, the
    /// newest identity known of the chat key it says. Nothing else is taken:
    /// a chat of two never changes, a room by [`ChatGroup::take_change`].
    ///
    /// # Errors
    /// [`ChatError::Denied`] for a sender who may not write; an identity
    /// that does not hold or is another member's; a change of the group; an
    /// MLS error.
    pub fn take<C: ChainView>(
        &mut self,
        device: &ChatDevice,
        ctx: &Context<'_, C>,
        wire: &[u8],
        newest: impl Fn(&[u8; 32]) -> Option<Identity>,
    ) -> Result<Incoming, ChatError> {
        let (pinned, content) = self.open(device, wire)?;
        let ProcessedMessageContent::ApplicationMessage(app) = content else {
            return Err(ChatError::Malformed("no message"));
        };
        let chat_key = pinned.cert.cert.chat_key;
        // Somebody who was taken out does not write any more.
        if !self
            .group
            .members()
            .any(|m| m.signature_key.as_slice() == chat_key)
        {
            return Err(ChatError::Malformed("sender"));
        }
        let newest = newest(&chat_key).unwrap_or_else(|| pinned.clone());
        if pinned.cert.cert.account != newest.cert.cert.account {
            return Err(ChatError::KeyMismatch);
        }
        let from = ctx.identity(&newest, &chat_key)?;
        ctx.writer(&from)?;
        Ok(Incoming {
            id: message_id(wire),
            from,
            chat_key,
            message: Body::from_bytes(&app.into_bytes())?,
        })
    }
}
