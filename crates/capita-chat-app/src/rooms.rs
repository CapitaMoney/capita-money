// SPDX-License-Identifier: AGPL-3.0-only
//! Rooms on a phone (ADR 0110): opening one, asking to come in, letting
//! people in, writing, going.
//!
//! **One phone decides.** Whoever opened the room lets people in, one by
//! one, and takes them out; nobody else can, and there is no server that
//! could. Is their phone off, nobody new comes in, and everybody inside goes
//! on talking.
//!
//! **Coming in.** The code of the room – anybody inside can show it – names
//! the opener's phone. It gets a request like for a chat of two, and on yes
//! sends the *way in*: the MLS welcome and the cards of everybody inside.
//! Those inside get the *change*: the MLS commit and the card of the new one.
//!
//! **Who may be there** is checked by every phone, with the chain it reads
//! itself: before it writes something for all to read, and with every
//! message that comes. So a changed app of the opener gets nobody anything
//! to read who does not belong ([`Refused::Stranger`]).

use std::collections::BTreeSet;

use capita_chat::chain::ChainView;
use capita_chat::check::{Checked, Identity};
use capita_chat::codec::{put_long, Reader};
use capita_chat::group::{chat_of, Change, ChatGroup, Partner};
use capita_chat::message::{Body, RoomStep};
use capita_chat::name::clean;
use capita_chat::reach::{Hop, SignedReach};
use capita_chat::request::Door;
use capita_chat::rights::{may_chat, may_receive, Writer};
use capita_chat::room::{Room, RoomKind, MAX_TITLE};
use capita_chat::seal::{seed, Letter, LetterKind};
use capita_chat::{ChatError, Context};
use capita_chat_net::Transport;
use capita_keys::types::AccountBytes;

use crate::book::{call_them, Book, InRoom, Mate, RoomEntry};
use crate::chat::{
    card, newer, put_card, request, take_card_of, theirs, Chat, ChatRules, Fate, From, Live,
    Message, News, Refused, Status, MAX_ASKING,
};
use crate::code::RoomCode;

/// So long the key package of a guest has to hold yet (30 days): longer than
/// a mailbox keeps a letter, so that every phone gets their coming in time.
const ROOM_STAY_SECS: u64 = 30 * 86_400;

/// How the screens see somebody in a room, or at its door.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guest {
    /// Their phone's chat key.
    pub phone: [u8; 32],
    /// The account.
    pub account: AccountBytes,
    /// The name: signed (`named`) or self-chosen.
    pub name: String,
    /// Whether an identity service signed the name.
    pub named: bool,
    /// Whether they are verified: they carry the tick.
    pub verified: bool,
}

/// How the screens see a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomView {
    /// Its id: the id of the chat.
    pub id: [u8; 32],
    /// The title.
    pub title: String,
    /// Whom it is for.
    pub kind: RoomKind,
    /// Whether this phone opened it.
    pub mine: bool,
    /// The opener's phone.
    pub opener: [u8; 32],
    /// How it stands.
    pub state: InRoom,
    /// Who else is in it.
    pub guests: Vec<Guest>,
    /// Who asks to come in (the opener only).
    pub asking: Vec<Guest>,
    /// The code others come in with.
    pub code: Option<RoomCode>,
}

fn way_in(id: &[u8; 32], welcome: &[u8], cards: &[Card]) -> Result<Letter, ChatError> {
    let mut body = id.to_vec();
    put_long(&mut body, welcome, "welcome")?;
    for (identity, reach) in cards {
        put_card(&mut body, identity, reach)?;
    }
    Ok(Letter::new(LetterKind::RoomWelcome, body))
}

type Card = (Identity, SignedReach);

/// A way in: the room, the welcome, the cards of those inside.
type WayIn = ([u8; 32], Vec<u8>, Vec<Card>);

fn read_way_in(body: &[u8]) -> Result<WayIn, ChatError> {
    let mut r = Reader::new(body);
    let id = r.array("room")?;
    let welcome = r.long("welcome")?.to_vec();
    Ok((id, welcome, read_cards(&mut r)?))
}

fn read_cards(r: &mut Reader<'_>) -> Result<Vec<Card>, ChatError> {
    let mut cards = Vec::new();
    while r.remaining() > 0 {
        cards.push(take_card_of(r)?);
    }
    Ok(cards)
}

fn change(commit: &[u8], card: Option<&Card>) -> Result<Letter, ChatError> {
    let mut body = Vec::new();
    put_long(&mut body, commit, "change")?;
    if let Some((identity, reach)) = card {
        put_card(&mut body, identity, reach)?;
    }
    Ok(Letter::new(LetterKind::RoomChange, body))
}

fn read_change(body: &[u8]) -> Result<(Vec<u8>, Vec<Card>), ChatError> {
    let mut r = Reader::new(body);
    let commit = r.long("change")?.to_vec();
    Ok((commit, read_cards(&mut r)?))
}

fn chat_key(identity: &Identity) -> [u8; 32] {
    identity.cert.cert.chat_key
}

/// Somebody in the room whose leaf says `pinned`, from the card the opener
/// handed on: it has to be theirs, whether or not its days are over.
/// `None`: it is not. An identity that does not hold is the opener's word
/// only, so the one in the leaf, signed by the phone itself, stays.
fn mate<C: ChainView>(ctx: &Context<'_, C>, pinned: &Identity, cards: &[Card]) -> Option<Mate> {
    let key = chat_key(pinned);
    let account = pinned.cert.cert.account;
    let (identity, reach) = cards
        .iter()
        .find(|(i, _)| chat_key(i) == key && i.cert.cert.account == account)?;
    reach
        .verify(&key, reach.reach.from_day, ctx.cert_days)
        .ok()?;
    let mut mate = Mate {
        account,
        name: String::new(),
        named: false,
        verified: false,
        identity: Some(identity.clone()),
        reach: reach.clone(),
        mailbox: reach.reach.mailbox.clone()?,
        card_day: 0,
    };
    // Is no identity any good, they are there without a name.
    if let Ok(who) = ctx.who(identity, &key) {
        known(ctx, &mut mate, &who);
    } else {
        mate.identity = Some(pinned.clone());
        if let Ok(who) = ctx.who(pinned, &key) {
            known(ctx, &mut mate, &who);
        }
    }
    Some(mate)
}

/// Remembers somebody of a room. The card came by the opener, and the phone
/// may know them from other rooms: the newer way to them stays, and the
/// newer identity – but never one that does not hold instead of one that
/// does.
fn meet<C: ChainView>(live: &mut Live, ctx: &Context<'_, C>, key: [u8; 32], mut new: Mate) {
    if let Some(old) = live.book.mates.get(&key) {
        let holds = |m: &Mate| {
            m.identity
                .as_ref()
                .is_some_and(|i| ctx.who(i, &key).is_ok())
        };
        if old.account == new.account {
            if old.reach.reach.until_day >= new.reach.reach.until_day {
                (new.reach, new.mailbox) = (old.reach.clone(), old.mailbox.clone());
            }
            let newer = new
                .identity
                .as_ref()
                .is_some_and(|n| newer(old.identity.as_ref(), n));
            if holds(old) && !(newer && holds(&new)) {
                new.identity = old.identity.clone();
                new.name = old.name.clone();
                (new.named, new.verified) = (old.named, old.verified);
            }
            new.card_day = old.card_day;
        }
    }
    live.book.mates.insert(key, new);
}

/// The newest identity this phone knows of a chat key, its own too.
fn newest(live: &Live) -> impl Fn(&[u8; 32]) -> Option<Identity> + '_ {
    |key| {
        let mine = live.book.identity.as_ref();
        mine.filter(|i| chat_key(i) == *key)
            .or_else(|| live.book.mates.get(key)?.identity.as_ref())
            .cloned()
    }
}

/// Whether a way in or a change of a room is still for the phone `to`: it is
/// in a room this phone is in.
pub(crate) fn still_for(live: &Live, letter: &Letter, to: &[u8; 32]) -> bool {
    let id = match letter.kind {
        LetterKind::RoomWelcome => read_way_in(&letter.body).ok().map(|(id, ..)| id),
        LetterKind::RoomChange => live.book.room_of(letter),
        _ => None,
    };
    id.and_then(|id| group(live, &id).ok())
        .is_some_and(|g| g.identities().iter().any(|i| chat_key(i) == *to))
}

fn known<C: ChainView>(ctx: &Context<'_, C>, mate: &mut Mate, who: &Checked) {
    call_them(&mut mate.name, &mut mate.named, who);
    let info = ctx.chain.account(&who.account);
    mate.verified = info.is_some_and(|i| i.verified && i.person.is_some());
}

fn guest(phone: &[u8; 32], m: &Mate) -> Guest {
    Guest {
        phone: *phone,
        account: m.account,
        name: m.name.clone(),
        named: m.named,
        verified: m.verified,
    }
}

/// The room's MLS state; it exists only while the phone is in the room.
fn group(live: &Live, id: &[u8; 32]) -> Result<ChatGroup, Refused> {
    let open = |e: &RoomEntry| e.state == InRoom::Open;
    if !live.book.rooms.get(id).ok_or(Refused::Unknown).map(open)? {
        return Err(Refused::Over);
    }
    live.device.chat(id)?.ok_or(Refused::Over)
}

/// The room is over on this phone: its keys go, its messages stay.
fn over(live: &mut Live, id: &[u8; 32]) -> Result<(), Refused> {
    if let Some(group) = live.device.chat(id)? {
        group.forget(&live.device)?;
    }
    if let Some(e) = live.book.rooms.get_mut(id) {
        e.state = InRoom::Over;
        e.asking.clear();
    }
    tidy(live)
}

/// Forgets who is in no room with this phone any more. Letters that still
/// wait for them go first.
fn tidy(live: &mut Live) -> Result<(), Refused> {
    let mut there = BTreeSet::new();
    for (id, e) in &live.book.rooms {
        match e.state {
            InRoom::Open => {
                let group = live.device.chat(id)?;
                there.extend(
                    group
                        .iter()
                        .flat_map(ChatGroup::identities)
                        .map(|i| chat_key(&i)),
                );
            }
            InRoom::Asked => {
                there.insert(e.room.opener);
            }
            InRoom::Over => {}
        }
    }
    let Book { mates, out, .. } = &mut live.book;
    mates.retain(|key, _| there.contains(key) || out.values().any(|o| o.to == *key));
    Ok(())
}

/// The chat keys of everybody else in the room.
fn others(live: &Live, group: &ChatGroup) -> Result<Vec<[u8; 32]>, Refused> {
    let me = live.device.chat_key()?;
    let keys = group.identities().iter().map(chat_key).collect::<Vec<_>>();
    Ok(keys.into_iter().filter(|k| *k != me).collect())
}

/// Takes phones out of a room this phone opened, and tells everybody.
fn put_out(live: &mut Live, id: &[u8; 32], keys: &[[u8; 32]]) -> Result<(), Refused> {
    let mut group = group(live, id)?;
    let told = others(live, &group)?;
    let Some(commit) = group.remove(&live.device, keys)? else {
        return Ok(());
    };
    let letter = change(&commit, None)?;
    for to in told {
        live.book.post(to, letter.clone(), false);
    }
    tidy(live)
}

/// Takes out of a room this phone opened whoever may not be in it (any
/// more).
fn sweep<C: ChainView>(
    live: &mut Live,
    ctx: &Context<'_, C>,
    id: &[u8; 32],
) -> Result<(), Refused> {
    let room = live
        .book
        .rooms
        .get(id)
        .ok_or(Refused::Unknown)?
        .room
        .clone();
    let group = group(live, id)?;
    // Whom the chain did not say anything about just now is no misfit.
    if !group.members().iter().all(|a| ctx.chain.knows(a)) {
        return Err(Refused::Later);
    }
    let out = group.misfits(ctx, &room, newest(live));
    put_out(live, id, &out)
}

impl<T: Transport, C: ChainView + Send + Sync + 'static> Chat<T, C> {
    /// [`sweep`]s every open room of this phone.
    pub(crate) fn sweep_all(live: &mut Live, ctx: &Context<'_, C>) -> Result<(), Refused> {
        let me = live.device.chat_key()?;
        let mine = |e: &RoomEntry| e.room.opener == me && e.state == InRoom::Open;
        let rooms = live.book.rooms.iter().filter(|(_, e)| mine(e));
        for id in rooms.map(|(id, _)| *id).collect::<Vec<_>>() {
            match sweep(live, ctx, &id) {
                Ok(()) | Err(Refused::Later) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    // ---------------------------------------------------- what the screens show

    /// The rooms this phone knows.
    pub async fn rooms(&self) -> Vec<RoomView> {
        let mailbox = self.node().and_then(|n| n.reach().reach.mailbox);
        let live = self.inner.live.lock().await;
        let me = live.device.chat_key().unwrap_or_default();
        let see = |phone: &[u8; 32], m: &Mate| Guest {
            named: m.named && self.counts(m.identity.as_ref()),
            ..guest(phone, m)
        };
        live.book
            .rooms
            .iter()
            .map(|(id, e)| {
                let inside = live.device.chat(id).ok().flatten();
                let inside = inside.map(|g| g.identities()).unwrap_or_default();
                // Everybody in it is shown, also whom the opener sent no
                // card of.
                let guests = inside.iter().filter(|i| chat_key(i) != me).map(|i| {
                    let key = chat_key(i);
                    let nobody = || Guest {
                        phone: key,
                        account: i.cert.cert.account,
                        name: String::new(),
                        named: false,
                        verified: false,
                    };
                    let known = live.book.mates.get(&key);
                    known.map_or_else(nobody, |m| see(&key, m))
                });
                let mine = e.room.opener == me;
                let mailbox = if mine {
                    mailbox.clone()
                } else {
                    live.book
                        .mates
                        .get(&e.room.opener)
                        .map(|m| m.mailbox.clone())
                };
                RoomView {
                    id: *id,
                    title: e.room.title.clone(),
                    kind: e.room.kind,
                    mine,
                    opener: e.room.opener,
                    state: e.state,
                    guests: guests.collect(),
                    asking: e.asking.iter().map(|(k, (m, _))| see(k, m)).collect(),
                    code: mailbox
                        .filter(|_| e.state == InRoom::Open)
                        .map(|mailbox| RoomCode {
                            room: e.room.clone(),
                            mailbox,
                        }),
                }
            })
            .collect()
    }

    // ---------------------------------------------------- the opener

    /// Opens a room; answers its id. Whoever opens it is in it: a room for
    /// verified people is opened by one.
    ///
    /// # Errors
    /// [`Refused::Text`]: no title; [`Refused::Me`]; [`Refused::SignIn`].
    pub async fn open_room(&self, kind: RoomKind, title: &str) -> Result<[u8; 32], Refused> {
        let title = clean(title, MAX_TITLE).ok_or(Refused::Text)?;
        let account = self.me().await?;
        let mut salt = [0; 16];
        salt.iter_mut().zip(seed()?).for_each(|(s, r)| *s = r);
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, ctx, _| {
            let room = Room {
                kind,
                opener: live.device.chat_key()?,
                account,
                salt,
                title,
            };
            live.device.create_room(ctx, &room)?;
            let id = room.id()?;
            let entry = RoomEntry {
                room,
                state: InRoom::Open,
                asking: Default::default(),
                shut: BTreeSet::new(),
            };
            live.book.rooms.insert(id, entry);
            Ok(id)
        })
        .await
    }

    /// Reads everybody in a room, and this phone's own account, from the
    /// chain again if need be.
    async fn know_room(&self, id: &[u8; 32]) -> Result<(), Refused> {
        self.me().await?;
        let accounts = {
            let live = self.inner.live.lock().await;
            group(&live, id)?.members()
        };
        self.refresh_all(&accounts).await
    }

    /// Lets somebody in who asked.
    ///
    /// # Errors
    /// [`Refused::Unknown`]; [`Refused::TooOld`]; [`Refused::Full`];
    /// [`Refused::Them`]; [`Refused::Offline`]: this phone does not know its
    /// own way yet.
    pub async fn let_in(&self, id: &[u8; 32], phone: &[u8; 32]) -> Result<(), Refused> {
        self.know_room(id).await?;
        let asks = {
            let live = self.inner.live.lock().await;
            let e = live.book.rooms.get(id).ok_or(Refused::Unknown)?;
            e.asking.get(phone).ok_or(Refused::Unknown)?.0.account
        };
        self.refresh(&asks).await?;
        let mine = self.node().ok_or(Refused::Offline)?.reach();
        let max = self.inner.rules.room_members;
        let stays = self.inner.checker.now().saturating_add(ROOM_STAY_SECS);
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, ctx, _| {
            let entry = live.book.rooms.get_mut(id).ok_or(Refused::Unknown)?;
            let (new, key_package) = entry.asking.remove(phone).ok_or(Refused::Unknown)?;
            let room = entry.room.clone();
            if !live.device.lasts(&key_package, stays)? {
                return Err(Refused::TooOld);
            }
            // Who may not be here any more goes first – and this very phone,
            // if it was in the room before.
            sweep(live, ctx, id)?;
            put_out(live, id, core::slice::from_ref(phone))?;
            let mut group = group(live, id)?;
            let told = others(live, &group)?;
            let added = group
                .admit(&live.device, ctx, &room, &key_package, max)
                .map_err(theirs)?;
            let me = live.book.identity.clone().ok_or(Refused::SignIn)?;
            let mut cards = vec![(me, mine)];
            for key in &told {
                let m = live.book.mates.get(key);
                let known = m.and_then(|m| Some((m.identity.clone()?, m.reach.clone())));
                cards.extend(known);
            }
            let card = new.identity.clone().map(|i| (i, new.reach.clone()));
            let letter = change(&added.commit, card.as_ref())?;
            live.book.mates.insert(*phone, new);
            for to in told {
                live.book.post(to, letter.clone(), false);
            }
            let way_in = way_in(id, &added.welcome, &cards)?;
            live.book.post(*phone, way_in, false);
            Ok(())
        })
        .await?;
        drop(live);
        self.flush_later();
        Ok(())
    }

    /// Does not let somebody in, or takes them out again; the account does
    /// not get in any more.
    ///
    /// # Errors
    /// [`Refused::Unknown`]: nobody there, or not this phone's room.
    pub async fn shut_out(&self, id: &[u8; 32], phone: &[u8; 32]) -> Result<(), Refused> {
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            let me = live.device.chat_key()?;
            let entry = live.book.rooms.get_mut(id).ok_or(Refused::Unknown)?;
            if entry.room.opener != me {
                return Err(Refused::Unknown);
            }
            let asks = entry.asking.remove(phone).map(|(m, _)| m.account);
            let inside = live.book.mates.get(phone).map(|m| m.account);
            entry.shut.insert(asks.or(inside).ok_or(Refused::Unknown)?);
            put_out(live, id, core::slice::from_ref(phone))
        })
        .await?;
        drop(live);
        self.flush_later();
        Ok(())
    }

    /// A request for a room this phone opened.
    #[allow(clippy::too_many_arguments)] // the parts of one request, taken apart once
    pub(crate) fn take_knock(
        live: &mut Live,
        id: &[u8; 32],
        asks: Partner,
        who: &Writer,
        reach: SignedReach,
        mailbox: Hop,
        key_package: Vec<u8>,
        now: u64,
        rules: &ChatRules,
    ) -> Result<Fate, Refused> {
        let me = live.device.chat_key()?;
        let stays = now.saturating_add(ROOM_STAY_SECS);
        if !live.device.lasts(&key_package, stays)? {
            return Ok(Fate::Done);
        }
        let Some(entry) = live.book.rooms.get_mut(id) else {
            return Ok(Fate::Done);
        };
        let account = asks.checked.account;
        if entry.room.opener != me
            || entry.state != InRoom::Open
            || entry.shut.contains(&account)
            || entry.room.kind.fits(who).is_err()
        {
            return Ok(Fate::Done);
        }
        // One request each; verified people have room of their own.
        entry.asking.retain(|_, (m, _)| m.account != account);
        let waits = entry.asking.values();
        let waits = waits.filter(|(m, _)| m.verified == who.verified).count();
        let most = if who.verified {
            MAX_ASKING
        } else {
            rules.unverified_asking
        };
        if waits >= most {
            return Ok(Fate::Done);
        }
        let mut mate = Mate {
            account,
            name: String::new(),
            named: false,
            verified: who.verified,
            identity: Some(asks.identity),
            reach,
            mailbox,
            card_day: 0,
        };
        call_them(&mut mate.name, &mut mate.named, &asks.checked);
        entry.asking.insert(asks.chat_key, (mate, key_package));
        Ok(Fate::Done)
    }

    // ---------------------------------------------------- the guests

    /// Asks to come into the room of a code. Asking again sends the request
    /// again.
    ///
    /// # Errors
    /// [`Refused::Known`]: already in it; [`Refused::Me`]: the room is not
    /// for this account; as [`Chat::ask`].
    pub async fn ask_room(&self, code: &RoomCode) -> Result<[u8; 32], Refused> {
        let me = self.me().await?;
        let room = &code.room;
        let id = room.id()?;
        if room.account == me {
            return Err(Refused::Myself);
        }
        self.refresh(&room.account).await?;
        let (chain, today) = (&*self.inner.checker.chain, self.inner.checker.today());
        let mine = may_chat(chain, &me, today).map_err(Refused::Me)?;
        room.kind.fits(&mine).map_err(Refused::Me)?;
        let them = may_chat(chain, &room.account, today).map_err(Refused::Them)?;
        room.kind.fits(&them).map_err(Refused::Them)?;
        let node = self.node().ok_or(Refused::Offline)?;
        let reach = node.lookup(&code.mailbox, room.opener).await?;
        self.inner
            .checker
            .reach(&room.opener, &reach)
            .map_err(|_| Refused::NotFound)?;
        let mine = node.reach();
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            match live.book.rooms.get(&id).map(|e| e.state) {
                Some(InRoom::Open) => return Err(Refused::Known),
                // Asked before: the old request goes.
                Some(InRoom::Asked) => live
                    .book
                    .out
                    .retain(|_, o| o.to != room.opener || o.letter.kind != LetterKind::Request),
                _ => {}
            }
            let letter = request(live, &room.opener, mine, false, Door::Room(id))?;
            let opener = live.book.mates.entry(room.opener).or_insert(Mate {
                account: room.account,
                name: String::new(),
                named: false,
                verified: them.verified,
                identity: None,
                reach: reach.clone(),
                mailbox: code.mailbox.clone(),
                card_day: 0,
            });
            if opener.account != room.account {
                return Err(Refused::NotFound);
            }
            opener.reach = reach;
            let entry = RoomEntry {
                room: room.clone(),
                state: InRoom::Asked,
                asking: Default::default(),
                shut: BTreeSet::new(),
            };
            live.book.rooms.insert(id, entry);
            live.book.post(room.opener, letter, false);
            Ok(())
        })
        .await?;
        drop(live);
        self.flush_later();
        Ok(id)
    }

    /// Goes out of a room and forgets it, with its messages: the opener ends
    /// it for everybody, a guest tells the opener. Always possible, also
    /// when nobody can be told.
    ///
    /// # Errors
    /// [`Refused::Unknown`].
    pub async fn leave_room(&self, id: &[u8; 32]) -> Result<(), Refused> {
        // Not read: then nobody is told.
        let _ = self.me().await;
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, ctx, news| {
            let room = live
                .book
                .rooms
                .get(id)
                .ok_or(Refused::Unknown)?
                .room
                .clone();
            let mine = room.opener == live.device.chat_key()?;
            // What waited for the room is not sent any more; changes of who
            // is in it are.
            let Book { out, rooms, .. } = &mut live.book;
            let of_room = |l: &Letter| {
                l.kind == LetterKind::Mls && chat_of(&l.body).is_ok_and(|chat| chat == *id)
            };
            let asked = rooms.get(id).is_some_and(|e| e.state == InRoom::Asked);
            out.retain(|_, o| {
                let request = o.to == room.opener && o.letter.kind == LetterKind::Request;
                !(of_room(&o.letter) || asked && request)
            });
            if let Ok(mut group) = group(live, id) {
                let (step, to) = if mine {
                    (RoomStep::End, others(live, &group)?)
                } else {
                    (RoomStep::Leave, vec![room.opener])
                };
                if let Ok(sent) = group.send_body(&live.device, ctx, &Body::Room(step)) {
                    let letter = Letter::new(LetterKind::Mls, sent.wire);
                    for to in to {
                        live.book.post(to, letter.clone(), false);
                    }
                }
            }
            over(live, id)?;
            live.book.rooms.remove(id);
            tidy(live)?;
            news.push(News::Gone(*id));
            Ok(())
        })
        .await?;
        drop(live);
        self.flush_later();
        Ok(())
    }

    /// Writes into a room ([`Chat::write`]).
    pub(crate) async fn post_room(&self, id: &[u8; 32], body: Body) -> Result<[u8; 32], Refused> {
        let Body::Text(message) = body else {
            return Err(Refused::Unknown);
        };
        self.know_room(id).await?;
        let at = self.inner.checker.now();
        let reach = self.node().map(|n| n.reach());
        let mut live = self.inner.live.lock().await;
        let sent = self
            .step(&mut live, |live, ctx, news| {
                let room = live
                    .book
                    .rooms
                    .get(id)
                    .ok_or(Refused::Unknown)?
                    .room
                    .clone();
                let me = live.device.own_right(ctx)?;
                room.kind.fits(&me).map_err(Refused::Me)?;
                if room.opener == live.device.chat_key()? {
                    sweep(live, ctx, id)?;
                }
                let mut group = group(live, id)?;
                // Nothing is written for somebody who may not be here.
                if !group.misfits(ctx, &room, newest(live)).is_empty() {
                    return Err(Refused::Stranger);
                }
                let out = group.send(&live.device, ctx, &message)?;
                let identity = live.book.identity.clone().ok_or(Refused::SignIn)?;
                let letter = Letter::new(LetterKind::Mls, out.wire);
                for to in others(live, &group)? {
                    let due = live
                        .book
                        .mates
                        .get_mut(&to)
                        .filter(|m| m.card_day != ctx.today);
                    if let (Some(m), Some(reach)) = (due, &reach) {
                        m.card_day = ctx.today;
                        let card = card(&identity, reach)?;
                        live.book.post(to, card, false);
                    }
                    live.book.post(to, letter.clone(), true);
                }
                let alone = group.members().len() < 2;
                news.push(News::Message(Message {
                    chat: *id,
                    from: None,
                    id: out.id,
                    mine: true,
                    at,
                    parent: message.parent,
                    text: message.text,
                    call: false,
                    status: if alone { Status::Left } else { Status::Waiting },
                }));
                Ok(out.id)
            })
            .await?;
        drop(live);
        self.flush_later();
        Ok(sent)
    }

    // ---------------------------------------------------- receiving

    /// Whose accounts have to be known to deal with a way in or a change;
    /// `None`: it is nothing for this phone.
    pub(crate) fn about_room(live: &Live, letter: &Letter) -> Option<Vec<AccountBytes>> {
        let (id, cards) = if letter.kind == LetterKind::RoomWelcome {
            let (id, _, cards) = read_way_in(&letter.body).ok()?;
            (id, cards)
        } else {
            (
                live.book.room_of(letter)?,
                read_change(&letter.body).ok()?.1,
            )
        };
        live.book.rooms.get(&id)?;
        Some(cards.iter().map(|(i, _)| i.cert.cert.account).collect())
    }

    pub(crate) fn take_room_welcome(
        live: &mut Live,
        ctx: &Context<'_, C>,
        body: &[u8],
        rules: &ChatRules,
    ) -> Result<Fate, Refused> {
        let (id, welcome, cards) = read_way_in(body)?;
        let Some(entry) = live.book.rooms.get(&id) else {
            return Ok(Fate::Done);
        };
        if entry.state != InRoom::Asked {
            return Ok(Fate::Done);
        }
        let room = entry.room.clone();
        let max = rules.room_members;
        let group = live.device.join_room(ctx, &welcome, &room, max)?;
        let me = live.device.chat_key()?;
        for pinned in group.identities().iter().filter(|i| chat_key(i) != me) {
            // Without a card nobody could be written to, or told apart.
            let mate = mate(ctx, pinned, &cards)
                .ok_or_else(|| Refused::Other("a room without cards".into()))?;
            meet(live, ctx, chat_key(pinned), mate);
        }
        let entry = live.book.rooms.get_mut(&id).ok_or(Refused::Unknown)?;
        entry.state = InRoom::Open;
        Ok(Fate::Done)
    }

    pub(crate) fn take_room_change(
        live: &mut Live,
        ctx: &Context<'_, C>,
        body: &[u8],
        rules: &ChatRules,
    ) -> Result<Fate, Refused> {
        let (commit, cards) = read_change(body)?;
        let id = <[u8; 32]>::try_from(chat_of(&commit)?).map_err(|_| Refused::Unknown)?;
        let Some(entry) = live.book.rooms.get(&id) else {
            return Ok(Fate::Done);
        };
        match entry.state {
            // The way in is on its way.
            InRoom::Asked => return Ok(Fate::Later),
            InRoom::Over => return Ok(Fate::Done),
            InRoom::Open => {}
        }
        let room = entry.room.clone();
        let mut group = group(live, &id)?;
        match group.take_change(&live.device, &room, &commit, rules.room_members) {
            Ok(Change::Out) => over(live, &id)?,
            Ok(Change::Members(came)) => {
                for pinned in came {
                    if let Some(mate) = mate(ctx, &pinned, &cards) {
                        meet(live, ctx, chat_key(&pinned), mate);
                    }
                }
                tidy(live)?;
            }
            Err(ChatError::Early) => return Ok(Fate::Later),
            Err(e) => return Err(theirs(e)),
        }
        Ok(Fate::Done)
    }

    pub(crate) fn take_room_message(
        live: &mut Live,
        ctx: &Context<'_, C>,
        body: &[u8],
        id: [u8; 32],
        at: u64,
        news: &mut Vec<News>,
    ) -> Result<Fate, Refused> {
        let chat = <[u8; 32]>::try_from(chat_of(body)?).map_err(|_| Refused::Unknown)?;
        let entry = live.book.rooms.get(&chat).ok_or(Refused::Unknown)?;
        match entry.state {
            InRoom::Asked => return Ok(Fate::Later),
            InRoom::Over => return Ok(Fate::Done),
            InRoom::Open => {}
        }
        let room = entry.room.clone();
        let mut group = group(live, &chat)?;
        let mates = &live.book.mates;
        let got = group.take(&live.device, ctx, body, |key| {
            mates.get(key).and_then(|m| m.identity.clone())
        });
        let got = match got {
            Ok(got) => got,
            // The change before it, or their new card, is on its way.
            Err(ChatError::Early | ChatError::Expired) => return Ok(Fate::Later),
            Err(e) => return Err(theirs(e)),
        };
        let who = ctx.writer(&got.from).map_err(theirs)?;
        room.kind.fits(&who).map_err(Refused::Them)?;
        let me = live.book.identity.as_ref().ok_or(Refused::SignIn)?;
        let own = may_receive(ctx.chain, &me.cert.cert.account, ctx.today)
            .and_then(|me| room.kind.fits(&me));
        let mut from = From {
            phone: got.chat_key,
            name: String::new(),
            named: false,
            verified: who.verified,
        };
        if let Some(m) = live.book.mates.get_mut(&got.chat_key) {
            known(ctx, m, &got.from);
            (from.name, from.named) = (m.name.clone(), m.named);
        }
        let opener = got.chat_key == room.opener;
        let mine = room.opener == live.device.chat_key()?;
        match got.message {
            // A room this phone's owner may not be in (any more) shows
            // nothing new, whoever still writes there.
            Body::Text(_) if own.is_err() => own.map_err(Refused::Me)?,
            Body::Text(m) => {
                Self::rateable(live, id, &got.from, who.verified, at);
                news.push(News::Message(Message {
                    chat,
                    from: Some(from),
                    id,
                    mine: false,
                    at,
                    parent: m.parent,
                    text: m.text,
                    call: false,
                    status: Status::Received,
                }));
            }
            Body::Room(RoomStep::Leave) if mine => {
                put_out(live, &chat, core::slice::from_ref(&got.chat_key))?;
            }
            Body::Room(RoomStep::End) if opener => over(live, &chat)?,
            // Calls are for two; the other steps are not theirs to do.
            _ => {}
        }
        Ok(Fate::Done)
    }
}
