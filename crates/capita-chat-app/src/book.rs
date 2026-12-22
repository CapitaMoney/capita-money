// SPDX-License-Identifier: AGPL-3.0-only
//! What a phone keeps of its chat, besides the messages themselves: its
//! keys, its identity, whom it knows, what still has to be sent. Written as
//! many small entries, so that a message changes a few of them and not all.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use capita_chat::check::Identity;
use capita_chat::codec::{put_long, put_short, Reader};
use capita_chat::reach::{Hop, SignedReach};
use capita_chat::seal::{seed, Letter, LetterKind};
use capita_chat::ChatError;
use capita_keys::types::AccountBytes;

/// Entries of the store: key and value.
pub type Entries = BTreeMap<Vec<u8>, Vec<u8>>;

/// Ids of letters taken that are remembered, to drop the same letter when
/// it comes again after a restart.
const TAKEN: usize = 500;

const SEEDS: &[u8] = b"b/seeds";
const ME: &[u8] = b"b/me";
const CONTACT: &[u8] = b"b/c/";
const OUT: &[u8] = b"b/o/";
const DECLINED: &[u8] = b"b/no";
const IDS: &[u8] = b"b/ids";
const VERSION: u8 = 1;

/// The three secrets of this phone, each for one job (ADR 0039).
#[derive(Clone, PartialEq, Eq)]
pub struct Seeds {
    /// The chat key: signs messages.
    pub chat: [u8; 32],
    /// The box key: opens letters.
    pub letters: [u8; 32],
    /// The network key: the phone's address.
    pub network: [u8; 32],
}

impl core::fmt::Debug for Seeds {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Seeds")
    }
}

impl Seeds {
    fn fresh() -> Result<Self, ChatError> {
        Ok(Self {
            chat: seed()?,
            letters: seed()?,
            network: seed()?,
        })
    }
}

/// How it stands between this phone and somebody else's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// This phone asked and waits for an answer.
    Asked,
    /// They asked; the key package they sent waits for a yes.
    Asking(Vec<u8>),
    /// A chat: its id.
    Open(Vec<u8>),
}

/// Somebody this phone knows, by their phone's chat key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    /// The account.
    pub account: AccountBytes,
    /// The name: from the name card once `named`, else what a code said.
    pub name: String,
    /// Whether an identity service signed the name.
    pub named: bool,
    /// The newest identity shown.
    pub identity: Option<Identity>,
    /// The newest reach card.
    pub reach: Option<SignedReach>,
    /// The mailbox that knows where the phone waits.
    pub mailbox: Hop,
    /// How it stands.
    pub state: State,
    /// When the chat was opened (seconds since 1970-01-01). A request made
    /// before that is an old one that comes late.
    pub since: u64,
    /// They ask anew although the chat is open – their phone may have lost
    /// it: the key package of that request.
    pub again: Option<Vec<u8>>,
    /// Day this phone last sent them its own card.
    pub card_day: u32,
}

/// A letter that waits to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Out {
    /// To whom (chat key).
    pub to: [u8; 32],
    /// The letter.
    pub letter: Letter,
    /// Whether it is a message the screens show (then the letter's id is
    /// the message's).
    pub shown: bool,
}

/// Everything kept, in memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    /// The phone's secrets.
    pub seeds: Seeds,
    /// The own identity, once signed.
    pub identity: Option<Identity>,
    /// Whom the phone knows, by chat key.
    pub contacts: BTreeMap<[u8; 32], Contact>,
    /// What waits to be sent, in order.
    pub out: BTreeMap<u64, Out>,
    /// Accounts whose request was declined: they are not shown again.
    pub declined: BTreeSet<AccountBytes>,
    taken: VecDeque<[u8; 32]>,
}

fn write_contact(c: &Contact) -> Result<Vec<u8>, ChatError> {
    let mut out = vec![VERSION];
    out.extend_from_slice(&c.account);
    put_short(&mut out, c.name.as_bytes(), "name")?;
    out.push(u8::from(c.named));
    let identity = c.identity.as_ref().map(Identity::to_bytes).transpose()?;
    put_long(&mut out, &identity.unwrap_or_default(), "identity")?;
    let reach = c.reach.as_ref().map(SignedReach::to_bytes).transpose()?;
    put_long(&mut out, &reach.unwrap_or_default(), "reach")?;
    put_short(&mut out, &c.mailbox.to_bytes()?, "mailbox")?;
    let (state, rest): (u8, &[u8]) = match &c.state {
        State::Asked => (0, &[]),
        State::Asking(kp) => (1, kp),
        State::Open(id) => (2, id),
    };
    out.push(state);
    put_long(&mut out, rest, "state")?;
    out.extend_from_slice(&c.since.to_le_bytes());
    put_long(&mut out, c.again.as_deref().unwrap_or_default(), "again")?;
    out.extend_from_slice(&c.card_day.to_le_bytes());
    Ok(out)
}

fn text(bytes: &[u8]) -> Result<String, ChatError> {
    String::from_utf8(bytes.to_vec()).map_err(|_| ChatError::Malformed("text"))
}

fn version(r: &mut Reader<'_>) -> Result<(), ChatError> {
    if r.u8("version")? == VERSION {
        Ok(())
    } else {
        Err(ChatError::Malformed("kept by another version"))
    }
}

fn some<T>(
    bytes: &[u8],
    read: impl FnOnce(&[u8]) -> Result<T, ChatError>,
) -> Result<Option<T>, ChatError> {
    if bytes.is_empty() {
        Ok(None)
    } else {
        read(bytes).map(Some)
    }
}

fn read_contact(bytes: &[u8]) -> Result<Contact, ChatError> {
    let mut r = Reader::new(bytes);
    version(&mut r)?;
    let account = r.array("account")?;
    let name = text(r.short("name")?)?;
    let named = r.u8("named")? == 1;
    let identity = some(r.long("identity")?, Identity::from_bytes)?;
    let reach = some(r.long("reach")?, SignedReach::from_bytes)?;
    let mailbox = Hop::from_bytes(r.short("mailbox")?)?;
    let state = r.u8("state")?;
    let rest = r.long("state")?.to_vec();
    let state = match state {
        0 => State::Asked,
        1 => State::Asking(rest),
        2 => State::Open(rest),
        _ => return Err(ChatError::Malformed("state")),
    };
    let since = u64::from_le_bytes(r.array("since")?);
    let again = some(r.long("again")?, |b| Ok(b.to_vec()))?;
    let card_day = r.u32("card day")?;
    r.end("contact")?;
    Ok(Contact {
        account,
        name,
        named,
        identity,
        reach,
        mailbox,
        state,
        since,
        again,
        card_day,
    })
}

fn write_out(o: &Out) -> Result<Vec<u8>, ChatError> {
    let mut out = vec![VERSION];
    out.extend_from_slice(&o.to);
    out.push(u8::from(o.shown));
    out.push(o.letter.kind.byte());
    put_long(&mut out, &o.letter.body, "letter")?;
    Ok(out)
}

fn read_out(bytes: &[u8]) -> Result<Out, ChatError> {
    let mut r = Reader::new(bytes);
    version(&mut r)?;
    let to = r.array("to")?;
    let shown = r.u8("shown")? == 1;
    let kind = LetterKind::from_byte(r.u8("kind")?);
    let body = r.long("letter")?.to_vec();
    r.end("out")?;
    Ok(Out {
        to,
        letter: Letter::new(kind, body),
        shown,
    })
}

fn ids<'a>(list: impl Iterator<Item = &'a [u8; 32]>) -> Vec<u8> {
    list.flatten().copied().collect()
}

fn read_ids(bytes: Option<&Vec<u8>>) -> Result<Vec<[u8; 32]>, ChatError> {
    let bytes = bytes.map(Vec::as_slice).unwrap_or_default();
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        out.push(r.array("id")?);
    }
    Ok(out)
}

impl Book {
    /// A new phone.
    ///
    /// # Errors
    /// The random source failed.
    pub fn new() -> Result<Self, ChatError> {
        Ok(Self {
            seeds: Seeds::fresh()?,
            identity: None,
            contacts: BTreeMap::new(),
            out: BTreeMap::new(),
            declined: BTreeSet::new(),
            taken: VecDeque::new(),
        })
    }

    /// The book as entries of the store.
    ///
    /// # Errors
    /// A part too long for the format.
    pub fn entries(&self) -> Result<Entries, ChatError> {
        let mut all = Entries::new();
        let s = &self.seeds;
        all.insert(
            SEEDS.to_vec(),
            [&[VERSION][..], &s.chat, &s.letters, &s.network].concat(),
        );
        if let Some(me) = &self.identity {
            all.insert(ME.to_vec(), me.to_bytes()?);
        }
        for (key, c) in &self.contacts {
            all.insert([CONTACT, key].concat(), write_contact(c)?);
        }
        for (n, o) in &self.out {
            all.insert([OUT, &n.to_be_bytes()].concat(), write_out(o)?);
        }
        all.insert(DECLINED.to_vec(), ids(self.declined.iter()));
        all.insert(IDS.to_vec(), ids(self.taken.iter()));
        Ok(all)
    }

    /// Reads what [`Book::entries`] wrote; `None` where nothing was kept.
    ///
    /// # Errors
    /// Entries of another version, or damaged ones.
    pub fn read(all: &Entries) -> Result<Option<Self>, ChatError> {
        let Some(seeds) = all.get(SEEDS) else {
            return Ok(None);
        };
        let mut r = Reader::new(seeds);
        version(&mut r)?;
        let seeds = Seeds {
            chat: r.array("seed")?,
            letters: r.array("seed")?,
            network: r.array("seed")?,
        };
        let identity = all.get(ME).map(|b| Identity::from_bytes(b)).transpose()?;
        let mut contacts = BTreeMap::new();
        let mut out = BTreeMap::new();
        for (key, value) in all {
            if let Some(chat_key) = key.strip_prefix(CONTACT) {
                let chat_key =
                    <[u8; 32]>::try_from(chat_key).map_err(|_| ChatError::Malformed("contact"))?;
                contacts.insert(chat_key, read_contact(value)?);
            } else if let Some(n) = key.strip_prefix(OUT) {
                let n = <[u8; 8]>::try_from(n).map_err(|_| ChatError::Malformed("out"))?;
                out.insert(u64::from_be_bytes(n), read_out(value)?);
            }
        }
        Ok(Some(Self {
            seeds,
            identity,
            contacts,
            out,
            declined: read_ids(all.get(DECLINED))?.into_iter().collect(),
            taken: read_ids(all.get(IDS))?.into(),
        }))
    }

    /// Whether a letter was taken before.
    #[must_use]
    pub fn has_taken(&self, id: &[u8; 32]) -> bool {
        self.taken.contains(id)
    }

    /// Notes a letter as taken.
    pub fn take(&mut self, id: [u8; 32]) {
        self.taken.push_back(id);
        while self.taken.len() > TAKEN {
            self.taken.pop_front();
        }
    }

    /// Puts a letter at the end of what waits to be sent.
    pub fn post(&mut self, to: [u8; 32], letter: Letter, shown: bool) {
        let next = self
            .out
            .last_key_value()
            .map_or(0, |(n, _)| n.saturating_add(1));
        self.out.insert(next, Out { to, letter, shown });
    }

    /// The chat key of the contact whose chat has this id.
    #[must_use]
    pub fn whose(&self, chat: &[u8]) -> Option<[u8; 32]> {
        self.contacts
            .iter()
            .find(|(_, c)| matches!(&c.state, State::Open(id) if id == chat))
            .map(|(k, _)| *k)
    }
}
